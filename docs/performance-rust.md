# Go vs Rust backend performance comparison

> **Historical record.** This document preserves the three-run Go-vs-Rust
> comparison measured before the Rust API replaced the Go backend. The Go
> backend and the comparison harness now live in the sibling
> `go-rust-comparison` worktree (branch `go-rust-comparison`); they are no
> longer in this repository. Treat the component descriptions and commands
> below as historical.

An isolated harness benchmarked the Go backend (the pre-migration `backend/`,
built from its Dockerfile) against the Rust backend (now the only backend, in
`backend/`) with the **same** k6 workloads, the same user pool, the same seeded
dataset shape, and fresh databases for every run.

Status: the comparison was run three times on this host; the medians are in
[Results](#results) below. At measurement time `make dev` ran the Rust API on
the host while the container modes still built Go; both lanes now run the Rust
API.

## Files

The harness lived in the comparison worktree and consisted of:

- an orchestration script — two sequential backend runs, compose lifecycle,
  health waits, k6, reports, cleanup;
- an isolated API + PostgreSQL + MongoDB compose stack — no host ports,
  per-run project/volumes;
- `seed.js` — deterministic dataset seeding (not a benchmark);
- `report.py` — aggregates k6 summaries and container stats into
  `compare.json` and `compare.md`;
- `summarize.py` — aggregates several `compare.json` runs into medians
  (`<prefix>.json` + `<prefix>.md`); refuses incomplete or failed inputs;
- a `.gitignore` for the untracked `results/` directory.

The measured workloads are the existing suite, unmodified:
`loadtest/smoke.js`, `loadtest/read-heavy.js`, `loadtest/write-heavy.js`,
`loadtest/mixed-rhythms.js`, plus `loadtest/provision.js` and `loadtest/common.js`.

## Quick start

From the `go-rust-comparison` worktree, the harness takes the baseline and
candidate checkouts and an output directory:

```bash
# Stop any running dev stack: it competes for CPU and the script refuses to run
# next to the pinned `infra` project by default.
make stop

<harness script> \
  --baseline ../main \
  --candidate . \
  --out /tmp/lifetracker-compare
```

Defaults matched each backend's packaging: the baseline built the Go
`backend/Dockerfile` with `backend/` as context, and the candidate built the
Rust Dockerfile with the **candidate repository root** as context (the image
copied the shared SQL migrations from `backend/`). The Rust Dockerfile could
not use its own directory as context for that reason.

Outputs:

```
/tmp/lifetracker-compare/
  compare.json                  machine-readable comparison
  compare.md                    human-readable report
  baseline/  candidate/         per-backend run data
    build_seconds
    provision/{users.json,k6.log,exit_code,summary.json}
    seed/  warmup/
    smoke/  read-heavy/  write-heavy/  mixed-rhythms/
      summary.json              k6 --summary-export (full stats)
      exit_code                 k6 exit code (0 ok, 99 threshold failure)
      k6.log                    captured stdout/stderr
      docker-stats.csv          API container CPU/memory samples
    api.log  api-inspect.json  compose-ps.txt  api-container-id
  warnings.txt
```

The script prints the exact re-runnable command into the report (`Reproduce`).
`--out` must be empty (or not exist): a non-empty directory is refused so
stale summaries can never be reported as new results. `--overwrite` clears only
the harness-owned paths (`baseline/`, `candidate/`, `compare.json`,
`compare.md`, `warnings.txt`).

## Results

Three complete comparisons ran on the same 16-core Linux host, sequentially per
backend, with release builds and fresh databases. Every phase reported
`status: ok`.

| Run ID | Completed (UTC) | Go | Rust |
|---|---|---|---|
| `20261129T012159Z` | 2026-11-29T01:32:33Z | `main` @ `f9990cf` | `rust-rewrite` @ `f9990cf`, dirty tree |
| `20261129T013304Z` | 2026-11-29T01:43:38Z | `main` @ `f9990cf` | `rust-rewrite` @ `f9990cf`, dirty tree |
| `20261129T015402Z` | 2026-11-29T02:04:35Z | `main` @ `f9990cf` | `rust-rewrite` @ `f9990cf`, dirty tree |

The Rust worktree was dirty at run time (the port was uncommitted on that
branch), so cite these run IDs rather than a Rust commit when quoting numbers.

Workload settings: 100 users; `read-heavy` and `write-heavy` for 1 min at 300
and 100 req/s; `mixed-rhythms` for 2 min with 250-VU spikes; 20 s warmup at
50 req/s; 3 seeded items per user; pinned `grafana/k6:2.3.0`.

Values are medians across the three runs; Δ is the median of the per-run
percentage deltas (Rust relative to Go). Positive Δ = higher in Rust.

| Workload | Throughput Go→Rust (req/s) | Δ | Mean Go→Rust (ms) | Δ | p95 Go→Rust (ms) | Δ |
|---|---|---|---|---|---|---|
| `read-heavy` | 300.00 → 299.97 | -0.01% | 3.957 → 3.970 | +0.14% | 8.390 → 8.378 | +0.15% |
| `write-heavy` | 400.00 → 400.00 | +0.00% | 2.028 → 1.858 | -8.36% | 3.440 → 2.884 | -16.17% |
| `mixed-rhythms` | 270.19 → 268.97 | -0.47% | 24.024 → 26.237 | +7.24% | 60.029 → 66.931 | +9.09% |
| `smoke` (wiring only) | 18.94 → 18.65 | -0.66% | 52.625 → 53.399 | +0.77% | 208.614 → 212.303 | +1.29% |

| Workload | CPU avg Go→Rust (%) | Δ | Memory avg Go→Rust (MiB) | Δ |
|---|---|---|---|---|
| `read-heavy` | 70.28 → 50.61 | -27.49% | 30.23 → 37.02 | +23.34% |
| `write-heavy` | 49.56 → 27.45 | -44.61% | 26.66 → 36.81 | +37.43% |
| `mixed-rhythms` | 219.85 → 204.64 | -7.14% | 39.63 → 43.69 | +10.09% |
| `smoke` (wiring only) | 41.71 → 41.89 | -1.39% | 27.40 → 30.42 | +11.06% |

`smoke` is a single-VU wiring check whose latency is dominated by client think
time; it is listed for completeness, not as a benchmark.

Correctness was identical in every phase of every run on both backends: 0
failed requests, 100% checks passed and all k6 thresholds passed (24 phase
results: 3 runs × 2 backends × 4 workloads).

What the numbers support:

- **Read path: latency parity at lower CPU.** `read-heavy` p95 +0.15% (per-run
  −0.36%…+2.52%) and mean +0.14% are within run-to-run noise, while API CPU
  dropped 27.49% (70.28% → 50.61%). Throughput is fixed by the 300 req/s
  arrival rate, so this workload cannot show headroom either way.
- **Writes: faster at much lower CPU.** `write-heavy` p95 −16.17% (3.44 →
  2.88 ms; per-run −20.15%…−7.07%), mean −8.36%, and API CPU −44.61% (49.56% →
  27.45%) at the same 400 req/s. This is the clearest measured advantage.
- **Mixed load: p95 regression.** `mixed-rhythms` p95 +9.09% (60.03 →
  66.93 ms; per-run +6.99%…+15.85%), mean +7.24%, CPU −7.14%. The Rust tail is
  worse under spiky mixed traffic; treat it as an open regression, not parity.
- **Memory: Rust uses more.** API RSS is +23.34% on reads, +37.43% on writes
  and +10.09% on mixed load. Directional only: `docker stats` samples the API
  container and does not attribute the difference to an allocator or pool.

These are medians of three runs on one host. They do not establish production
parity and they are not a claim that Rust is universally faster: one workload
regressed, memory is higher in every phase, and the fixed-rate workloads bound
throughput by construction.

### Aggregate the runs

```bash
python3 summarize.py \
  --out-prefix /tmp/opencode/lifetracker-compare-medians/medians \
  /tmp/opencode/lifetracker-compare-final/compare.json \
  /tmp/opencode/lifetracker-compare-final-run2/compare.json \
  /tmp/opencode/lifetracker-compare-final-run3b/compare.json
```

The script requires two or more complete `compare.json` files, validates every
phase (`status: ok`, exit code 0, complete metrics, available resource samples,
zero failed requests, 100% checks) and refuses incomplete or failed inputs
instead of imputing values. It writes `medians.json` and `medians.md`.

Raw per-run reports (untracked, outside the repository):
`/tmp/opencode/lifetracker-compare-final/`,
`/tmp/opencode/lifetracker-compare-final-run2/` and
`/tmp/opencode/lifetracker-compare-final-run3b/`. An earlier
`/tmp/opencode/lifetracker-compare-final-run3/` attempt is **excluded**: its
`mixed-rhythms` candidate workload was aborted by a timeout, so that report is
incomplete and invalid for aggregation.

## Run the whole app against Rust locally

This section described the dedicated Rust lane used while Go was still the
default. It is no longer needed: both current run modes already serve the Rust
API — `make dev` on the host (`:8080`) and `make dev-container` / `make dev-full`
in the container lane. See [getting-started.md](./getting-started.md) and
[deployment-modes.md](./deployment-modes.md) for the supported commands.

At measurement time the nginx `web` container proxied `/api` to the Go `api`
service, so the historical Rust lane ran the Rust API container alongside the
Next.js dev server on the host and pointed the frontend at it cross-origin.

## What a run does, in order (identical for both backends)

1. Builds the backend release image from its Dockerfile.
2. Starts a **fresh** PostgreSQL 16 + MongoDB 7 + API compose project
   (`ltcmp-<role>-<runid>`), waits for `/health` to be `healthy`.
3. Provisions `--users` accounts through `POST /api/auth/register`
   (single shared prefix per comparison, so both pools are structurally equal).
4. Seeds the dataset through the public API with `seed.js`: exactly
   `seed_items` × (activity + record + note + transaction) per covered user.
5. Warms up with `read-heavy` at a low rate (default 20 s @ 50 req/s); its
   metrics are stored but excluded from the report.
6. Runs the same workloads in the same order with the same VUs/rates/durations
   and the same k6 image; captures `docker stats` for the API container and a
   k6 summary per phase.
7. Tears the project down (`down -v --rmi local`), removing containers,
   volumes and the compose-built API image, then starts the next backend.

## Isolation guarantees

- Every run uses a unique compose project name `ltcmp-<role>-<timestamp>`;
  containers, networks and named volumes are namespaced by it. Nothing can
  touch `infra` (dev) or the test databases.
- No host ports are published. k6 joins the project's default Docker network
  and calls `http://api:8080`, so port collisions are impossible by
  construction and the harness works on Docker Desktop/WSL too.
- The harness never reads `.env`/`.env.*`: compose is invoked with
  `--env-file <empty temp file>` and all configuration comes from the compose
  file's literal `environment:` block or exported `COMPARE_*` variables.
- The sibling worktree is only used as a read-only build context. Only compose
  projects starting with `ltcmp-` are ever removed.
- An `EXIT`/`INT`/`TERM` trap tears down the active project on failure.

## Fairness rules

Follow these when producing numbers you intend to quote:

- **Same machine, sequential runs.** The script always runs baseline then
  candidate, one at a time; never run the two stacks concurrently.
- **Release builds.** The Go image is a release build (`GIN_MODE=release`,
  compiled binary). The Rust image must be `cargo build --release`; a debug
  build would not be a fair comparison.
- **No other compose stack.** Stop `make dev` / `make dev-container` / the
  observability stack first. The script aborts if the `infra` project is
  running (override with `--allow-other-stacks` only for exploratory runs).
  Other running compose projects produce a warning and are recorded.
- **Fresh equivalent databases.** Each backend gets new volumes; the user pool
  size, usernames prefix, seed item count and request mix are identical.
  Provisioning and seeding must both reach status `ok`; the script refuses to
  continue a backend whose pool is incomplete.
- **Warmup.** Both sides run the same warmup; it is excluded from the report.
- **Same load generator.** The pinned `grafana/k6:2.3.0@sha256:...` image from
  `loadtest/Makefile` is used for both, with the same container resources.
- **Same credentials and rate limits.** Both containers run with the loadtest
  credentials and `AUTH_RATE_LIMIT`/`ENUM_RATE_LIMIT` raised identically so
  neither side is limited by the production-sized limiter during provisioning.
- **Repeat.** Run 3+ comparisons and compare per-run values or medians before
  claiming a small difference. Single runs on a laptop are noisy.
- **Build times are not comparable.** Docker layer cache differs by checkout;
  `build_seconds` is diagnostic only, not a benchmark result.

## Options

| Flag | Env | Default | Meaning |
|---|---|---|---|
| `--baseline DIR` | `COMPARE_BASELINE_DIR` | `<repo>/../main` | Go checkout |
| `--candidate DIR` | `COMPARE_CANDIDATE_DIR` | this repo | Rust checkout |
| `--out DIR` | `COMPARE_OUT_DIR` | harness `results/<ts>` | output dir |
| `--workloads "..."` | `COMPARE_WORKLOADS` | `smoke read-heavy write-heavy mixed-rhythms` | phases to run |
| `--users N` | `COMPARE_USERS` | `100` | user pool size |
| `--duration D` | `COMPARE_DURATION` | `1m` | read/write duration |
| `--mixed-duration D` | `COMPARE_MIXED_DURATION` | `2m` | mixed-rhythms duration |
| `--read-rate N` | `COMPARE_READ_RATE` | `300` | read-heavy req/s |
| `--write-rate N` | `COMPARE_WRITE_RATE` | `100` | write-heavy req/s |
| `--spike-vus N` | `COMPARE_SPIKE_VUS` | `250` | mixed-rhythms spike |
| `--warmup-seconds N` | `COMPARE_WARMUP_SECONDS` | `20` | `0` disables |
| `--warmup-rate N` | `COMPARE_WARMUP_RATE` | `50` | warmup req/s |
| `--seed-items N` | `COMPARE_SEED_ITEMS` | `3` | per user; `0` disables |
| `--seed-vus N` | `COMPARE_SEED_VUS` | `200` | max users seeded in parallel |
| `--health-timeout S` | `COMPARE_HEALTH_TIMEOUT` | `300` | API health wait |
| `--baseline-context DIR` | `COMPARE_BASELINE_CONTEXT` | `<baseline>/backend` | build context |
| `--candidate-context DIR` | `COMPARE_CANDIDATE_CONTEXT` | `<candidate>` (repository root) | build context |
| `--baseline-dockerfile NAME` | `COMPARE_BASELINE_DOCKERFILE` | `Dockerfile` | Dockerfile inside the context (`<baseline>/backend/Dockerfile`) |
| `--candidate-dockerfile NAME` | `COMPARE_CANDIDATE_DOCKERFILE` | `Dockerfile` | Dockerfile inside the candidate root (historical Rust packaging) |
| `--keep-stack` | `COMPARE_KEEP_STACK=1` | off | leave the last stack up |
| `--allow-other-stacks` | `COMPARE_ALLOW_OTHER_STACKS=1` | off | do not abort on `infra` |
| `--overwrite` | `COMPARE_OVERWRITE=1` | off | clear previous harness results in `--out` |
| `--help` | | | usage |

Exit status: `0` when both backends completed (k6 threshold failures are data,
not a script failure); `1` when a build/startup/provisioning step failed or the
report could not be generated.

## Interpreting the report

`compare.md` has one section per workload; `compare.json` carries the same data
with `null` for anything unavailable (never an invented value).

- **Throughput** — `http_reqs.rate` (requests/second) from the k6 summary.
- **Latency** — mean, median, p90, p95, p99 of `http_req_duration` (ms). Read
  p95/p99 together with the failed-request rate: a backend that returns fast
  errors looks fast at the percentiles.
- **Failed request rate** — `http_req_failed.value`. `http_req_failed` counts
  transport errors and 4xx/5xx responses.
- **Checks** — pass rate and failed-check count. Seed/smoke/write workloads
  assert specific status codes (201/200), so check failures are functional.
- **Thresholds** — every k6 threshold with its boolean result, plus a
  pass/fail summary. `compare.json` normalizes k6's summary-export convention
  (which serializes a crossed threshold as `true`) so here `true` means
  **passed**. A phase with a failed threshold is still valid data; it means the
  workload did not meet the suite's bar on that backend.
- **Run status** — `ok`, `threshold FAILED`, `FAILED`, or
  `not run / missing`. A missing or failed phase renders as `n/a`; do not infer
  numbers for it.
- **CPU / memory** — `docker stats` for the **API container only**, sampled
  every 2–3 s (one `--no-stream` snapshot per interval; `100%` = one core). It
  excludes PostgreSQL, MongoDB and k6. Postgres/Mongo are identical in both
  runs; k6 is the same image. Treat these as directional, not precise.
- Overall backend status is derived from the phases actually run.

## Rust image contract

The harness built `--candidate-context` with `--candidate-dockerfile`; both
flowed into compose as `build.context` and `build.dockerfile`. Defaults mirrored
the historical Rust packaging: context = the candidate repository root,
Dockerfile = the Rust Dockerfile inside it. That was required because the
Dockerfile copied the shared SQL migrations from `backend/`. Override both only
if the packaging changes.

The Rust image had to satisfy this contract; the list stays here so future
packaging changes keep the harness assumptions explicit. It must:

- be a **release** build (optimized binary; no dev profile, no hot reload);
- listen on `0.0.0.0:8080` (`PORT`);
- answer `GET /health` with 200 only when ready to serve (used as the compose
  healthcheck). The default probe is `wget -q -O /dev/null
  http://127.0.0.1:8080/health`; if the image has no `wget`, either install one
  or set `COMPARE_API_HEALTHCHECK_CMD` for the run;
- run its PostgreSQL migrations at startup against the fresh database (the
  harness does not run a separate migrate step, matching the Go backend's
  behavior);
- read the same environment contract the compose file sets:
  `PORT`, `DB_HOST`, `DB_PORT`, `DB_USER`, `DB_PASSWORD`, `DB_NAME`,
  `DB_SSLMODE`, `MONGO_URI` (empty), `MONGO_HOST`, `MONGO_PORT`, `MONGO_USER`,
  `MONGO_PASSWORD`, `MONGO_DATABASE`, `JWT_SECRET`, `JWT_EXPIRY`,
  `JWT_REFRESH_EXPIRY`, `AUTH_RATE_LIMIT`, `ENUM_RATE_LIMIT`, and optionally
  `ENVIRONMENT` (empty by default, override with
  `COMPARE_API_ENVIRONMENT`). If the Rust service uses different names, adjust
  its container env (or a compose override); the harness will not translate
  them;
- implement the endpoints and response shapes the reused k6 scripts depend on:
  `POST /api/auth/register` → 201 with `data.tokens.accessToken`,
  `data.tokens.refreshToken`, `data.user.id`; `POST /api/auth/login` →
  200 `{ identifier, password }`; `POST /api/auth/refresh` → 200;
  `GET /api/users/me`; `GET /api/activities`; `GET /api/activities/today`;
  `POST /api/activities` → 201 `{ data: { id } }`;
  `POST /api/activities/:id/record` → 201; `GET /api/notes`; `POST /api/notes`
  → 201; `GET /api/finances/summary?start_date=&end_date=`;
  `GET /api/finances/monthly-stats`; `POST /api/finances/transactions` → 201.
- not require S3: the compose env sets `AWS_ENDPOINT_URL=""`, and the measured
  endpoints do not touch image storage.

No host port is published, so the API is reachable only from the compose
network during a run. Use `--keep-stack` (and the printed project name) if you
need to attach a shell or `curl` from another container for debugging.

## Validation performed

- `bash -n` + `shellcheck` (via `koalaman/shellcheck:stable` container) on the
  harness orchestration script: clean
- `python3 -m py_compile` on the report and summarize scripts, plus synthetic
  rejection cases (failed phase, missing metric, failed requests, differing
  configuration, unavailable resource samples, single input) — each exits `2`
  and writes no output
- `docker compose config` for the comparison compose file (both build contexts,
  healthchecks, no published ports)
- `k6 inspect seed.js` with the pinned k6 image
- A miniature end-to-end run of the harness (Go baseline vs the same Go image
  as a candidate stand-in, 5 users, `smoke`, `seed` and `read-heavy`) to
  exercise compose lifecycle, health wait, provisioning, seeding, k6
  networking, stats capture, cleanup and report generation. This is wiring
  validation, not a benchmark result.
- Three complete Go-vs-Rust comparisons (`20261129T012159Z`,
  `20261129T013304Z`, `20261129T015402Z`) with the full workload set, aggregated
  by the summarize script; see [Results](#results).

## Cleanup / troubleshooting

The script removes its own project (`down -v --rmi local`). If a run is
interrupted hard, remove leftovers explicitly (from the comparison worktree):

```bash
docker compose -p ltcmp-baseline-<runid> -f <harness compose file> down -v
docker compose -p ltcmp-candidate-<runid> -f <harness compose file> down -v
```

Common failures:

- `candidate Dockerfile not found` — the candidate path is wrong or the
  packaging moved. Defaults expected the historical Rust Dockerfile inside the
  candidate repository root, which was also the build context; override with
  `--candidate-context`/`--candidate-dockerfile` only if the packaging changes.
- `api did not become healthy` — read `<role>/api-startup.log` and
  `<role>/api.log`; usually a missing `/health`, a migration error, or a
  healthcheck tool absent from the image.
- `provision produced N/M usable users` — registration failed (auth route
  missing, 429 from a limiter that ignored `AUTH_RATE_LIMIT`, or wrong response
  shape). Inspect `<role>/provision/k6.log`.
- `seed failed` — the backend run is aborted so the dataset cannot silently
  diverge; inspect `<role>/seed/k6.log` (usually a missing write endpoint or an
  unexpected status code).
- `the dev compose stack ('infra') is running` — `make stop` first.
