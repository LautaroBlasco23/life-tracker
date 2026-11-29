#!/usr/bin/env bash
# compare-backend-performance.sh — isolated, repeatable Go-vs-Rust benchmark.
#
# Runs the SAME k6 workloads (reusing loadtest/*.js and loadtest/compare/seed.js)
# against two backends, sequentially, each on a FRESH PostgreSQL + MongoDB
# dataset in its own compose project. It never reads .env files, never binds a
# host port (k6 joins the compose network), and only ever tears down compose
# projects it created (`ltcmp-*`).
#
# Output: <out>/compare.json (machine-readable) and <out>/compare.md (report),
# plus per-backend/per-phase k6 summaries, logs and docker stats samples.
#
# Typical use:
#   scripts/compare-backend-performance.sh \
#     --baseline ../main --candidate . --out /tmp/lt-compare
#
# Everything is overridable through flags or COMPARE_* environment variables.
# See docs/performance-rust.md for the full explanation and fairness rules.

set -Eeuo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd -P)"
COMPARE_DIR="${REPO_ROOT}/loadtest/compare"
COMPOSE_FILE="${COMPARE_DIR}/docker-compose.compare.yml"
REPORT_PY="${COMPARE_DIR}/report.py"
LOADTEST_DIR="${REPO_ROOT}/loadtest"

# Pinned by loadtest/Makefile. Never fall back to a floating tag.
K6_IMAGE="${COMPARE_K6_IMAGE:-grafana/k6:2.3.0@sha256:9c2dee7f8ed74d317e4027c06a10f169b625638189de8d4555d0b3486a5aeb34}"

# --- configuration (flags override these defaults) --------------------------
BASELINE="${COMPARE_BASELINE_DIR:-}"
CANDIDATE="${COMPARE_CANDIDATE_DIR:-${REPO_ROOT}}"
OUT_DIR="${COMPARE_OUT_DIR:-}"
BASELINE_CONTEXT="${COMPARE_BASELINE_CONTEXT:-}"
CANDIDATE_CONTEXT="${COMPARE_CANDIDATE_CONTEXT:-}"
BASELINE_DOCKERFILE="${COMPARE_BASELINE_DOCKERFILE:-Dockerfile}"
# The Rust image is built from the repository root (`docker build -f
# backend-rust/Dockerfile .`): it copies shared migrations from backend/, so
# backend-rust alone cannot be the build context.
CANDIDATE_DOCKERFILE="${COMPARE_CANDIDATE_DOCKERFILE:-backend-rust/Dockerfile}"

WORKLOADS="${COMPARE_WORKLOADS:-smoke read-heavy write-heavy mixed-rhythms}"
USERS="${COMPARE_USERS:-100}"
DURATION="${COMPARE_DURATION:-1m}"
MIXED_DURATION="${COMPARE_MIXED_DURATION:-2m}"
READ_RATE="${COMPARE_READ_RATE:-300}"
WRITE_RATE="${COMPARE_WRITE_RATE:-100}"
SPIKE_VUS="${COMPARE_SPIKE_VUS:-250}"
PROVISION_VUS="${COMPARE_PROVISION_VUS:-20}"
WARMUP_SECONDS="${COMPARE_WARMUP_SECONDS:-20}"
WARMUP_RATE="${COMPARE_WARMUP_RATE:-50}"
SEED_ITEMS="${COMPARE_SEED_ITEMS:-3}"
SEED_VUS="${COMPARE_SEED_VUS:-200}"
HEALTH_TIMEOUT="${COMPARE_HEALTH_TIMEOUT:-300}"
KEEP_STACK="${COMPARE_KEEP_STACK:-0}"
ALLOW_OTHER_STACKS="${COMPARE_ALLOW_OTHER_STACKS:-0}"
OVERWRITE="${COMPARE_OVERWRITE:-0}"
API_HEALTHCHECK_CMD="${COMPARE_API_HEALTHCHECK_CMD:-wget -q -O /dev/null http://127.0.0.1:8080/health || exit 1}"

# --- runtime state ----------------------------------------------------------
RUN_ID=""
RUN_DIR=""
EMPTY_ENV=""
PREFIX=""
ACTIVE_PROJECT=""
STATS_PID=""
BACKEND_FAILURES=0
OTHER_PROJECTS=""
K6_CMD=()
WARNINGS_FILE=""

# --- output helpers ---------------------------------------------------------
if [ -t 1 ]; then
  GREEN=$'\033[1;32m'
  YELLOW=$'\033[1;33m'
  RED=$'\033[1;31m'
  RESET=$'\033[0m'
else
  GREEN=""
  YELLOW=""
  RED=""
  RESET=""
fi

log() { printf '%s==>%s %s\n' "$GREEN" "$RESET" "$*"; }
warn() { printf '%s warning:%s %s\n' "$YELLOW" "$RESET" "$*" >&2; }
die() {
  printf '%s error:%s %s\n' "$RED" "$RESET" "$*" >&2
  exit 1
}

record_warning() {
  warn "$*"
  if [ -n "$WARNINGS_FILE" ]; then
    printf '%s\n' "$*" >>"$WARNINGS_FILE"
  fi
}

usage() {
  cat <<'EOF'
Usage: scripts/compare-backend-performance.sh [options]

Runs the Go baseline and the Rust candidate sequentially, each against fresh
PostgreSQL + MongoDB datasets, with identical k6 workloads, and writes
compare.json + compare.md.

Options (env fallback in parentheses):
  --baseline DIR              baseline checkout (COMPARE_BASELINE_DIR, default ../main)
  --candidate DIR             candidate checkout (COMPARE_CANDIDATE_DIR, default this repo)
  --out DIR                   output directory (COMPARE_OUT_DIR,
                              default loadtest/compare/results/<UTC timestamp>)
  --workloads "LIST"          subset/order of: smoke read-heavy write-heavy
                              mixed-rhythms (COMPARE_WORKLOADS)
  --users N                   user pool size (COMPARE_USERS, default 100)
  --duration D                read/write workload duration (COMPARE_DURATION, 1m)
  --mixed-duration D          mixed-rhythms duration (COMPARE_MIXED_DURATION, 2m)
  --read-rate N               read-heavy req/s (COMPARE_READ_RATE, 300)
  --write-rate N              write-heavy req/s (COMPARE_WRITE_RATE, 100)
  --spike-vus N               mixed-rhythms spike VUs (COMPARE_SPIKE_VUS, 250)
  --warmup-seconds N          warmup duration, 0 disables (COMPARE_WARMUP_SECONDS, 20)
  --warmup-rate N             warmup req/s (COMPARE_WARMUP_RATE, 50)
  --seed-items N              items per pooled user, 0 disables (COMPARE_SEED_ITEMS, 3)
  --seed-vus N                max users seeded in parallel (COMPARE_SEED_VUS, 200)
  --health-timeout SECONDS    API health wait (COMPARE_HEALTH_TIMEOUT, 300)
  --baseline-context DIR      build context (COMPARE_BASELINE_CONTEXT, <baseline>/backend)
  --candidate-context DIR     build context (COMPARE_CANDIDATE_CONTEXT, default <candidate>
                              repository root — the Rust image copies backend/ migrations)
  --baseline-dockerfile NAME  Dockerfile inside context (default Dockerfile, i.e.
                              <baseline>/backend/Dockerfile)
  --candidate-dockerfile NAME Dockerfile inside context (default backend-rust/Dockerfile)
  --keep-stack                leave the last compose project running for debugging
                              (COMPARE_KEEP_STACK=1)
  --allow-other-stacks        do not abort when the `infra` dev stack is running
                              (COMPARE_ALLOW_OTHER_STACKS=1)
  --overwrite                 clear previous harness results in --out (only
                              baseline/, candidate/, compare.json, compare.md,
                              warnings.txt) (COMPARE_OVERWRITE=1)
  -h, --help                  this help

Exit status: 0 when both backends completed (k6 threshold failures are reported
but do not fail the script); 1 when a backend could not be built/started/
provisioned or the report could not be generated.
EOF
}

# --- small utilities --------------------------------------------------------

abspath_dir() {
  local path="$1"
  (cd "$path" && pwd -P)
}

retry() {
  local attempts="$1"
  shift
  local n=1
  until "$@"; do
    if [ "$n" -ge "$attempts" ]; then
      return 1
    fi
    warn "attempt ${n}/${attempts} failed: $* — retrying"
    n=$((n + 1))
    sleep 2
  done
}

compose_for() {
  local project="$1"
  shift
  docker compose \
    --env-file "$EMPTY_ENV" \
    --project-directory "$COMPARE_DIR" \
    -p "$project" \
    -f "$COMPOSE_FILE" \
    "$@"
}

project_network() {
  local project="$1"
  local name=""
  name="$(docker network ls \
    --filter "label=com.docker.compose.project=${project}" \
    --filter "label=com.docker.compose.network=default" \
    --format '{{.Name}}' 2>/dev/null | head -n 1 || true)"
  if [ -z "$name" ]; then
    name="${project}_default"
  fi
  printf '%s\n' "$name"
}

docker_stats_start() {
  local cid="$1"
  local csv="$2"
  docker_stats_stop
  : >"$csv"
  [ -n "$cid" ] || return 0
  # `docker stats` (without --no-stream) emits ANSI screen-refresh sequences
  # even when redirected. Poll snapshots instead so the CSV stays clean.
  (
    while :; do
      docker stats --no-stream --format '{{.CPUPerc}}|{{.MemUsage}}' "$cid" 2>/dev/null || break
      sleep 2
    done
  ) >>"$csv" 2>/dev/null &
  STATS_PID=$!
}

docker_stats_stop() {
  if [ -n "$STATS_PID" ]; then
    kill "$STATS_PID" 2>/dev/null || true
    wait "$STATS_PID" 2>/dev/null || true
    STATS_PID=""
  fi
}

build_k6_cmd() {
  local out="$1"
  local net="$2"
  K6_CMD=(
    docker run --rm
    --network "$net"
    --user "$(id -u):$(id -g)"
    -v "${LOADTEST_DIR}:/loadtest:ro"
    -v "${out}:/out"
    -w /loadtest
    -e "LOADTEST_BASE_URL=http://api:8080"
    -e "LOADTEST_USERS_FILE=/out/users.json"
    -e "LOADTEST_PREFIX=${PREFIX}"
    -e "LOADTEST_USERS=${USERS}"
    "$K6_IMAGE" run
    --summary-mode=full
    "--summary-trend-stats=avg,min,med,max,p(90),p(95),p(99)"
  )
}

# --- lifecycle --------------------------------------------------------------

teardown_project() {
  local project="$1"
  [ -n "$project" ] || return 0
  if [ "$KEEP_STACK" = "1" ]; then
    warn "COMPARE_KEEP_STACK=1 — leaving project '${project}' running"
    warn "clean up with: docker compose -p ${project} -f ${COMPOSE_FILE} down -v"
    return 0
  fi
  log "cleanup: removing compose project '${project}' (containers + volumes)"
  # --rmi local drops only images compose built for this project (the API
  # image), never the tagged postgres/mongo images.
  compose_for "$project" down -v --remove-orphans --rmi local --timeout 15 >/dev/null 2>&1 ||
    warn "cleanup failed for project '${project}' — remove it manually"
}

# shellcheck disable=SC2329  # invoked indirectly via `trap cleanup EXIT INT TERM`
cleanup() {
  local code=$?
  trap - EXIT INT TERM
  docker_stats_stop
  if [ -n "$ACTIVE_PROJECT" ]; then
    teardown_project "$ACTIVE_PROJECT"
  fi
  exit "$code"
}

wait_api_healthy() {
  local project="$1"
  local out="$2"
  local deadline=$((SECONDS + HEALTH_TIMEOUT))
  local cid=""
  local status=""
  while [ "$SECONDS" -lt "$deadline" ]; do
    cid="$(compose_for "$project" ps -q api 2>/dev/null | head -n 1 || true)"
    if [ -n "$cid" ]; then
      status="$(docker inspect \
        -f '{{if .State.Health}}{{.State.Health.Status}}{{else}}{{.State.Status}}{{end}}' \
        "$cid" 2>/dev/null || true)"
      case "$status" in
      healthy)
        log "api is healthy (project ${project})"
        return 0
        ;;
      exited | dead | restarting)
        compose_for "$project" logs --no-color --tail=200 >"${out}/api-startup.log" 2>&1 || true
        warn "api container is '${status}' before becoming healthy"
        return 1
        ;;
      esac
    fi
    sleep 2
  done
  compose_for "$project" logs --no-color --tail=200 >"${out}/api-startup.log" 2>&1 || true
  warn "api did not become healthy within ${HEALTH_TIMEOUT}s"
  return 1
}

# --- k6 ---------------------------------------------------------------------

# run_phase ROLE PROJECT OUT PHASE SCRIPT CAPTURE_STATS [ENV=VAL ...]
run_phase() {
  local role="$1"
  local project="$2"
  local out="$3"
  local phase="$4"
  local script="$5"
  local capture="$6"
  shift 6

  local dir="${out}/${phase}"
  mkdir -p "$dir"

  local net
  net="$(project_network "$project")"
  local api_cid=""
  if [ -f "${out}/api-container-id" ]; then
    api_cid="$(cat "${out}/api-container-id")"
  fi

  if ! docker network inspect "$net" >/dev/null 2>&1; then
    record_warning "${role}/${phase}: compose network '${net}' not found — phase skipped"
    return 0
  fi

  build_k6_cmd "$out" "$net"
  local pair
  for pair in "$@"; do
    K6_CMD+=(-e "$pair")
  done
  K6_CMD+=(
    "--summary-export=/out/${phase}/summary.json"
    "/loadtest/${script}"
  )

  log "[${role}] ${phase}: k6 ${script}${*:+ (${*})}"
  if [ "$capture" = "1" ]; then
    docker_stats_start "$api_cid" "${dir}/docker-stats.csv"
  fi
  set +e
  "${K6_CMD[@]}" >"${dir}/k6.log" 2>&1
  local code=$?
  set -e
  if [ "$capture" = "1" ]; then
    docker_stats_stop
  fi
  printf '%s\n' "$code" >"${dir}/exit_code"

  case "$code" in
  0) log "[${role}] ${phase}: ok" ;;
  99) warn "[${role}] ${phase}: k6 completed but a threshold failed (exit 99)" ;;
  *) warn "[${role}] ${phase}: k6 failed (exit ${code}) — see ${dir}/k6.log" ;;
  esac
  return 0
}

provision_users() {
  local role="$1"
  local project="$2"
  local out="$3"
  local dir="${out}/provision"

  mkdir -p "$dir"
  rm -f "${out}/users.json"

  local net
  net="$(project_network "$project")"
  if ! docker network inspect "$net" >/dev/null 2>&1; then
    record_warning "${role}: compose network '${net}' not found — provision skipped"
    return 1
  fi

  build_k6_cmd "$out" "$net"
  K6_CMD+=(
    -e "LOADTEST_VUS=${PROVISION_VUS}"
    --log-format raw
    --console-output=/out/users.json
    "--summary-export=/out/provision/summary.json"
    /loadtest/provision.js
  )

  log "[${role}] provision: ${USERS} users (prefix ${PREFIX})"
  set +e
  "${K6_CMD[@]}" >"${dir}/k6.log" 2>&1
  local code=$?
  set -e
  printf '%s\n' "$code" >"${dir}/exit_code"

  local pool_count=0
  if [ -f "${out}/users.json" ]; then
    pool_count="$(grep -c '"accessToken"' "${out}/users.json" 2>/dev/null || true)"
    pool_count="${pool_count:-0}"
  fi
  if [ "$pool_count" -ne "$USERS" ]; then
    record_warning "${role}: provision produced ${pool_count}/${USERS} usable users (k6 exit ${code})"
    return 1
  fi
  if [ "$code" -ne 0 ]; then
    record_warning "${role}: provision exited ${code} but the full user pool was created"
  fi
  log "[${role}] provision: ${pool_count} users ready"
  return 0
}

# --- backend run ------------------------------------------------------------

# run_backend ROLE CONTEXT DOCKERFILE
run_backend() {
  local role="$1"
  local ctx="$2"
  local df="$3"
  local out="${RUN_DIR}/${role}"
  mkdir -p "$out"

  local project
  project="ltcmp-${role}-$(printf '%s' "$RUN_ID" | tr '[:upper:]' '[:lower:]' | tr -cd 'a-z0-9')"
  if [ -n "$(docker ps -aq --filter "label=com.docker.compose.project=${project}" | head -n 1 || true)" ]; then
    record_warning "${role}: compose project '${project}' already exists — refusing to reuse it"
    BACKEND_FAILURES=$((BACKEND_FAILURES + 1))
    return 1
  fi
  ACTIVE_PROJECT="$project"
  export API_CONTEXT="$ctx"
  export API_DOCKERFILE="$df"

  log "[${role}] build: ${ctx} (${df})"
  local build_start=$SECONDS
  if ! retry 2 compose_for "$project" build api; then
    record_warning "${role}: docker compose build failed"
    BACKEND_FAILURES=$((BACKEND_FAILURES + 1))
    teardown_project "$project"
    ACTIVE_PROJECT=""
    return 1
  fi
  printf '%s\n' "$((SECONDS - build_start))" >"${out}/build_seconds"

  log "[${role}] start: postgres + mongodb + api (project ${project})"
  if ! retry 2 compose_for "$project" up -d --remove-orphans; then
    compose_for "$project" logs --no-color --tail=200 >"${out}/api-startup.log" 2>&1 || true
    record_warning "${role}: docker compose up failed"
    BACKEND_FAILURES=$((BACKEND_FAILURES + 1))
    teardown_project "$project"
    ACTIVE_PROJECT=""
    return 1
  fi

  if ! wait_api_healthy "$project" "$out"; then
    record_warning "${role}: api never became healthy"
    BACKEND_FAILURES=$((BACKEND_FAILURES + 1))
    compose_for "$project" logs --no-color --tail=500 api >"${out}/api.log" 2>&1 || true
    teardown_project "$project"
    ACTIVE_PROJECT=""
    return 1
  fi

  local api_cid
  api_cid="$(compose_for "$project" ps -q api | head -n 1 || true)"
  if [ -z "$api_cid" ]; then
    record_warning "${role}: api container id not found after startup"
    BACKEND_FAILURES=$((BACKEND_FAILURES + 1))
    teardown_project "$project"
    ACTIVE_PROJECT=""
    return 1
  fi
  printf '%s\n' "$api_cid" >"${out}/api-container-id"
  docker inspect "$api_cid" >"${out}/api-inspect.json" 2>/dev/null || true

  if ! provision_users "$role" "$project" "$out"; then
    BACKEND_FAILURES=$((BACKEND_FAILURES + 1))
    compose_for "$project" logs --no-color --tail=500 api >"${out}/api.log" 2>&1 || true
    teardown_project "$project"
    ACTIVE_PROJECT=""
    return 1
  fi

  if [ "$SEED_ITEMS" -gt 0 ]; then
    run_phase "$role" "$project" "$out" seed compare/seed.js 0 \
      "LOADTEST_SEED_ITEMS=${SEED_ITEMS}" \
      "LOADTEST_SEED_VUS=${SEED_VUS}"
    if [ "$(cat "${out}/seed/exit_code" 2>/dev/null || echo 1)" != "0" ]; then
      record_warning "${role}: seed failed — aborting this backend so both datasets stay comparable"
      BACKEND_FAILURES=$((BACKEND_FAILURES + 1))
      compose_for "$project" logs --no-color --tail=500 api >"${out}/api.log" 2>&1 || true
      teardown_project "$project"
      ACTIVE_PROJECT=""
      return 1
    fi
  else
    log "[${role}] seed: disabled (COMPARE_SEED_ITEMS=0)"
  fi

  if [ "$WARMUP_SECONDS" -gt 0 ]; then
    run_phase "$role" "$project" "$out" warmup read-heavy.js 0 \
      "LOADTEST_RATE=${WARMUP_RATE}" \
      "LOADTEST_DURATION=${WARMUP_SECONDS}s"
  else
    log "[${role}] warmup: disabled (COMPARE_WARMUP_SECONDS=0)"
  fi

  local workload
  for workload in "${WORKLOAD_LIST[@]}"; do
    case "$workload" in
    smoke)
      run_phase "$role" "$project" "$out" smoke smoke.js 1
      ;;
    read-heavy)
      run_phase "$role" "$project" "$out" read-heavy read-heavy.js 1 \
        "LOADTEST_RATE=${READ_RATE}" \
        "LOADTEST_DURATION=${DURATION}"
      ;;
    write-heavy)
      run_phase "$role" "$project" "$out" write-heavy write-heavy.js 1 \
        "LOADTEST_RATE=${WRITE_RATE}" \
        "LOADTEST_DURATION=${DURATION}"
      ;;
    mixed-rhythms)
      run_phase "$role" "$project" "$out" mixed-rhythms mixed-rhythms.js 1 \
        "LOADTEST_DURATION=${MIXED_DURATION}" \
        "LOADTEST_SPIKE_VUS=${SPIKE_VUS}"
      ;;
    esac
  done

  compose_for "$project" ps >"${out}/compose-ps.txt" 2>&1 || true
  compose_for "$project" logs --no-color --tail=1000 api >"${out}/api.log" 2>&1 || true
  teardown_project "$project"
  ACTIVE_PROJECT=""
  return 0
}

# --- argument parsing -------------------------------------------------------

while [ $# -gt 0 ]; do
  case "$1" in
  --baseline) BASELINE="${2:?--baseline needs a value}" && shift 2 ;;
  --candidate) CANDIDATE="${2:?--candidate needs a value}" && shift 2 ;;
  --out) OUT_DIR="${2:?--out needs a value}" && shift 2 ;;
  --workloads) WORKLOADS="${2:?--workloads needs a value}" && shift 2 ;;
  --users) USERS="${2:?--users needs a value}" && shift 2 ;;
  --duration) DURATION="${2:?--duration needs a value}" && shift 2 ;;
  --mixed-duration) MIXED_DURATION="${2:?--mixed-duration needs a value}" && shift 2 ;;
  --read-rate) READ_RATE="${2:?--read-rate needs a value}" && shift 2 ;;
  --write-rate) WRITE_RATE="${2:?--write-rate needs a value}" && shift 2 ;;
  --spike-vus) SPIKE_VUS="${2:?--spike-vus needs a value}" && shift 2 ;;
  --warmup-seconds) WARMUP_SECONDS="${2:?--warmup-seconds needs a value}" && shift 2 ;;
  --warmup-rate) WARMUP_RATE="${2:?--warmup-rate needs a value}" && shift 2 ;;
  --seed-items) SEED_ITEMS="${2:?--seed-items needs a value}" && shift 2 ;;
  --seed-vus) SEED_VUS="${2:?--seed-vus needs a value}" && shift 2 ;;
  --health-timeout) HEALTH_TIMEOUT="${2:?--health-timeout needs a value}" && shift 2 ;;
  --baseline-context) BASELINE_CONTEXT="${2:?--baseline-context needs a value}" && shift 2 ;;
  --candidate-context) CANDIDATE_CONTEXT="${2:?--candidate-context needs a value}" && shift 2 ;;
  --baseline-dockerfile) BASELINE_DOCKERFILE="${2:?--baseline-dockerfile needs a value}" && shift 2 ;;
  --candidate-dockerfile) CANDIDATE_DOCKERFILE="${2:?--candidate-dockerfile needs a value}" && shift 2 ;;
  --keep-stack) KEEP_STACK=1 && shift ;;
  --allow-other-stacks) ALLOW_OTHER_STACKS=1 && shift ;;
  --overwrite) OVERWRITE=1 && shift ;;
  -h | --help)
    usage
    exit 0
    ;;
  *)
    die "unknown argument: $1 (see --help)"
    ;;
  esac
done

# --- preflight --------------------------------------------------------------

command -v docker >/dev/null 2>&1 || die "docker is required"
command -v python3 >/dev/null 2>&1 || die "python3 is required (report generation)"
docker info >/dev/null 2>&1 || die "cannot talk to the Docker daemon"
docker compose version >/dev/null 2>&1 || die "docker compose v2 is required"
[ -f "$COMPOSE_FILE" ] || die "missing compose file: $COMPOSE_FILE"
[ -f "$REPORT_PY" ] || die "missing report generator: $REPORT_PY"

if [ -z "$BASELINE" ]; then
  BASELINE="${REPO_ROOT}/../main"
fi
[ -d "$BASELINE" ] || die "baseline checkout not found: $BASELINE (pass --baseline DIR)"
[ -d "$CANDIDATE" ] || die "candidate checkout not found: $CANDIDATE (pass --candidate DIR)"
BASELINE="$(abspath_dir "$BASELINE")"
CANDIDATE="$(abspath_dir "$CANDIDATE")"

[ -n "$BASELINE_CONTEXT" ] || BASELINE_CONTEXT="${BASELINE}/backend"
# The Rust Dockerfile expects the repository root as build context because it
# copies shared migrations from backend/; backend-rust alone is not enough.
[ -n "$CANDIDATE_CONTEXT" ] || CANDIDATE_CONTEXT="${CANDIDATE}"
[ -d "$BASELINE_CONTEXT" ] || die "baseline build context not found: $BASELINE_CONTEXT"
[ -d "$CANDIDATE_CONTEXT" ] || die "candidate build context not found: $CANDIDATE_CONTEXT (the Rust Dockerfile/image is a prerequisite — see docs/performance-rust.md)"
[ -f "${BASELINE_CONTEXT}/${BASELINE_DOCKERFILE}" ] || die "baseline Dockerfile not found: ${BASELINE_CONTEXT}/${BASELINE_DOCKERFILE}"
[ -f "${CANDIDATE_CONTEXT}/${CANDIDATE_DOCKERFILE}" ] || die "candidate Dockerfile not found: ${CANDIDATE_CONTEXT}/${CANDIDATE_DOCKERFILE} (expected at <candidate>/backend-rust/Dockerfile, built from the repository root — see docs/performance-rust.md)"

case "$USERS" in '' | *[!0-9]*) die "--users must be a positive integer" ;; esac
[ "$USERS" -gt 0 ] || die "--users must be greater than 0"

# The root compose stack is pinned to project `infra`. Its API/DBs compete for
# the same CPU and memory, so refuse to benchmark next to it unless asked.
infra_running="$(docker ps --quiet --filter "label=com.docker.compose.project=infra" | head -n 1 || true)"
if [ -n "$infra_running" ] && [ "$ALLOW_OTHER_STACKS" != "1" ]; then
  die "the dev compose stack ('infra') is running — stop it with 'make stop' (or pass --allow-other-stacks / COMPARE_ALLOW_OTHER_STACKS=1) so the comparison is not skewed"
fi

OTHER_PROJECTS="$(docker ps --format '{{.Label "com.docker.compose.project"}}' 2>/dev/null |
  sort -u | grep -v '^$' | grep -v '^infra$' | paste -sd, - || true)"

RUN_ID="$(date -u +%Y%m%dT%H%M%SZ)"
if [ -z "$OUT_DIR" ]; then
  OUT_DIR="${COMPARE_DIR}/results/${RUN_ID}"
fi
mkdir -p "$OUT_DIR"
OUT_DIR="$(abspath_dir "$OUT_DIR")"
# A non-empty output directory could leak stale summaries from a previous run
# into the new report. Refuse it unless explicitly asked to overwrite, and even
# then only remove paths this harness owns.
if [ -n "$(ls -A "$OUT_DIR" 2>/dev/null || true)" ]; then
  if [ "$OVERWRITE" != "1" ]; then
    die "output directory is not empty: ${OUT_DIR} — pick a fresh --out directory, or pass --overwrite to clear previous harness results"
  fi
  log "overwrite: clearing previous harness results in ${OUT_DIR}"
  rm -rf "${OUT_DIR}/baseline" "${OUT_DIR}/candidate" \
    "${OUT_DIR}/compare.json" "${OUT_DIR}/compare.md" \
    "${OUT_DIR}/warnings.txt" "${OUT_DIR}/.compare-empty.env"
fi
RUN_DIR="$OUT_DIR"
WARNINGS_FILE="${RUN_DIR}/warnings.txt"
: >"$WARNINGS_FILE"
EMPTY_ENV="${RUN_DIR}/.compare-empty.env"
: >"$EMPTY_ENV"
# ^ compose is pointed at this empty file so it never loads a developer .env.

PREFIX="cmp_$(printf '%s' "$RUN_ID" | tr '[:upper:]' '[:lower:]' | tr -cd 'a-z0-9')"

read -r -a WORKLOAD_LIST <<<"$WORKLOADS"
[ "${#WORKLOAD_LIST[@]}" -gt 0 ] || die "--workloads must not be empty"
for workload in "${WORKLOAD_LIST[@]}"; do
  case "$workload" in
  smoke | read-heavy | write-heavy | mixed-rhythms) ;;
  *) die "unknown workload '${workload}' (allowed: smoke read-heavy write-heavy mixed-rhythms)" ;;
  esac
done

export API_HEALTHCHECK_CMD
export API_ENVIRONMENT="${COMPARE_API_ENVIRONMENT:-}"

if [ -n "$OTHER_PROJECTS" ]; then
  record_warning "other Docker Compose projects are running (CPU/memory contention is possible): ${OTHER_PROJECTS}"
fi

trap cleanup EXIT INT TERM

# Exact command line for reproducibility (single line, shell-quoted).
REPRO=""
repro_args=(
  "${SCRIPT_DIR}/compare-backend-performance.sh"
  --baseline "$BASELINE"
  --candidate "$CANDIDATE"
  --out "$RUN_DIR"
  --workloads "$WORKLOADS"
  --users "$USERS"
  --duration "$DURATION"
  --mixed-duration "$MIXED_DURATION"
  --read-rate "$READ_RATE"
  --write-rate "$WRITE_RATE"
  --spike-vus "$SPIKE_VUS"
  --warmup-seconds "$WARMUP_SECONDS"
  --warmup-rate "$WARMUP_RATE"
  --seed-items "$SEED_ITEMS"
  --seed-vus "$SEED_VUS"
  --overwrite
)
for arg in "${repro_args[@]}"; do
  REPRO+="$(printf '%q' "$arg") "
done
REPRO="${REPRO% }"

log "run id:    ${RUN_ID}"
log "baseline:  ${BASELINE} (${BASELINE_CONTEXT}, ${BASELINE_DOCKERFILE})"
log "candidate: ${CANDIDATE} (${CANDIDATE_CONTEXT}, ${CANDIDATE_DOCKERFILE})"
log "output:    ${RUN_DIR}"
log "k6 image:  ${K6_IMAGE}"

run_backend baseline "$BASELINE_CONTEXT" "$BASELINE_DOCKERFILE" || true
run_backend candidate "$CANDIDATE_CONTEXT" "$CANDIDATE_DOCKERFILE" || true

log "report: aggregating results"
if ! python3 "$REPORT_PY" \
  --run-dir "$RUN_DIR" \
  --run-id "$RUN_ID" \
  --baseline-label baseline \
  --candidate-label candidate \
  --baseline-dir "$BASELINE" \
  --candidate-dir "$CANDIDATE" \
  --workloads "$WORKLOADS" \
  --k6-image "$K6_IMAGE" \
  --users "$USERS" \
  --duration "$DURATION" \
  --mixed-duration "$MIXED_DURATION" \
  --read-rate "$READ_RATE" \
  --write-rate "$WRITE_RATE" \
  --spike-vus "$SPIKE_VUS" \
  --warmup-seconds "$WARMUP_SECONDS" \
  --warmup-rate "$WARMUP_RATE" \
  --seed-items "$SEED_ITEMS" \
  --other-projects "$OTHER_PROJECTS" \
  --repro-command "$REPRO"; then
  die "report generation failed"
fi

log "done:"
log "  JSON:     ${RUN_DIR}/compare.json"
log "  Markdown: ${RUN_DIR}/compare.md"

if [ "$BACKEND_FAILURES" -gt 0 ]; then
  warn "${BACKEND_FAILURES} backend run(s) could not be built, started or provisioned — see ${RUN_DIR}"
  exit 1
fi
exit 0
