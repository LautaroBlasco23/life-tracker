# backend-rust — Life Tracker API (Rust)

Rust rewrite of `backend/` (the Go API). The port is functionally complete:
all 13 Go domains are implemented and the merged OpenAPI surface matches the
Go router's 95 `/api` operations (5 public, 90 protected). It is a single Axum
application over SQLx (PostgreSQL) and the MongoDB driver, preserving the Go
service's middleware order, JWT flow, error envelopes, S3/Secrets Manager
adapters, Prometheus metrics, migration runner and Lambda entrypoint.

**`make dev` runs this Rust API**; the container modes (`dev-container`,
`dev-full`) and every deploy script still build the Go service. The three-run
Go-vs-Rust comparison is published in
[`performance-rust.md`](../docs/performance-rust.md).

Everything the HTTP contract exposes (`/api/*`, `/health`, middleware headers,
error bodies, status codes) is intended to match Go. Unavoidable differences
are listed in [Known differences and limitations](#known-differences-and-limitations).

---

## Status

- **13 domains, 95 operations.** `activity` (11), `auth` (6), `calendar` (5),
  `data` (2), `finance` (14), `note` (7), `note-group` (6), `reminder` (7),
  `routine` (5), `social` (11), `sticky-note` (5), `time` (6), `user` (10).
- **Contract-checked.** `tests/route_contract_api_surface.rs` parses the Go
  `Register*Routes` functions and `backend/endpoints/service.json`, then
  compares both directions against the merged Rust OpenAPI document it builds
  from `domains::all()`. It pins the 95 operations and the five public routes.
- **DB-backed suites exist.** Domain integration tests run against the Go
  suite's isolated test databases when `TEST_POSTGRES_DSN` / `TEST_MONGO_URI`
  are exported; without them they skip cleanly so `cargo test` stays hermetic.
- **Optional packaging.** `backend-rust/Dockerfile` builds from the repository
  root; the compose `rust` profile and `make backend-rust-*` targets never run
  by default. See [Verification](#verification).
- **Performance comparison measured.** Three complete runs with the harness in
  [`scripts/compare-backend-performance.sh`](../scripts/compare-backend-performance.sh)
  are aggregated in [`performance-rust.md`](../docs/performance-rust.md)
  (run IDs `20261129T012159Z`, `20261129T013304Z`, `20261129T015402Z`): read
  latency parity at lower CPU, faster writes at much lower CPU, a mixed-load
  p95 regression, and higher memory use. Medians of three runs are directional,
  not a production guarantee.

---

## Quick start

Rust is installed with rustup's minimal profile; no global packages or sudo are
needed. The crate targets stable Rust 1.94+; locked dependencies (sqlx 0.9)
require that minimum.

```bash
cd backend-rust
rustup component add rustfmt clippy          # once
cargo build
cargo run --bin life-tracker-api             # API on :8080, metrics on :9091
```

Configuration is read from the same environment names as the Go backend, and
`Config::load` performs the same `.env` / `.env.test` discovery walk. During
local development you can point it at the existing compose databases:

```bash
DB_HOST=127.0.0.1 DB_PORT=5432 DB_USER=postgres DB_PASSWORD=... DB_NAME=golang_api \
MONGO_URI='mongodb://admin:password@127.0.0.1:27017' JWT_SECRET=... \
cargo run --bin life-tracker-api
```

Do not commit or paste secret values; the `.env*` files are ignored.

Alternatively, run it as an optional container from the repository root (Go
`api` keeps `:8080`; Rust publishes `:8081` and metrics `:9092`):

```bash
docker compose --profile rust up -d --build api-rust postgres mongodb
```

The image builds with the **repository root** as context because the Dockerfile
copies the shared Go migration files:

```bash
docker build -f backend-rust/Dockerfile -t life-tracker-backend-rust .
```

### Run the whole app against the Rust API

`make dev` from the repository root is the supported loop: it starts the dev
databases in compose, runs this API on `:8080` (hot reload with `cargo-watch`
when installed, otherwise a single `cargo run`) and `next dev` on `:3000`
pointed at it. Prerequisites: `.env` at the repository root (`make setup` once)
and frontend dependencies (`(cd frontend && npm install)` once).

```bash
make dev     # Rust API :8080 + next dev :3000 + postgres + mongodb
make stop    # stop the stack (all profiles) and any host next dev
```

- Web app on `http://localhost:3000` (`next dev`) calling
  `http://localhost:8080/api` cross-origin; local CORS defaults to `*`, and
  neither backend allows `*` when `ENVIRONMENT=production`.
- Metrics on `http://localhost:9091/metrics` (`METRICS_PORT`).

The nginx `web` container always proxies `/api` to the Go `api:8080` service, so
the container lanes (`make dev-container`, `make dev-full`) keep running Go. To
run Rust as a container alongside the Go stack instead, publish it on `:8081`:

```bash
docker compose --profile rust up -d --build api-rust postgres mongodb
```

- Rust API on `http://localhost:8081` (host `RUST_API_PORT` → container `:8080`).
- Metrics on `http://localhost:9092/metrics` (host `RUST_METRICS_PORT` →
  container `:9091`).
- `make stop` tears down the stack (all profiles) and any host `next dev`
  started from this repository.

---

## Architecture

```
src/
├── main.rs                 server/Lambda entrypoint (Go cmd/main parity)
├── bin/migrate.rs          migration CLI (up/down/version/force)
├── config.rs               env contract + validation (Go internal/config)
├── auth/                   claims, JWT signing/verification, AuthUser extractor
├── database/               PostgreSQL pool, MongoDB client/indexes, migrator
├── middleware/             request ID, logger, recovery, headers, CORS,
│                           timezone, Prometheus, JWT, rate limiter
├── infrastructure/         AWS config, S3 image store, secrets, metrics,
│                           JSON logging, pagination
├── server/                 AppState, DomainRoutes, health, OpenAPI, router
├── domains/                13 implemented domain modules (see below)
└── testing.rs              integration-test helpers (TEST_* env vars)
```

Runtime modes match Go:

- `APP_RUNTIME=serverless` → `lambda_http` adapter, no listeners, no
  migrations, no Mongo index creation.
- otherwise → API listener on `PORT` (default `8080`) and metrics listener on
  `9091`, both with graceful shutdown on SIGINT/SIGTERM.

### Domains

| Module | Area | Operations |
|---|---|---|
| `activity` | habits, completion records, streaks, stats | 11 |
| `auth` | register/login/refresh/logout, password/email changes | 6 |
| `calendar` | events and weekly recurrence | 5 |
| `data` | XLSX full-account export/import | 2 |
| `finance` | transactions, payments, movements, summaries | 14 |
| `note` | notes, reordering, note images | 7 |
| `note_group` | note groups and ordering | 6 |
| `reminder` | reminders and completion | 7 |
| `routine` | routines and ordered activities | 5 |
| `social` | follows, subscriptions, public profiles | 11 |
| `sticky_note` | sticky notes | 5 |
| `time` | time records and stats | 6 |
| `user` | profile, images, search, availability checks | 10 |

Each domain keeps the Go layering (`controller`/`http`, `service`, `repository`,
`model`, `dto`) and exposes exactly one entry point:

```rust
pub fn routes() -> DomainRoutes
```

`DomainRoutes` is defined in `src/server/domain.rs`:

```rust
pub struct DomainRoutes {
    /// Mounted under `/api` WITHOUT auth. Paths are relative to `/api`.
    pub public: Router<AppState>,
    /// Mounted under `/api` WITH JWT applied once by the central server.
    pub protected: Router<AppState>,
    /// Optional utoipa fragment merged into `/openapi.json`.
    pub openapi: utoipa::openapi::OpenApi,
}
```

Conventions that keep the surface aligned with Go:

- Paths are relative to `/api`: register `/auth/login`, not `/api/auth/login`.
- `public` and `protected` within a domain, and all domains together, must
  register disjoint method+path pairs. Axum panics on duplicates at startup.
- OpenAPI path attributes are **absolute** (`#[utoipa::path(path = "/api/auth/login")]`)
  because the generated document has no base path, even though axum router
  paths are relative to the `/api` nest.
- The central server merges every domain's `protected` router and applies the
  JWT middleware once with `route_layer`; handlers MUST NOT add JWT middleware
  themselves. This guarantees identical 401 bodies/statuses for all domains.
- `AppState.rate_limits` holds one auth limiter and one enumeration limiter per
  process, matching Go's package-level limiters. `route_layer` wraps every
  route already added, so each limited group is built as its own router and
  merged.
- Errors keep the Go `{"error": "..."}` envelope. Protected handlers take the
  principal with `AuthenticatedUser`; timezone and pagination use the shared
  `Timezone` and `Pagination` extractors.
- Route templates use axum syntax (`{id}`). The logger and Prometheus
  middleware convert them to Gin syntax (`:id`) so log/metric labels remain
  stable across the migration.

Handlers access resources through `State<AppState>`:

```rust
pub struct AppState {
    pub config: Arc<Config>,
    pub db: sqlx::PgPool,                 // PostgreSQL
    pub mongo: mongodb::Database,         // MongoDB
    pub images: Arc<ImageStore>,          // S3
    pub metrics: Arc<AppMetrics>,         // Prometheus registry
    pub auth: AuthConfig,                 // JWT secret / token helpers
    pub rate_limits: RateLimits,          // shared auth + enum limiters
}
```

---

## Environment compatibility

All names/defaults mirror `backend/internal/config/config.go`:

| Variable | Default | Notes |
|---|---|---|
| `ENVIRONMENT` | `dev` | `test` skips production validation and selects `.env.test` |
| `PORT` | `8080` | API listener |
| `GIN_MODE` | `release` | accepted for file compatibility, unused |
| `DB_HOST` / `DB_PORT` | `localhost` / `5432` | PostgreSQL |
| `DB_USER` / `DB_PASSWORD` | `postgres` / `password` | password `password` rejected outside `test` |
| `DB_NAME` | `golang_api` | |
| `DB_SSLMODE` | `disable` | appended to the sqlx URL |
| `MONGO_URI` | built from `MONGO_USER`/`MONGO_PASSWORD`/`MONGO_HOST`/`MONGO_PORT` | falls back to `mongodb://admin:password@localhost:27017` |
| `MONGO_DATABASE` | `life_tracker` | |
| `JWT_SECRET` | `default-secret-change-this` | placeholder rejected outside `test` |
| `JWT_EXPIRY` | `24h` | Go duration syntax |
| `JWT_REFRESH_EXPIRY` | `168h` | |
| `AWS_REGION` | `us-east-1` | |
| `AWS_ENDPOINT_URL` | empty | local emulator lane; enables path-style S3 and bucket provisioning |
| `AWS_ACCESS_KEY_ID` / `AWS_SECRET_ACCESS_KEY` | `test` / `test` | Go-compatible fallback |
| `S3_BUCKET` | `lifetracker-images` | |
| `S3_PUBLIC_URL` | `https://{bucket}.s3.{region}.amazonaws.com`, or `http://127.0.0.1:3000` when `AWS_ENDPOINT_URL` is set | |
| `SECRETS_JWT_NAME` | `life-tracker/jwt-secret` | Secrets Manager secret id |
| `APP_RUNTIME` | empty | `serverless` selects Lambda |
| `CORS_ALLOWED_ORIGINS` | `*` | wildcard rejected in `production` |
| `MAX_BODY_BYTES` | `41943040` (40 MB) | invalid/≤0 values fall back |
| `AUTH_RATE_LIMIT` | `10` | per IP per minute |
| `ENUM_RATE_LIMIT` | `30` | per IP per minute |
| `LOG_LEVEL` | `info` | debug/warn/error, JSON to stdout |

`ENVIRONMENT=prod` (Go's spelling) is used for the Secrets Manager fatal-error
rule; `production` is used for the CORS/Mongo validation rules — both are
preserved exactly.

Go reads the rate-limit globals during package initialization, before dotenv
is loaded; the Rust loader preserves that quirk, so `AUTH_RATE_LIMIT` /
`ENUM_RATE_LIMIT` must be process environment variables (compose/test runners
already do this), not values placed only in `.env`.

---

## Database and migrations

- **Files are reused in place.** The runner reads
  `backend/internal/database/migrations/` at runtime (override with
  `MIGRATIONS_DIR`). Nothing is copied or generated; the Go files remain the
  single source of truth.
- **golang-migrate compatible state.** The runner uses
  `schema_migrations (version bigint primary key, dirty boolean)` and exactly
  the Go driver's `SetVersion` semantics (truncate + insert, dirty set before
  executing, cleared after; a failed migration leaves `dirty = true`).
- **Same advisory lock.** The advisory-lock key is derived with Go's
  CRC32/`1486364155` salt over `current_schema()`, `schema_migrations`,
  `current_database()`, so Rust and Go migrators cannot run concurrently.
- **Missing direction files are empty migrations.** This is why the real
  `000002_seed_categories.down.sql` (no up file) advances the version without
  failing. Verified against a fresh database: versions 1–23 apply, including
  the version-2 skip.
- **Serverless never migrates** (same as Go). It also does not create Mongo
  indexes; that only runs for the long-lived server and the migrate CLI.
- **Mongo indexes** match `internal/database/mongo.go`:
  `{userId:1, activityId:1}` and
  `{userId:1, activityId:1, completionDate:-1}` on `activity_records`, using
  ordered BSON documents.

Migrations run automatically on server startup unless `APP_RUNTIME=serverless`.
The CLI adds down/force support the Go app only exposes through the external
`migrate` binary:

```bash
cargo run --bin life-tracker-migrate -- up
cargo run --bin life-tracker-migrate -- down 1
cargo run --bin life-tracker-migrate -- down all
cargo run --bin life-tracker-migrate -- version
cargo run --bin life-tracker-migrate -- force 23
```

---

## Health, metrics, docs

- `GET /health` always returns `200 {"status":"ok","timestamp":<unix>}` and
  checks both databases. Failures are logged with component names, never
  disclosed in the body.
- `GET /metrics` is served only on `:9091` (separate listener, not published
  by the Go compose setup), exactly like Go. Metric names/labels/buckets match.
  HTTP collectors:
  `lifetracker_http_request_duration_seconds{method,endpoint,status}`,
  `lifetracker_http_requests_total`,
  `lifetracker_http_errors_total`.
- Domain collectors are registered in the same per-instance registry and are
  incremented by the service call sites, never by handlers:
  - user/auth: `lifetracker_user_registrations_total`,
    `lifetracker_active_users`, `lifetracker_auth_attempts_total{result}`,
    `lifetracker_password_changes_total`, `lifetracker_email_changes_total`,
    `lifetracker_token_refreshes_total`,
    `lifetracker_profile_image_uploads_total`,
    `lifetracker_profile_image_deletes_total`.
  - activity: `lifetracker_activities_created_total{frequency}`,
    `lifetracker_activities_updated_total`,
    `lifetracker_activities_deleted_total`,
    `lifetracker_activity_completions_total{frequency}`,
    `lifetracker_activity_completion_reverts_total`,
    `lifetracker_activity_streak_days`,
    `lifetracker_active_activities`,
    `lifetracker_activities_by_frequency{frequency}`,
    `lifetracker_activities_by_daytime{daytime}`.
  - finance: `lifetracker_transactions_created_total{type,category}`,
    `lifetracker_transaction_amount{type,category}`,
    `lifetracker_transactions_updated_total`,
    `lifetracker_transactions_deleted_total`,
    `lifetracker_payments_created_total{type}`,
    `lifetracker_payment_amount{type}`,
    `lifetracker_payments_deleted_total`,
    `lifetracker_fixed_transactions_total{type}`,
    `lifetracker_total_income_amount`,
    `lifetracker_total_outcome_amount`.
  - notes/sticky notes: `lifetracker_notes_created_total`,
    `lifetracker_notes_updated_total`, `lifetracker_notes_deleted_total`,
    `lifetracker_active_notes`, `lifetracker_note_content_length`,
    `lifetracker_note_image_uploads_total`,
    `lifetracker_sticky_notes_created_total`,
    `lifetracker_sticky_notes_updated_total`,
    `lifetracker_sticky_notes_deleted_total`,
    `lifetracker_active_sticky_notes`.
- No metric label carries a user/ownership id. Time-record and database-query
  collectors exist in the Go declarations but are never incremented by any Go
  domain, so they are intentionally not registered here.
- `GET /openapi.json` serves the merged spec; `GET /swagger-ui` serves
  Swagger UI. The spec is built from `domains::all()` at startup and is
  contract-tested against the Go route registrations.

---

## S3 and Secrets Manager

- Behavior of the Go image store is preserved: 10 MB limit, `.jpg/.jpeg/.png/.webp`
  only, exact error messages, `users/{id}/avatar` and
  `notes/{id}/{uuid}{ext}` keys, `{S3_PUBLIC_URL}/{bucket}/{key}` URLs.
- Local emulator lane (`AWS_ENDPOINT_URL`) uses path-style addressing,
  provisions the bucket (create → disable Block Public Access → public-read
  policy) with the Go retry loop, and retries an upload once after re-creating
  a vanished bucket.
- JWT secret resolution: a real `JWT_SECRET` wins; otherwise Secrets Manager is
  queried. Failed lookups are fatal only when `ENVIRONMENT=prod`, matching Go.

---

## Verification

From `backend-rust/`:

```bash
cargo metadata --format-version 1 --no-deps
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --all-targets --locked
cargo build --release --locked --bins
```

The root Makefile wraps the optional lanes: `make backend-rust-check`
(fmt + clippy), `make test-backend-rust`, `make backend-rust-build`,
`make backend-rust-dev`.

Test strategy:

- **Hermetic tests.** Unit tests inside `src/` cover domain logic, DTO
  validation, timezone helpers, pagination, config, migrations and metrics.
  HTTP-level suites (`tests/auth_user_http.rs`, `tests/notes_upload.rs`,
  `tests/foundation.rs`, `tests/domain_metrics.rs`) drive routers with
  `tower::ServiceExt::oneshot` and need no external services.
- **Route contract.** `tests/route_contract_api_surface.rs` needs no database
  and no network. It reads the repository's Go route files, pins 95 `/api`
  operations and the 5 public routes, and asserts the merged Rust OpenAPI
  surface matches in both directions and protection placement.
- **Database integration.** `tests/*_db.rs`, `tests/*_integration.rs` and
  `tests/calendar_time_reminder_*.rs` connect to the Go suite's isolated test
  databases. They run only when `TEST_POSTGRES_DSN` and `TEST_MONGO_URI` are
  exported; otherwise they skip (CI treats a silent skip as a failure). Start
  the databases with `make db-test-up`:

```bash
TEST_POSTGRES_DSN='postgres://postgres:...@127.0.0.1:5433/life_tracker_test?sslmode=disable' \
TEST_MONGO_URI='mongodb://...@127.0.0.1:27018' \
TEST_MONGO_DATABASE=life_tracker_test \
cargo test --all-targets --locked -- --test-threads=1
```

- **CI.** `.github/workflows/backend-rust-ci.yml` runs fmt, clippy, the
  hermetic suite, a release binary build, a Docker image build from the
  repository root, and a serial DB integration job. It is optional and not a
  required check.

### Benchmark

The comparison harness runs the same k6 workloads against a Go baseline and the
Rust candidate, sequentially, on fresh isolated databases:

```bash
make stop
scripts/compare-backend-performance.sh \
  --baseline ../main \
  --candidate . \
  --out /tmp/lifetracker-compare
```

It writes `compare.json` / `compare.md`; see
[`performance-rust.md`](../docs/performance-rust.md) for fairness rules,
report interpretation and the completed three-run results (run IDs
`20261129T012159Z`, `20261129T013304Z`, `20261129T015402Z`). Aggregate several
runs with `loadtest/compare/summarize.py` (refuses incomplete or failed inputs).

---

## Known differences and limitations

These are intentional, tooling-forced, or unexercised areas. The public API
contract is preserved for existing clients, but this is not a claim of
byte-for-byte identical behavior in every edge case.

1. **Prometheus registry.** Go uses the process-global registry and therefore
   also exposes `go_*`/`process_*` collectors. Rust uses one explicit registry
   per `AppMetrics`; HTTP and domain metric names/types/help/labels/values/
   buckets are identical, but Go runtime metrics are absent. Go's time-record
   and DB-query collectors are omitted because no Go domain increments them.
2. **JSON log envelope.** `tracing-subscriber` emits
   `timestamp`/`level`/`message` and flattened event fields; Go emits
   `time`/`level`/`msg`. Field names for request data match (`method`, `path`,
   `status`, `duration_ms`, `client_ip`, `user_agent`, `request_id`,
   `user_id`). Log consumers should accept both during the migration.
3. **Request validation and malformed-body text.** Gin's `binding` rules are
   reimplemented by hand; status codes and the normal `{"error": "..."}`
   envelopes match, and most malformed bodies return `Invalid request` in both
   services. The exact validator/malformed-JSON text for untested edge cases is
   not guaranteed to be byte-identical.
4. **Timestamp normalization.** Response instants are normalized to UTC and
   serialized with `Z` (`DateTime<Utc>`), and MongoDB-backed values are stored
   and read at BSON millisecond precision like the Go driver. A Go response
   that preserved a non-UTC offset or sub-millisecond precision on some path
   can therefore differ in text while representing the same instant.
5. **Deterministic ordering.** Where Go relied on unspecified map iteration or
   database default order, the Rust port adds explicit ordering (for example
   `ORDER BY ... id` and a `BTreeMap` tie-break in time stats). This makes
   output stable but can change the incidental order clients may have observed
   from Go.
6. **Request body limit status.** Go's `http.MaxBytesReader` error is surfaced
   by each handler (often 400/413 depending on the binder); the Rust
   `RequestBodyLimitLayer` consistently returns `413 Payload Too Large`.
   CORS runs outside the Rust body-limit layer so that 413 responses still
   carry CORS headers; Go behaves the same observably because its body reader
   does not short-circuit middleware.
7. **Method-not-allowed responses.** Gin answers unregistered methods with its
   default 404; axum normally returns 405, so a method-not-allowed fallback
   restores the 404 body `404 page not found`.
8. **Client IP without a peer address.** In server mode the direct peer is
   trusted only for `127.0.0.1` and `172.16.0.0/12` (Gin's list). Lambda has no
   socket peer, so forwarded headers are used there.
9. **Timezone `Local`.** Go's `time.LoadLocation("Local")` is not supported;
   the accepted name `Local` (like any unknown name) resolves to UTC for date
   calculations, matching the middleware's default.
10. **PostgreSQL DSN.** The Go config assembles a libpq keyword string; sqlx
    requires a URL, so the Rust config percent-encodes the same values into
    `postgres://user:pass@host:port/db?sslmode=...`.
11. **Connection pool idle behavior.** `max_connections`, idle timeout and max
    lifetime match Go; sqlx's `min_connections` is kept at 0 because it eagerly
    opens connections while Go's `MaxIdleConns` only caps retained idle ones.
12. **OpenAPI/Swagger.** New, additive endpoints (`/openapi.json`,
    `/swagger-ui`); the Go service had no spec. They are outside `/api` and
    unauthenticated.
13. **Lambda and real AWS paths are not exercised.** `lambda_http` replaces
    `aws-lambda-go-api-proxy/gin`; `APP_RUNTIME=serverless` keeps the same
    intended behavior (no migrations/indexes/listeners). Real S3 and real
    Secrets Manager code paths are compiled and wired, but the suite covers the
    HTTP server mode and the local emulator lane only. There is no live Lambda
    or live AWS integration test in this repository.
