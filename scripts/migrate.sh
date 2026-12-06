#!/usr/bin/env bash
# Run DB migrations against the compose services.
#
# Executes the Rust migration runner (life-tracker-migrate, whose SQL files stay
# golang-migrate-compatible) from the compose `api` image on the compose
# network rather than on the host: host-side tools cannot always reach bridge
# IPs (e.g. Docker Desktop WSL2). The API container runs its embedded
# migrations on every (re)start too — this script is the explicit, standalone
# equivalent.
#
# Env:
#   ENV_FILE   env file with DB/Mongo connection settings. Default: .env at
#              the repo root.
#   NETWORK    docker network to attach to. Default: infra_lifetracker_network
#              (the compose project network; project name is pinned to `infra`
#              in docker-compose.yml).
#   IMAGE      api image that ships the migrate binary. Default:
#              infra-api:latest (`docker compose build api` builds it).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ENV_FILE="${ENV_FILE:-$(realpath "${SCRIPT_DIR}/../.env")}"
NETWORK="${NETWORK:-infra_lifetracker_network}"
IMAGE="${IMAGE:-infra-api:latest}"

if [ ! -f "${ENV_FILE}" ]; then
  echo "ERROR: ${ENV_FILE} not found" >&2
  exit 1
fi

if ! docker image inspect "${IMAGE}" >/dev/null 2>&1; then
  echo "ERROR: image ${IMAGE} not found — build it first:" >&2
  echo "  docker compose -f docker-compose.yml build api" >&2
  exit 1
fi

docker run --rm --network "${NETWORK}" --env-file "${ENV_FILE}" \
  -e DB_HOST=postgres -e MONGO_URI= -e MONGO_HOST=mongodb \
  --entrypoint ./life-tracker-migrate "${IMAGE}" up
echo "  migrations applied"
