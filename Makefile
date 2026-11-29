# Root Makefile — the single entry point for the life-tracker repo.
#
# Deployment is plain docker compose at the repo root (docker-compose.yml +
# nginx/ + scripts/); `make` / `make help` shows the main commands only;
# `make components` lists the backend/frontend/databases/docker commands and
# `make tests` lists every test command.
#
# The run modes (see docker-compose.yml + scripts/ for the details). One mode
# at a time; stop before switching (ports overlap):
#   make dev           - fast lane: Rust API on the host (:8080; hot reload via
#                        cargo-watch when installed) + compose postgres +
#                        mongodb + `next dev` (:3000). No app containers;
#                        fastest feedback loop. The container modes still run
#                        the Go API.
#   make dev-container - container mode: API as a plain container (:8080) +
#                        postgres + mongodb + frontend on :3000. Prod-built
#                        image + static export; parity check.
#   make dev-full      - container mode + observability (Prometheus, Grafana,
#                        Loki, Promtail, node-exporter).
#
# Recipe convention: backend tooling runs inside `cd backend`; compose and
# scripts run from the repo root. The compose project name is pinned to
# `infra` inside docker-compose.yml (keeps the historical volume/network
# names, so no dev-data migration).

# Host-run Go tooling (air, gotestsum, ...) is installed via `make
# install-tools` into GOPATH/bin, which is often not on PATH — expose it to
# every recipe shell so `air` etc. resolve without shell config changes.
GOPATH_BIN := $(shell go env GOPATH 2>/dev/null)/bin
# Rust tooling lives in rustup's CARGO_HOME/bin (default ~/.cargo/bin), which a
# non-interactive recipe shell never sources — expose it the same way.
CARGO_BIN := $(if $(CARGO_HOME),$(CARGO_HOME),$(HOME)/.cargo)/bin
export PATH := $(CARGO_BIN):$(GOPATH_BIN):$(PATH)

# The mobile key loop uses bash-only `read -n 1` (single keypress); the rest
# of the recipes are POSIX-compatible, so this is safe globally.
SHELL := /bin/bash

GREEN := \033[1;32m
DIM   := \033[2m
RST   := \033[0m

# Fixed dev JWT secret: every worktree points at the same compose `infra`
# databases, so a token signed in one checkout must verify in all the others.
# A per-worktree openssl value silently logs everyone out on worktree switch.
# Value is intentionally NOT in backend's insecureSecrets; prod deployments
# set their own secret and never source this file path.
DEV_JWT_SECRET := dev-jwt-life-tracker-6b3f9c2e7d4a8150b2e6c9f3a7d1e5b0

# Env file for docker commands: root .env when present, else .env.example (dev
# defaults). Absolute so it survives recipe shells; consumed via --env-file
# (variable substitution) and by scripts/migrate.sh.
# Recursively expanded (`=`), not `:=`: a recipe that runs `setup` earlier in
# the same make invocation creates .env, and every later use of $(ENV_FILE)
# (compose --env-file, CHECK_ENV) must see it. With `:=` the value is frozen
# at parse time — before any recipe runs — and a freshly seeded worktree
# still composes with .env.example and fails the JWT placeholder guard.
ENV_FILE = $(if $(wildcard $(CURDIR)/.env),$(CURDIR)/.env,$(CURDIR)/.env.example)

# Compose wrapper (project name pinned in docker-compose.yml).
COMPOSE := docker compose -f docker-compose.yml

.PHONY: help components docs tests dev dev-container dev-full s3-emulator s3-emulator-certs stop test \
	test-backend test-backend-only test-backend-coverage test-backend-e2e \
	test-web test-web-e2e test-web-e2e-ui test-shared test-mobile \
	loadtest loadtest-% loadtest-stack-up loadtest-stack-down \
	backend-dev backend-start setup install-tools code-check hooks \
	backend-rust-check backend-rust-fmt backend-rust-clippy \
	test-backend-rust backend-rust-build backend-rust-dev \
	fe-run-dev fe-build-dev fe-logs-dev fe-shell-dev fe-clean \
	fe-docker-up fe-docker-down fe-docker-restart \
	db-up db-down db-remove db-test-up db-test-down db-test-remove \
	frontend-up frontend-down \
	mobile mobile-rebuild mobile-logs mobile-stop \
	e2e-mobile api-up generate-apk \
	monitoring-up monitoring-down dev-migrate deploy-frontend

.DEFAULT_GOAL := help

help:
	@printf "$(GREEN)  Life Tracker$(RST)\n"
	@printf "  Run from the repo root.\n"
	@printf "\n"
	@printf "$(GREEN)  RUN$(RST) — one mode at a time; stop before switching\n"
	@printf "    make dev            fast lane: Rust api :8080 · next dev (web :3000) · compose db\n"
	@printf "    make dev-container  container mode: API :8080 · postgres · mongo · web :3000\n"
	@printf "    make s3-emulator    S3 emulator for image uploads (AWS Emulator :9297, loopback)\n"
	@printf "    make dev-full       container mode + observability: Prometheus :9090 · Grafana :3001\n"
	@printf "    make %-18s %s\n" "mobile" "mobile dev loop: emulator + API + gradle install · [R] rebuild app"
	@printf "    make %-18s %s\n" "e2e-mobile" "Maestro smoke e2e: boots emulator + API + app, runs the flow"
	@printf "    make %-18s %s\n" "generate-apk" "signed release APK → ~/Desktop (assemble + zipalign + sign)"
	@printf "\n"
	@printf "$(GREEN)  STOP$(RST)\n"
	@printf "    make stop           stops EVERYTHING, whichever mode is running\n"
	@printf "\n"
	@printf "$(GREEN)  TEST$(RST)\n"
	@printf "    make test           all unit suites: backend · shared · web · mobile\n"
	@printf "    make test-backend   backend unit/integration — full list: make tests\n"
	@printf "    make test-web       web component tests — full list: make tests\n"
	@printf "    make tests          every test command (unit · e2e · coverage)\n"
	@printf "    make loadtest       k6 full suite — also: loadtest-breakpoint / -soak / -tap\n"
	@printf "\n"
	@printf "$(GREEN)  RUST$(RST) — backend of the fast lane; container modes still run Go\n"
	@printf "    make backend-rust-check   fmt check + clippy -D warnings (aggregate)\n"
	@printf "    make backend-rust-fmt     cargo fmt --all -- --check\n"
	@printf "    make backend-rust-clippy  cargo clippy --all-targets -- -D warnings\n"
	@printf "    make test-backend-rust    cargo test (DB tests need TEST_* env)\n"
	@printf "    make backend-rust-build   cargo build --release --locked --bins\n"
	@printf "    make backend-rust-dev     run the Rust API only (:8080, no frontend)\n"
	@printf "\n"
	@printf "$(GREEN)  DOCS$(RST)\n"
	@printf "    make docs           build + open the docs page (docs/index.html, self-contained)\n"
	@printf "\n"
	@printf "$(DIM)  ── component-level ──────────────────────────────────────────────$(RST)\n"
	@printf "\n"
	@printf "    Components: 🧠 backend · 🖥️  frontend · 🗄️  databases · 🐳 docker\n"
	@printf "    Run $(GREEN)%s$(RST) to see the full list\n" "make components"
	@printf "    Run $(GREEN)%s$(RST) for every test command (details: docs/tests.md)\n" "make tests"

components:
	@printf "\n"
	@printf "$(GREEN)  🧠 Backend only$(RST)\n"
	@printf "    make %-18s %s\n" "backend-dev"      "hot-reload Go app with air (container modes use Go; make dev uses Rust)"
	@printf "    make %-18s %s\n" "backend-start"    "setup + backend-dev"
	@printf "    make %-18s %s\n" "setup"            "create .env from .env.example"
	@printf "    make %-18s %s\n" "code-check"       "gofumpt + golangci-lint (with --fix)"
	@printf "    make %-18s %s\n" "install-tools"    "gofumpt, golangci-lint, air, gotestsum"
	@printf "    make %-18s %s\n" "hooks"            "install git hooks (backend/.githooks)"
	@printf "    make %-18s %s\n" "backend-rust-check" "Rust fmt check + clippy -D warnings"
	@printf "    make %-18s %s\n" "test-backend-rust"  "Rust cargo test"
	@printf "    make %-18s %s\n" "backend-rust-build" "Rust release build"
	@printf "    make %-18s %s\n" "backend-rust-dev"   "run the Rust API only — what make dev uses"
	@printf "\n"
	@printf "$(GREEN)  🖥️  Frontend only$(RST)\n"
	@printf "    make %-18s %s\n" "fe-run-dev"       "dev container with hot reload on :3000"
	@printf "    make %-18s %s\n" "fe-build-dev"     "build the dev image"
	@printf "    make %-18s %s\n" "fe-logs-dev"      "follow dev container logs"
	@printf "    make %-18s %s\n" "fe-shell-dev"     "shell into the dev container"
	@printf "    make %-18s %s\n" "fe-docker-up"     "prod-build container on :3000 (bakes prod API URL)"
	@printf "    make %-18s %s\n" "fe-docker-down"   "stop/remove the prod-build container"
	@printf "    make %-18s %s\n" "fe-docker-restart" "fe-docker-down + fe-docker-up"
	@printf "    make %-18s %s\n" "fe-clean"         "remove containers + images + docker prune"
	@printf "\n"
	@printf "$(GREEN)  🗄️  Databases (the run modes manage their own)$(RST)\n"
	@printf "    make %-18s %s\n" "db-up"            "start dev databases"
	@printf "    make %-18s %s\n" "db-down"          "stop dev databases"
	@printf "    make %-18s %s\n" "db-remove"        "remove dev databases and volumes"
	@printf "    make %-18s %s\n" "db-test-up"       "start test databases"
	@printf "    make %-18s %s\n" "db-test-down"     "stop test databases"
	@printf "    make %-18s %s\n" "db-test-remove"   "remove test databases and volumes"
	@printf "\n"
	@printf "$(GREEN)  🐳 Docker$(RST)\n"
	@printf "    make %-18s %s\n" "frontend-up"      "serve static export at :3000 (nginx; /api -> api:8080)"
	@printf "    make %-18s %s\n" "frontend-down"    "stop the frontend container"
	@printf "    make %-18s %s\n" "deploy-frontend"  "build static export, copy into the web volume"
	@printf "    make %-18s %s\n" "monitoring-up"    "Prometheus, Grafana, Loki, Promtail, node-exporter"
	@printf "    make %-18s %s\n" "monitoring-down"  "stop the monitoring stack"
	@printf "\n"
	@printf "$(GREEN)  📱 Mobile (Kotlin)$(RST)\n"
	@printf "    make %-18s %s\n" "mobile" "one command dev loop: emulator + build + API + launch"
	@printf "    %-24s %s\n" "" "then stays open: [R] rebuild+reinstall · Enter relaunch · q quit"
	@printf "    make %-18s %s\n" "mobile-rebuild" "rebuild the Kotlin app + reinstall (same as the [R] key)"
	@printf "    make %-18s %s\n" "mobile-logs"      "tail the API log"
	@printf "    make %-18s %s\n" "mobile-stop"      "stop what make mobile started (pidfiles)"
	@printf "    make %-18s %s\n" "generate-apk" "signed release APK → ~/Desktop (assemble + zipalign + sign)"

# --- Docs ---
#
# docs/ markdown files are the source of truth; docs/build.js inlines them
# (+ the vendored marked parser) into a single self-contained docs/index.html
# that works over file://, styled like the app (see styles.md). Re-run `make
# docs` after editing any markdown to regenerate and open the page.
docs:
	node docs/build.js
	@xdg-open docs/index.html >/dev/null 2>&1 || \
		explorer.exe "$$(wslpath -w docs/index.html)" >/dev/null 2>&1 || \
		echo "✓ built docs/index.html — open it in a browser"

# --- Run modes ---

# Fast lane: the Rust API runs on the host and hot-reloads with cargo-watch
# when it is installed (plain `cargo run` otherwise — re-run after edits). It
# reads the root .env via the same walk-up discovery as Go, so DB hosts stay
# localhost; frontend hot-reloads with `next dev` hitting the API directly on
# :8080 (the API's CORS middleware allows it in dev). Databases run in compose
# via db-up; the API runs its embedded migrations on every (re)start, so no
# explicit migrate step is needed. Ctrl-C stops the API + the frontend; the
# databases stay up (make stop / make db-down to stop them).
RUST_RUN = if command -v cargo-watch >/dev/null 2>&1; then \
		cargo watch -x 'run --bin life-tracker-api'; \
	else \
		echo "==> cargo-watch not installed: single run, no hot reload (cargo install cargo-watch to enable)"; \
		cargo run --bin life-tracker-api; \
	fi
# Go tooling lives in GOPATH/bin via `make install-tools`; Rust tooling comes
# from rustup. Fail fast with the fix instead of starting the frontend and
# erroring later.
CHECK_AIR = command -v air >/dev/null 2>&1 || { echo "air not found — run 'make install-tools'"; exit 1; };
CHECK_CARGO = command -v cargo >/dev/null 2>&1 || { echo "cargo not found — install Rust from https://rustup.rs"; exit 1; };
# The backend exits at startup when JWT_SECRET is a placeholder — the frontend
# would build fine and then fail every fetch. Known-weak values are defined in
# backend/internal/config (insecureSecrets) and mirrored in
# backend-rust/src/config.rs; the ($(...)? form also matches an empty/missing
# value so .env files seeded straight from .env.example are caught before the
# API spawns.
CHECK_ENV = grep -Eq '^JWT_SECRET=(your-secret-key-here|default-secret-change-this|dev-secret-change-me|changeme|secret)?$$' $(ENV_FILE) 2>/dev/null && { \
		echo "JWT_SECRET is an insecure placeholder in $(notdir $(ENV_FILE)) — fix with:"; \
		echo '  sed -i "s|^JWT_SECRET=.*|JWT_SECRET=dev-jwt-life-tracker-6b3f9c2e7d4a8150b2e6c9f3a7d1e5b0|" .env'; \
		exit 1; \
	} || true

# The S3 emulator is in-memory and `make stop` removes it; a backend boot
# in the emulator lane (AWS_ENDPOINT_URL set) then hard-fails after its
# EnsureBucket retry window. Re-create it (idempotent up) whenever the lane
# is requested, so `make stop` + `make dev` self-heals.
ENSURE_S3_EMULATOR = if grep -qE '^AWS_ENDPOINT_URL=..' $(ENV_FILE) 2>/dev/null; then \
		echo "==> AWS_ENDPOINT_URL set: ensuring S3 emulator (aws-emulator + s3-pipe)"; \
		$(MAKE) --no-print-directory s3-emulator; \
	fi

dev: setup db-up
	@echo "==> fast lane: Rust API :8080 + next dev :3000 + compose databases"
	$(CHECK_CARGO)
	@echo "==> env file: $(notdir $(ENV_FILE))"
	@[ -f "$(ENV_FILE)" ] || (echo ".env/.env.example not found — run 'make setup'"; exit 1)
	$(CHECK_ENV)
	@$(ENSURE_S3_EMULATOR)
	@if docker ps --format '{{.Names}}' 2>/dev/null | grep -qx golang_api_server; then \
		echo "✗ the Go api container is holding :8080 — run 'make stop' first"; exit 1; \
	fi
	@until docker exec golang_api_postgres pg_isready -U postgres >/dev/null 2>&1; do sleep 1; done
	@[ -d frontend/node_modules ] || (echo "==> installing frontend deps"; cd frontend && npm install)
	@echo "==> frontend: next dev on :3000 (NEXT_PUBLIC_API_URL -> :8080/api)"
# setsid gives the frontend its own process group so the cleanup kill
# (`kill -- -$$fe_pid`) takes down the whole npm -> node -> next-server tree;
# killing just the npm pid leaves next-server orphaned, holding :3000.
	setsid sh -c 'cd frontend && NEXT_PUBLIC_API_URL=http://localhost:8080/api exec npm run dev' & \
	fe_pid=$$!; \
	trap 'kill -- -$$fe_pid 2>/dev/null' EXIT INT; \
	echo "==> backend: cargo on :8080 (Ctrl-C stops both)"; \
	cd backend-rust && $(RUST_RUN); \
	status=$$?; kill -- -$$fe_pid 2>/dev/null; exit $$status

# Certificates dir the aws-emulator container writes its per-start TLS cert
# into. Must exist and be writable by the emulator's container uid (1000) on
# any host (CI's runner user owns it and runs as a different uid).
s3-emulator-certs:
	@mkdir -p docker/aws-emulator/certs
	@chmod 0777 docker/aws-emulator/certs

# Container mode: api + databases + frontend, no observability.
dev-container: setup s3-emulator-certs
	@echo "==> container mode: api + postgres + mongodb + frontend"
	@echo "==> env file: $(notdir $(ENV_FILE))"
	@[ -f "$(ENV_FILE)" ] || (echo ".env/.env.example not found — run 'make setup'"; exit 1)
	$(COMPOSE) --env-file $(ENV_FILE) --profile aws-emulator up -d --build
	@echo "==> migrations"
	@$(MAKE) --no-print-directory dev-migrate
	@echo "==> frontend (nginx /api -> api:8080)"
	bash scripts/deploy-frontend.sh
	@echo ""
	@echo "Container mode ready:"
	@echo "  API:      http://localhost:8080/api"
	@echo "  Frontend: http://localhost:3000  (proxies /api to :8080)"
	@echo "  S3:       AWS Emulator on :9297 (used when AWS_ENDPOINT_URL is set in $(notdir $(ENV_FILE)))"

# Host lane helper: start just the S3 emulator for `make dev` (the api runs
# on the host and talks plain HTTP to the s3-pipe bridge — the shipped
# AWS_ENDPOINT_URL default in .env.example; the api re-reads .env on every
# air rebuild). The s3-pipe bridge (plain HTTP on loopback :9298) is part
# of the lane: next dev's same-origin image rewrite proxies to it.
s3-emulator: s3-emulator-certs
	$(COMPOSE) --env-file $(ENV_FILE) --profile aws-emulator up -d aws-emulator s3-pipe
	@echo "S3 emulator ready: https://127.0.0.1:9297 + s3-pipe bridge http://127.0.0.1:9298 (loopback only)"

# Container mode + observability (Prometheus, Grafana, Loki, Promtail,
# node-exporter). Prometheus scrapes api:8080; Grafana on :3001.
dev-full: setup s3-emulator-certs
	@echo "==> container mode + observability"
	@echo "==> env file: $(notdir $(ENV_FILE))"
	@[ -f "$(ENV_FILE)" ] || (echo ".env/.env.example not found — run 'make setup'"; exit 1)
	$(COMPOSE) --env-file $(ENV_FILE) --profile observability --profile aws-emulator up -d --build
	@echo "==> migrations"
	@$(MAKE) --no-print-directory dev-migrate
	@echo "==> frontend (nginx /api -> api:8080)"
	bash scripts/deploy-frontend.sh
	@echo ""
	@echo "Container mode + observability ready:"
	@echo "  API:         http://localhost:8080/api"
	@echo "  Frontend:    http://localhost:3000  (proxies /api to :8080)"
	@echo "  Prometheus:  http://localhost:9090  (targets: api:8080, node-exporter)"
	@echo "  Grafana:     http://localhost:3001  (admin/admin by default)"
	@echo "  Loki:        http://localhost:3100"

# Stops whichever mode is up: compose down ignores profiles only when they are
# passed — pass them all explicitly so every service of the project (including
# observability + loadtest) is removed, plus the running web container.
stop:
	$(COMPOSE) --profile observability --profile loadtest --profile aws-emulator --profile rust down
	@# `make dev`'s frontend runs on the host, not in compose — compose down
	@# can't stop it. Kill any next dev / next-server belonging to this repo
	@# (next-server retitles its cmdline, so match it via /proc cwd instead).
	@pkill -f "$(CURDIR)/frontend/node_modules/.bin/[n]ext" 2>/dev/null; \
	for pid in $$(pgrep -f '[n]ext-server' 2>/dev/null); do \
		[ "$$(readlink /proc/$$pid/cwd 2>/dev/null)" = "$(CURDIR)/frontend" ] && kill "$$pid" 2>/dev/null; \
	done; true

# Migrations for the container-mode lanes (runs inside a container attached to
# the compose network; the API container also runs its embedded migrations on
# every start, so this is an explicit standalone equivalent).
dev-migrate:
	ENV_FILE='$(ENV_FILE)' bash scripts/migrate.sh

# --- Backend ---

setup:
	@if [ ! -f .env ]; then \
		echo "Creating .env from .env.example..."; \
		cp .env.example .env; \
		sed -i "s|^JWT_SECRET=.*|JWT_SECRET=$(DEV_JWT_SECRET)|" .env; \
		echo "✓ .env created (JWT_SECRET set to the shared dev value). Review and update configuration if needed."; \
	else \
		echo "✓ .env already exists"; \
	fi

backend-start: setup backend-dev

install-tools:
	cd backend && go install mvdan.cc/gofumpt@latest
	cd backend && go install github.com/golangci/golangci-lint/v2/cmd/golangci-lint@v2.7.2
	cd backend && go install github.com/air-verse/air@latest
	cd backend && go install gotest.tools/gotestsum@latest

code-check:
	cd backend && gofumpt -l -w .
	cd backend && golangci-lint run --fix ./...

hooks:
	cd backend && git config core.hooksPath .githooks
	cd backend && chmod +x .githooks/*

backend-dev: hooks db-up
	$(CHECK_AIR)
	$(CHECK_ENV)
	@$(ENSURE_S3_EMULATOR)
	@until docker exec golang_api_postgres pg_isready -U postgres >/dev/null 2>&1; do sleep 1; done
	# config.Load() walks up from backend/ and picks up the root .env.
	cd backend && air -c .air.toml

# --- Rust backend ---
#
# The Rust rewrite lives in backend-rust/. It is the backend behind `make dev`
# (the host fast lane); the container modes (`dev-container`, `dev-full`, prod)
# still build the Go API. Both APIs bind :8080, so run one at a time.
backend-rust-check: backend-rust-fmt backend-rust-clippy

backend-rust-fmt:
	cd backend-rust && cargo fmt --all -- --check

backend-rust-clippy:
	cd backend-rust && cargo clippy --all-targets --locked -- -D warnings

test-backend-rust:
	cd backend-rust && cargo test --all-targets --locked

backend-rust-build:
	cd backend-rust && cargo build --release --locked --bins

backend-rust-dev: db-up
	$(CHECK_CARGO)
	$(CHECK_ENV)
	cd backend-rust && $(RUST_RUN)

# Essential E2E: production router + real JWT auth middleware against the
# compose test DBs. Guarded by the `e2e` build tag, so the regular suite
# (`make test-backend`, part of the `make test` aggregate) stays fast. Does
# not truncate shared tables — uses unique users per run, so it coexists with
# unit/integration runs on the same DBs.
test-backend-e2e: db-test-up
	cd backend && ENVIRONMENT=test gotestsum --format=short-verbose -- -race -tags=e2e ./tests/e2e/...; \
	TEST_EXIT=$$?; \
	$(MAKE) -C $(CURDIR) db-test-down; \
	exit $$TEST_EXIT

# Browser E2E (Playwright, headed chromium). Prompts for the lane to target:
#   [1] container lane (`make dev-container` — nginx static export on :3000
#       proxying /api to the backend; what CI runs), or
#   [2] dev lane (`make dev` — next dev on :3000, API on :8080 directly).
# Runs headed so the browser is visible. CI keeps the headless container lane
# (`npm run test:e2e`, also wrapped by `make test-web-e2e`); this target is
# local-dev only.
# E2E_SLOWMO_MS=<ms> delays every browser operation so the flow is watchable.
test-web-e2e-ui:
	@echo "E2E UI lane:"; \
	echo "  [1] containers  make dev-container — nginx :3000 with /api proxy (what CI runs)"; \
	echo "  [2] dev         make dev — next dev :3000, API on :8080 directly"; \
	echo "  (slow it down: make test-web-e2e-ui E2E_SLOWMO_MS=400)"; \
	printf "Select lane [1/2] (default 1): "; \
	lane=$$(IFS= read -r l </dev/tty 2>/dev/null && echo "$$l" || echo 1); \
	lane=$${lane:-1}; \
	CHROME=$$(cd frontend && node -e "try{process.stdout.write(require('@playwright/test').chromium.executablePath())}catch(e){process.exit(1)}" 2>/dev/null); \
	if [ -z "$$CHROME" ] || [ ! -f "$$CHROME" ]; then \
		echo "chromium not installed for Playwright."; \
		echo "run: cd frontend && npx playwright install chromium"; \
		exit 1; \
	fi; \
	if [ "$$lane" = "2" ]; then \
		curl -sf http://localhost:3000 >/dev/null || { echo "dev server not up on :3000 — run 'make dev' first"; exit 1; }; \
		curl -sf http://localhost:8080/health >/dev/null || { echo "API not up on :8080 — run 'make dev' first"; exit 1; }; \
		echo "==> dev lane: next dev :3000, API :8080 (direct, CORS wildcard)"; \
		cd frontend && E2E_SLOWMO_MS=$(E2E_SLOWMO_MS) PLAYWRIGHT_API_URL=http://localhost:8080/api npx playwright test --headed; \
	else \
		curl -sf http://localhost:3000/env-config.js >/dev/null || { echo "container lane not up on :3000 (a dev server doesn't count) — run 'make dev-container' first"; exit 1; }; \
		echo "==> container lane: nginx :3000 with /api proxy"; \
		cd frontend && E2E_SLOWMO_MS=$(E2E_SLOWMO_MS) npx playwright test --headed; \
	fi

# --- Tests ---
#
# Naming convention: test-<component>[-<kind>], e.g. test-backend-e2e.
# `make test` is the aggregate of every unit/component suite (no E2E — the
# E2E/performance lanes need infrastructure and run slower; make lists them
# all). The full command list: `make tests` or docs/tests.md.

# Unit-first ordering so failures surface before the slower backend suite
# (which boots isolated Docker test DBs). No E2E inside — see `tests`.
test: test-shared test-web test-mobile test-backend

# Backend unit + integration suite against the isolated compose test DBs
# (postgres :5433 / mongodb :27018 via backend/.env.test) + race detector.
# Renamed from `test` so `test` could become the all-suites aggregate.
test-backend: db-test-up
	cd backend && ENVIRONMENT=test gotestsum --format=short-verbose -- -race -p 1 ./...; \
	TEST_EXIT=$$?; \
	$(MAKE) -C $(CURDIR) db-test-down; \
	exit $$TEST_EXIT

# Same suite against already-running test DBs (no up/down dance) — for a
# fast loop next to a manual `make db-test-up`.
test-backend-only:
	cd backend && ENVIRONMENT=test gotestsum --format=short-verbose -- -race -p 1 ./...

# Same suite plus a coverage profile (report-only; thresholds are ratcheted
# against this baseline later).
test-backend-coverage: db-test-up
	cd backend && ENVIRONMENT=test gotestsum --format=short-verbose -- -race -p 1 -coverprofile=./coverage.out ./...; \
	TEST_EXIT=$$?; \
	$(MAKE) -C $(CURDIR) db-test-down; \
	go tool cover -func=./coverage.out | tail -1; \
	exit $$TEST_EXIT

# Shared package unit tests (vitest, node env): pure TS consumed from source
# by web and mobile, so one suite protects both consumers.
test-shared:
	npm test -w @life-tracker/shared

# Web component tests: vitest + Testing Library under jsdom; the network is
# never hit — @shared services are vi.mocked. Renamed from `test-frontend`
# (user-facing names now match the test-web* family).
test-web:
	cd frontend && npm test

# Web E2E, headless — the lane frontend-ci.yml runs. Playwright specs against
# the full-stack container lane (nginx :3000 static export proxying /api to
# the api container). Needs `make dev-container` up: a bare `next dev` server
# on :3000 is NOT enough (no /env-config.js, no /api proxy). For a headed run
# with lane selection, use `make test-web-e2e-ui`.
test-web-e2e:
	@curl -sf http://localhost:3000/env-config.js >/dev/null || (echo "container lane not up on :3000 (a dev server doesn't count) — run 'make dev-container' first"; exit 1)
	@# A protected route must return 401 through the /api proxy: proves nginx is
	@# proxying AND the backend is alive (the retry lane guards in CI use the
	@# compose network; here everything must work from the host).
	@code=$$(curl -s -o /dev/null -w '%{http_code}' http://localhost:3000/api/users/me); \
	[ "$$code" = "401" ] || (echo "API not reachable through the /api proxy on :3000 (HTTP $$code) — check the containers ('docker ps', 'make dev-container' logs)"; exit 1)
	cd frontend && npx playwright test

# Kotlin unit tests across all mobile Gradle modules.
test-mobile:
	cd apps/mobile && ./gradlew test

# The full test command list that `make help` only samples. Printed here so
# discovery doesn't require opening docs; docs/tests.md is the detailed
# source of truth (commands, what each suite covers, conventions).
tests:
	@printf "\n"
	@printf "$(GREEN)  Tests — every command$(RST)  (details in docs/tests.md)\n"
	@printf "    make %-24s %s\n" "test" "all unit suites: shared · web · mobile · backend (no E2E)"
	@printf "    make %-24s %s\n" "test-backend" "backend unit/integration — isolated test DBs + race detector"
	@printf "    make %-24s %s\n" "test-backend-only" "backend suite against already-running test DBs (no up/down)"
	@printf "    make %-24s %s\n" "test-backend-coverage" "backend suite + coverage profile (report-only)"
	@printf "    make %-24s %s\n" "test-backend-e2e" "backend E2E — production router + real JWT (build tag e2e)"
	@printf "    make %-24s %s\n" "test-backend-rust" "Rust cargo test (optional; DB tests skip without TEST_* env)"
	@printf "    make %-24s %s\n" "test-web" "web component tests (vitest + Testing Library)"
	@printf "    make %-24s %s\n" "test-web-e2e" "web E2E headless (Playwright) — needs 'make dev-container' up"
	@printf "    make %-24s %s\n" "test-web-e2e-ui" "web E2E headed (Playwright) — prompts for lane, local only"
	@printf "    make %-24s %s\n" "test-shared" "shared package unit tests (vitest, node env)"
	@printf "    make %-24s %s\n" "test-mobile" "Kotlin unit tests (all mobile Gradle modules)"
	@printf "    make %-24s %s\n" "loadtest" "k6 full suite (also loadtest-<scenario>) — see loadtest.md"
	@printf "    make %-24s %s\n" "db-test-up/down/remove" "manage the backend test databases manually"

# --- Load testing in CI ---

# Backend service + test DBs only (no observability, no Prometheus): the lane
# the nightly k6 suite runs against. Heavy scenarios stay out of PRs entirely.
loadtest-stack-up:
	$(MAKE) -C loadtest stack-up

loadtest-stack-down:
	$(MAKE) -C loadtest stack-down

# Delegate every `make loadtest-<target>` to loadtest/Makefile, forwarding
# command-line variables (USERS=500, RATE=600, BASE_URL=..., ...).
# Plain `make loadtest` runs the full suite (see loadtest/Makefile `run`).
loadtest:
	$(MAKE) -C loadtest run

loadtest-%:
	$(MAKE) -C loadtest $*

# --- Frontend (local docker, outside the compose stack) ---

fe-docker-up:
	cd frontend && docker build \
		--build-arg NEXT_PUBLIC_API_URL=https://api.example.com/api \
		-t nextjs-app:latest .
	cd frontend && docker run -d \
		--name nextjs-app \
		-p 3000:3000 \
		--restart unless-stopped \
		nextjs-app:latest
	@echo "App running at http://localhost:3000"

fe-docker-down:
	-docker stop nextjs-app
	-docker rm nextjs-app

fe-docker-restart: fe-docker-down fe-docker-up

fe-build-dev:
	cd frontend && docker build -f Dockerfile.dev -t nextjs-app-dev:latest .

fe-run-dev: fe-build-dev
	cd frontend && docker run -d \
		--name nextjs-app-dev \
		-p 3000:3000 \
		-v $(CURDIR)/frontend:/app \
		-v /app/node_modules \
		nextjs-app-dev:latest
	@echo "Development container running at http://localhost:3000"

fe-clean: fe-docker-down
	-docker stop nextjs-app-dev
	-docker rm nextjs-app-dev
	-docker rmi nextjs-app:latest
	-docker rmi nextjs-app-dev:latest
	docker system prune -f

fe-logs-dev:
	docker logs -f nextjs-app-dev

fe-shell-dev:
	docker exec -it nextjs-app-dev /bin/sh

# --- Databases (postgres + mongodb via the root compose file) ---
# Dev and test DBs are the same services with different env files (.env vs
# backend/.env.test): separate containers, ports (:5432/:27017 vs
# :5433/:27018), volumes and network (see docker-compose.yml).

db-up: setup
	@[ -f "$(ENV_FILE)" ] || (echo ".env/.env.example not found — run 'make setup'"; exit 1)
	$(COMPOSE) --env-file $(ENV_FILE) up -d postgres mongodb

db-down:
	$(COMPOSE) --env-file $(ENV_FILE) stop postgres mongodb

db-remove:
	$(COMPOSE) --env-file $(ENV_FILE) rm -sf postgres mongodb
	docker volume rm -f infra_postgres_data infra_mongodb_data infra_mongodb_config

# db-test-* commands layer .env.example (covers the grafana password guard)
# under backend/.env.test (wins for every DB/substitution variable).

db-test-up:
	@[ -f backend/.env.test ] || (echo "backend/.env.test not found"; exit 1)
	$(COMPOSE) --env-file .env.example --env-file backend/.env.test up -d postgres mongodb

db-test-down:
	@[ -f backend/.env.test ] || (echo "backend/.env.test not found"; exit 1)
	$(COMPOSE) --env-file .env.example --env-file backend/.env.test stop postgres mongodb

db-test-remove:
	@[ -f backend/.env.test ] || (echo "backend/.env.test not found"; exit 1)
	$(COMPOSE) --env-file .env.example --env-file backend/.env.test rm -sf postgres mongodb
	docker volume rm -f infra_postgres_test_data infra_mongodb_test_data infra_mongodb_test_config

# --- Monitoring ---

monitoring-up:
	$(COMPOSE) --env-file $(ENV_FILE) --profile observability up -d node-exporter prometheus grafana loki promtail

monitoring-down:
	$(COMPOSE) --env-file $(ENV_FILE) stop node-exporter prometheus grafana loki promtail

# --- Frontend container (nginx; part of the compose stack) ---

frontend-up:
	$(COMPOSE) --env-file $(ENV_FILE) up -d web
	@echo "App running at http://localhost:3000"

frontend-down:
	$(COMPOSE) --env-file $(ENV_FILE) stop web

# Build the static export and copy it into the running web container.
deploy-frontend: frontend-up
	bash scripts/deploy-frontend.sh

# --- Android (Kotlin app: WSL2 -> emulator on Windows · native Linux/Fedora -> all local) ---
#
# Host auto-detected via wslpath (only exists inside WSL); force either mode
# with WSL=1 or WSL=0. Pattern inherited from build/mobile-dev-loop.
#
#   WSL2: the emulator runs on the Windows host (no USB/KVM passthrough in
#   WSL); the bridge is adb.exe via interop. 10.0.2.2 (the emulator's host
#   alias) reaches the Windows loopback ONLY with mirrored networking
#   (%USERPROFILE%\.wslconfig). Debug builds accept cleartext to 10.0.2.2;
#   release is https-only.
#
#   Native Linux (Fedora default): everything local — SDK adb/emulator, KVM,
#   ANDROID_HOME=$(HOME)/Android/Sdk. Make sure a JDK 21 is present and an
#   AVD exists (Android Studio Device Manager or avdmanager). The API ships
#   at the production URL; for the emulator set the in-app override
#   (Profile > API URL) to http://10.0.2.2:8080/api.
#
# The Gradle project under apps/mobile is fully committed (no prebuild).

# Both recipes pass `-gpu host`: the emulator's BUNDLED SwiftShader GLES
# library segfaults on modern Fedora libs (glibc 2.43/mesa 26 — core dump in
# `process_memory_range`) — the host GL stack via `-gpu host` is stable, with
# or without KVM. ACCEL=off therefore is no longer needed; kept as an escape
# hatch (TCG software CPU, slower boot → auto-extended BOOT_WAIT).
#
# Both recipes also pass `-no-snapshot`: quickboot snapshot resume wedges qemu
# on this host (host GL + Mesa: CPU spins, adb stays offline, no boot
# progress), and a snapshot saved by a wedged emulator poisons the next boot.
# Cold boot adds ~20-40s and is reliable; delete
# ~/.android/avd/<avd>.avd/snapshots/default_boot if an old one remains.
ACCEL ?= on
BOOT_WAIT ?= $(if $(filter off,$(ACCEL)),240,120)


ifeq ($(WSL),1)
WIN_ADB ?= /mnt/c/Users/lauti/AppData/Local/Android/Sdk/platform-tools/adb.exe
WIN_EMU ?= /mnt/c/Users/lauti/AppData/Local/Android/Sdk/emulator/emulator.exe
ADB ?= $(WIN_ADB)
EMU ?= $(WIN_EMU)
# Convert repo paths for the Windows-hosted adb.exe.
APK_CONV = wslpath -w
else
ANDROID_HOME ?= $(HOME)/Android/Sdk
ADB ?= $(ANDROID_HOME)/platform-tools/adb
EMU ?= $(ANDROID_HOME)/emulator/emulator
APK_CONV = echo
# gradlew resolves the SDK via apps/mobile/local.properties, but the
# emulator/adb tools come straight from ANDROID_HOME.
export ANDROID_HOME
endif
# On WSL the Windows_HOST AVD name is fixed; on Linux the target falls back
# to the first available AVD when this one is missing.
ANDROID_AVD ?= Pixel_9
ANDROID_PKG ?= com.lifetracker.mobile
# One-command mobile dev loop. Bootstraps everything in order and skips any
# piece already up:
#   1. boots an AVD if no device is attached (waiting for boot); on native
#      Linux, falls back to the first available AVD if $(ANDROID_AVD) is absent,
#   2. builds + installs the debug APK (gradle incremental),
#   3. wires device tcp:8080 (reverse mappings die with the emulator),
#   4. starts the API (:8080) DETACHED (nohup + pidfile) if not already
#      up, then launches the app,
#   5. stays in a key loop: [R] rebuild+reinstall the app (make
#      mobile-rebuild), Enter relaunches it, q exits. Ctrl-C also just exits
#      the loop; the detached API keeps running.
# Everything runs in its own session, so `make` returns in seconds and
# Ctrl-C during startup can't wedge the terminal (learned the hard way:
# interactive background children + make's signal handling deadlock).
# - `make mobile-logs`  tail API + Metro logs
# - `make mobile-stop`  stop exactly what `make mobile` started (pidfiles;
#   an API running from `make dev` is NOT touched)
mobile:
	@avd=$(ANDROID_AVD); \
	if [ "$$($(ADB) get-state 2>/dev/null)" != "device" ]; then \
		if ! "$(EMU)" -list-avds 2>/dev/null | tr -d '\r' | grep -qx "$$avd"; then \
			avd=$$("$(EMU)" -list-avds 2>/dev/null | tr -d '\r' | grep -v '^$$' | head -n 1); \
			echo "==> AVD $(ANDROID_AVD) not found — using first available: $$avd"; \
		fi; \
		[ -n "$$avd" ] || { echo "✗ no AVDs found — create one (Android Studio Device Manager or avdmanager)"; exit 1; }; \
		echo "==> no device attached — starting AVD $$avd"; \
		nohup "$(EMU)" -gpu host -no-snapshot $(if $(filter off,$(ACCEL)),-accel off) -avd "$$avd" >/dev/null 2>&1 & \
	fi; \
	echo "==> waiting for emulator boot"; \
	[ "$(ACCEL)" = off ] && echo "ACCEL=off — TCG boot can take ~5-10 min, be patient"; \
	ok=0; for i in $$(seq 1 $(BOOT_WAIT)); do \
		[ "$$(timeout 10 $(ADB) shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" = "1" ] && ok=1 && break; \
		if [ $$i -ge 6 ] && [ $$i -le 10 ]; then $(ADB) kill-server >/dev/null 2>&1; fi; \
		sleep 2; \
	done; \
	[ "$$ok" = 1 ] || { echo "✗ $$avd did not boot in ~$$(($(BOOT_WAIT)*2/60)) min (KVM segfault guard: retry with ACCEL=off) — check the AVD in Device Manager"; exit 1; }; \
	echo "==> waiting for emulator boot"; \
	ok=0; kicked=0; for i in $$(seq 1 120); do \
		[ "$$(timeout 10 $(ADB) shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" = "1" ] && ok=1 && break; \
		if [ $$kicked = 0 ] && [ $$i -ge 6 ]; then $(ADB) kill-server >/dev/null 2>&1; kicked=1; fi; \
		sleep 2; \
	done; \
	[ "$$ok" = 1 ] || { echo "✗ $(ANDROID_AVD) did not boot within ~4 min — check the AVD name in Android Studio Device Manager"; exit 1; }; \
	echo "✓ emulator booted"
	@if [ ! -x apps/mobile/gradlew ]; then echo "✗ apps/mobile/gradlew missing"; exit 1; fi
	@echo "==> assembleDebug (incremental)"
	cd apps/mobile && ./gradlew :app:assembleDebug
	@echo "==> installing app-debug.apk"
	$(ADB) install -r "$$($(APK_CONV) $$(realpath apps/mobile/android-app/build/outputs/apk/debug/app-debug.apk))"
	@$(ADB) reverse tcp:8080 tcp:8080 >/dev/null 2>&1
	@echo "==> mobile dev mode (detached): API :8080 + $(ANDROID_PKG)"
	@$(MAKE) --no-print-directory api-up
	$(ADB) shell monkey -p $(ANDROID_PKG) 1 >/dev/null 2>&1; \
	echo "✓ $(ANDROID_PKG) launched — Kotlin edits: make mobile-rebuild or [R]"; \
	echo "  dev API note: Profile ⚙ API URL → http://10.0.2.2:8080/api"; \
	echo "  follow logs: make mobile-logs · stop: make mobile-stop"
# Interactive key loop: [R] rebuilds the Kotlin app (gradle assembleDebug +
# reinstall), Enter relaunches, q exits. Skipped when stdin isn't a TTY.
	@if [ -t 0 ]; then \
		echo ""; \
		echo "Keys: [R] rebuild+reinstall app · Enter relaunch · q quit"; \
		while true; do \
			printf "mobile> "; \
			IFS= read -r -n 1 key || { echo; break; }; \
			case "$$key" in \
				"") echo ;; \
				r|R) echo " $$key"; $(MAKE) --no-print-directory mobile-rebuild || echo "✗ rebuild failed — see output above" ;; \
				q|Q) echo " $$key"; echo "✓ bye — the API keeps running (make mobile-stop to stop it)"; break ;; \
				*) echo " $$key"; $(ADB) shell monkey -p $(ANDROID_PKG) 1 >/dev/null 2>&1 && echo "✓ app relaunched" ;; \
			esac; \
		done; \
	fi

# Rebuild the native app and reinstall it on the emulator. What the [R] key in
# `make mobile` runs; also usable directly. The prebuild step is conditional:
# expo prebuild --clean regenerates android/ and forces a full native
# recompile (minutes), so it only runs when something native-affecting
# (app.json, package.json, assets/, plugin/) is newer than the generated
# android/ project. Otherwise Gradle does an incremental build (seconds).
mobile-rebuild:
	@echo "==> assembleDebug (incremental)"
	cd apps/mobile && ./gradlew :app:assembleDebug
	@echo "==> reinstalling app-debug.apk"
	$(ADB) install -r "$$($(APK_CONV) $$(realpath apps/mobile/android-app/build/outputs/apk/debug/app-debug.apk))"
	$(ADB) reverse tcp:8080 tcp:8080 2>/dev/null || true
	$(ADB) shell monkey -p $(ANDROID_PKG) 1 >/dev/null 2>&1
	@echo "✓ reinstalled + relaunched"

# Tail the detached mobile processes' logs (Ctrl-C here is safe — it only
# ends the tail).
mobile-logs:
	@tail -n 30 -f /tmp/lifetracker-api.log

# Stop exactly what `make mobile` started, via its pidfiles. Processes
# started elsewhere (make dev's air, a manual expo start) have no pidfile
# and are left alone; kill them by hand if you need the ports.
mobile-stop:
	@stopped=0; \
	for f in /tmp/lifetracker-api.pid; do \
		if [ -f "$$f" ]; then \
			pid=$$(cat "$$f"); \
			if kill -- -$$pid 2>/dev/null || kill $$pid 2>/dev/null; then \
				echo "✓ stopped $$(basename $$f .pid) (pid $$pid)"; stopped=1; \
			fi; \
			rm -f "$$f"; \
		fi; \
	done; \
	[ "$$stopped" = 1 ] || echo "nothing to stop (no pidfiles found)"

# Signed release APK, one command: assembleRelease + zipalign + apksigner.
# Keystore lives OUTSIDE the repo (~/.keystores) so it's never committed and
# survives worktrees; on first run it's generated with a random password saved
# next to it. The signed APK (versioned name) lands on ~/Desktop for sideload.
# Losing the keystore = no more updates over existing installs, back it up.
RELEASE_KEYSTORE := $(HOME)/keystores/lifetracker-release.keystore
RELEASE_PASSFILE := $(HOME)/keystores/lifetracker.pass

generate-apk:
	@if [ ! -f "$(RELEASE_KEYSTORE)" ]; then \
		echo "==> no release keystore — generating $(RELEASE_KEYSTORE)"; \
		mkdir -p $(HOME)/keystores; \
		pass=$$(tr -dc 'A-Za-z0-9' </dev/urandom | head -c 20); \
		echo "$$pass" > "$(RELEASE_PASSFILE)"; \
		chmod 600 "$(RELEASE_PASSFILE)"; \
		keytool -genkeypair -v -keystore "$(RELEASE_KEYSTORE)" -alias lifetracker \
			-keyalg RSA -keysize 2048 -validity 10000 \
			-storepass "$$pass" -keypass "$$pass" \
			-dname "CN=Life Tracker, OU=Personal, O=Life Tracker, C=AR" >/dev/null; \
		echo "✓ keystore created (password in $(RELEASE_PASSFILE)) — back it up"; \
	fi
	@version=$$(sed -n 's/.*versionName = "\([^"]*\)".*/\1/p' apps/mobile/android-app/build.gradle.kts); \
	echo "==> assembleRelease (v$$version)"; \
	cd apps/mobile && ./gradlew :app:assembleRelease; \
	gradle_exit=$$?; \
	[ $$gradle_exit = 0 ] || exit $$gradle_exit; \
	bt=$$(ls -d $(ANDROID_ROOT)/build-tools/* | sort -V | tail -n 1); \
	echo "==> zipalign + sign ($$bt)"; \
	"$$bt/zipalign" -f 4 android-app/build/outputs/apk/release/app-release-unsigned.apk app-release-aligned.apk && \
	"$$bt/apksigner" sign \
		--ks "$(RELEASE_KEYSTORE)" \
		--ks-pass pass:"$$(cat "$(RELEASE_PASSFILE)")" \
		--key-pass pass:"$$(cat "$(RELEASE_PASSFILE)")" \
		--out app-release-$$version.apk app-release-aligned.apk && \
	rm -f app-release-aligned.apk; \
	cp app-release-$$version.apk $(HOME)/Desktop/lifetracker-v$$version.apk; \
	echo "✓ $(HOME)/Desktop/lifetracker-v$$version.apk (also at apps/mobile/app-release-$$version.apk)"

# --- Mobile e2e (Maestro) — local Linux emulator + local API ---
#
# `make e2e-mobile` is the pre-push gate: boots the Linux AVD, builds a debug
# APK with the local API URL baked in (core/network reads the `apiBaseUrl`
# Gradle property; normal builds keep the production URL), installs it and
# runs every flow in apps/mobile/e2e/flows/ via Maestro (alphabetical order:
# 01-auth must run first; 02-07 reuse its session). Requires Android SDK
# (ANDROID_HOME) and Maestro (install: curl -Ls get.maestro.mobile.dev | bash).
# The auth flow registers a throwaway user against the local API (unique per
# run), walks the hamburger nav, then logs back in with clean app state; the
# social flow targets a second throwaway user seeded via curl below.
#
# Unlike the `mobile` target (Windows adb.exe via WSL interop), this drives
# the Linux SDK directly.

E2E_AVD      ?= Medium_Phone_API_37.0
ANDROID_ROOT ?= $(if $(ANDROID_HOME),$(ANDROID_HOME),$(HOME)/Android/Sdk)
E2E_ADB      ?= $(ANDROID_ROOT)/platform-tools/adb
E2E_EMU      ?= $(ANDROID_ROOT)/emulator/emulator
MAESTRO_BIN  ?= $(HOME)/.maestro/bin/maestro
E2E_API_URL  ?= http://10.0.2.2:8080/api
E2E_PASS     ?= E2eOnly!2026pass

# Ensure the dev API is healthy on :8080 (start db + air if not). Extracted
# from the inline block in `make mobile`; the two stay behaviorally in sync.
# setup first: .env is gitignored so fresh worktrees only have .env.example,
# and CHECK_ENV below fails on its placeholder JWT_SECRET (this is what made
# `make mobile` die after the APK install before the setup hook existed).
api-up: setup
	@if curl -sf --connect-timeout 1 -m 2 http://localhost:8080/health >/dev/null 2>&1; then \
		echo "✓ API already on :8080"; \
	else \
		$(MAKE) --no-print-directory db-up; \
		$(CHECK_AIR) \
		$(CHECK_ENV); \
		until docker exec golang_api_postgres pg_isready -U postgres >/dev/null 2>&1; do sleep 1; done; \
		nohup setsid sh -c 'cd backend && exec air -c .air.toml' >/tmp/lifetracker-api.log 2>&1 & \
		echo $$! > /tmp/lifetracker-api.pid; \
		ok=0; for i in $$(seq 1 60); do curl -sf --connect-timeout 1 -m 2 http://localhost:8080/health >/dev/null 2>&1 && ok=1 && break; sleep 1; done; \
		[ "$$ok" = 1 ] || { echo "✗ API did not come up — tail /tmp/lifetracker-api.log"; exit 1; }; \
		echo "✓ API on :8080 (log: /tmp/lifetracker-api.log)"; \
	fi

e2e-mobile:
	@if [ ! -x "$(MAESTRO_BIN)" ]; then \
		echo "✗ maestro not found at $(MAESTRO_BIN) — install:"; \
		echo "    curl -Ls \"https://get.maestro.mobile.dev\" | bash"; \
		exit 1; \
	fi
	@if [ "$$($(E2E_ADB) get-state 2>/dev/null)" != "device" ]; then \
		echo "==> no device attached — starting AVD $(E2E_AVD)"; \
		nohup "$(E2E_EMU)" -gpu host -no-snapshot $(if $(filter off,$(ACCEL)),-accel off) -avd $(E2E_AVD) >/dev/null 2>&1 & \
	fi; \
	ok=0; for i in $$(seq 1 $(BOOT_WAIT)); do \
		[ "$$($(E2E_ADB) shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" = "1" ] && ok=1 && break; \
		sleep 2; \
	done; \
	[ "$$ok" = 1 ] || { echo "✗ $(E2E_AVD) did not boot in ~$$(($(BOOT_WAIT)*2/60)) min — check Device Manager (KVM segfault guard: ACCEL=off)"; exit 1; }; \
	echo "✓ emulator booted"
	@echo "==> assembleDebug (apiBaseUrl=$(E2E_API_URL))"
	cd apps/mobile && ./gradlew :app:assembleDebug -PapiBaseUrl=$(E2E_API_URL)
	@echo "==> installing app-debug.apk"
	@$(E2E_ADB) install -r "$$(realpath apps/mobile/android-app/build/outputs/apk/debug/app-debug.apk)" || { \
		echo "==> install failed (likely another machine's debug signature) — uninstalling + retrying"; \
		$(E2E_ADB) uninstall $(ANDROID_PKG) >/dev/null 2>&1; \
		$(E2E_ADB) install "$$(realpath apps/mobile/android-app/build/outputs/apk/debug/app-debug.apk)"; \
	}
	@$(MAKE) --no-print-directory api-up
	@echo "==> maestro smoke flows"
	ts=$$(date +%s); \
	target="e2e_t_$$ts"; \
	seed=$$(curl -s -X POST -H 'Content-Type: application/json' \
		-d "{\"email\":\"$$target@test.local\",\"password\":\"$(E2E_PASS)\",\"firstName\":\"E2e\",\"lastName\":\"Target\",\"username\":\"$$target\"}" \
		http://localhost:8080/api/auth/register); \
	echo "$$seed" | grep -q accessToken || { echo "✗ failed to seed social target user — $$seed"; exit 1; }; \
	MAESTRO_CLI_NO_ANALYTICS=1 \
	MAESTRO_E2E_USER="e2e_$$ts" \
	MAESTRO_E2E_EMAIL="e2e_$$ts@test.local" \
	MAESTRO_E2E_PASS="$(E2E_PASS)" \
	MAESTRO_E2E_TARGET_USER="$$target" \
	$(MAESTRO_BIN) test apps/mobile/e2e/flows; \
	status=$$?; \
	[ $$status = 0 ] && echo "✓ mobile e2e passed — safe to commit/push"; \
	exit $$status
