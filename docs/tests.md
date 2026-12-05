# Tests

What each suite in the repo covers, and the one command that runs it. The
root Makefile is the single entry point for all of them:

- `make test` — every unit/component suite in one go (shared · web · mobile ·
  backend). No E2E inside it.
- `make tests` — prints every test command with a one-liner each.
- E2E and performance are separate targets (`make test-web-e2e`,
  `make e2e-mobile`, `make loadtest`): they need extra
  infrastructure (the full-stack container lane, a local
  AVD, the k6 stack) and run slower — opt in deliberately.

Details and conventions: see the per-project sections below (this file is
the source of truth; `docs/index.html` is generated from it by `make docs`).

## Test kinds per project

| Project | Unit | Component | Integration | E2E | Performance |
|---|---|---|---|---|---|
| backend | unit tests in `src/` (service logic, DTOs, config, timezone) | HTTP suites drive the real router with `tower::ServiceExt::oneshot` | `tests/*_db.rs` / `*_integration.rs` against the real compose test DBs — one suite with no tag split | — (no separate E2E suite) | k6: full suite nightly |
| web (`frontend/`) | pure logic: calendar libs, palette parity | components/contexts with RTL + jsdom; `@shared` services mocked | — | Playwright (chromium) on the full-stack container lane | — |
| shared (`packages/shared/`) | pure TS logic: theme tokens, i18n en/es parity, auth service — protects both consumers at once | — | — | — | — |
| mobile (`apps/mobile/`) | JUnit4 logic tests: calendar-week port, notes autosave + markdown styler, i18n en/es parity, theme-token contrast | — | MockWebServer repository tests (auth wire flow, activities, finance, profile, data backup, reminders, routines, time; notes multipart upload; revert-last format) | Maestro on-device: `make e2e-mobile` — 7 flows, local pre-push gate (no CI emulator) | — |

## Backend tests

`make test-backend` — the Rust suite in `backend/`
(`cargo test --all-targets --locked`), unit and database integration as one
suite. Unit tests inside `src/` cover domain logic, DTO validation, timezone
helpers, pagination, config, migrations and metrics. HTTP-level suites
(`tests/auth_user_http.rs`, `tests/notes_upload.rs`, `tests/foundation.rs`,
`tests/domain_metrics.rs`) drive the real router with
`tower::ServiceExt::oneshot` and need no external services.

| Command | What it does |
|---|---|
| `make test-backend` | Starts test DBs (`docker-compose.yml` with `backend/.env.test`), runs `cargo test --all-targets --locked`, stops DBs |
| `make test-backend-only` | Runs the suite against already-running test DBs |
| `make code-check` | Format + lint (`cargo fmt --check` + `cargo clippy --all-targets --locked -- -D warnings`) |
| `make db-test-up` / `make db-test-down` / `make db-test-remove` | Manage the test databases manually (up / stop / remove + volumes) |

There is no separate Go-style E2E suite: HTTP-level tests build and drive the
production router in-process, and the database-backed suite covers the
repositories and services end to end against isolated Docker test databases.

Database-backed integration tests (`tests/*_db.rs`, `tests/*_integration.rs`,
`tests/calendar_time_reminder_*.rs`) use the isolated test databases. Start
them with `make db-test-up`, then either run `make test-backend-only` (it
sources `backend/.env.test`) or export the explicit variables in the test
process — the test helper itself deliberately does not read `.env.test`:

```bash
cd backend
TEST_POSTGRES_DSN='postgres://postgres:<password>@127.0.0.1:5433/life_tracker_test?sslmode=disable' \
TEST_MONGO_URI='mongodb://admin:<password>@127.0.0.1:27018' \
TEST_MONGO_DATABASE=life_tracker_test \
  cargo test --all-targets --locked -- --test-threads=1
```

`src/testing.rs` connects to both databases, runs the SQL migrations from
`backend/migrations/`, and creates the Mongo indexes before the test
assertions. CI ([`backend-ci.yml`](../.github/workflows/backend-ci.yml)) uses
service containers with non-secret credentials and runs the integration test
serially (`--test-threads=1`); a silent skip is treated as a failure.


## Shared package tests (Vitest)

`make test-shared` — pure-TS unit tests in a node environment (no DOM).
`packages/shared` is consumed from source by web and mobile, so this suite
protects both clients at once.

| Command | What it does |
|---|---|
| `make test-shared` | `npm test -w @life-tracker/shared` (`vitest run`) |
| `npm test:watch -w @life-tracker/shared` | watch mode |

- Config: `packages/shared/vitest.config.ts`; tests live next to the source (`src/**/*.test.ts`).
- Current coverage: theme token contract (`theme-colors`), i18n en/es key parity, `auth-service` (login/register error mapping, token refresh, authenticated-request retry + logout on refresh failure), and — since Nov 2026 — every service (activity, time, calendar, note, note-group, sticky-note, finance, routine, reminder, social, user, data), the enum translators, the format/datetime helpers, reminder status helpers, and the template catalogs.
- Conventions: mock `fetch` with `vi.stubGlobal`; install a storage adapter with `setStorageAdapter` before importing the singleton services (they hydrate at import time); services tests authenticate via a mocked login in `beforeEach` because `makeAuthenticatedRequest` throws when no session exists; reset service state via `authService.logout()` in `afterEach`.
- Coverage is a **hard gate** (`npm test -w @life-tracker/shared -- --coverage`): per-glob floors in `vitest.config.ts`, ratcheted upward each phase. After the Phase 1 service-test push (Nov 2026) the suite sits at ~**90.8% statements / 90.4% branches** (floors: 90/90 global; per-dir floors for `lib`, `services`, `types`, `utils`). Same ratchet policy: floors only move up. Remaining gap: `src/lib/**` branch coverage (46.7%).

## Web tests (Vitest + Testing Library)

`make test-web` — component tests under jsdom: `frontend/` has its own npm
install (outside the workspaces) with Vitest + `@testing-library/react`.
Tests run against components, never the network: `@shared` services are
replaced with `vi.mock`. What they cover: rendering, interaction
(localStorage persistence, redirects, toggles) and cross-framework contracts
(palette parity) — the pieces you can verify cheaply, in milliseconds.

| Command | What it does |
|---|---|
| `make test-web` | `npm test` in `frontend/` (`vitest run`) |
| `npm run test:watch` | watch mode |

- Config: `frontend/vitest.config.ts` (jsdom, `globals: true`, `@shared` → `../packages/shared/src` alias mirroring tsconfig); setup file `frontend/test/setup.ts` (jest-dom).
- Current coverage: every feature area under `app/` — activities (page, reminder section, all modals), time (views, hooks, components, modals, calendar), finance (tabbed page, dashboard, movements, bills, modals), notes (editor, sidebar, sticky notes, views), social, public profiles, profile (email/password modals, export/restore), onboarding wizard, register/login, the app shell (`navigation`, `AuthGuard`), `lib/` (toast, utils, version), `hooks/`, and both theme/language contexts — plus calendar component/lib logic and the palette-parity contract.
- Conventions: mock `@shared/services/*` with `vi.mock('<module>', factory)` — never import the real service into a component test; mock `next/navigation`'s `useRouter` (the Next 16 `AppRouterInstance` needs `bfcacheId` in the mock); RTL cleans up automatically (`globals: true`). `@shared` React components can't be rendered directly (the workspace hoists a second React copy) — mock `@shared/contexts/language-context` instead of rendering it.

Coverage is a **hard gate**: `npm run test:coverage` counts untested files as
0% (`coverage.include` — the vitest 4+ replacement for the removed `all`) with
per-glob floors defined in `vitest.config.ts`. After the Phase 2 feature-test
push (Nov 2026) the suite sits at **~85.8% statements / 76.1% branches** across
68 files / 558 tests (floors: 85/76 global; per-glob floors for `app`,
`components`, `contexts`, `hooks`, `lib`). The ratchet policy applies: floors
only move up. Vendored shadcn/ui primitives in `components/ui/` are excluded
from the denominator (same policy as `demo/`/`e2e/`); the in-repo custom
components (entity cards, delete modal, filter modal, countdown, streak badge,
…) stay covered. Known remaining weak spots: `app/time/views` dnd reschedule
branch, `components/notes/notes-sidebar` drop-to-ungroup. CI prints the totals
line to the job summary and uploads the html report as an artifact.

### Web E2E (Playwright, essential suite)

`make test-web-e2e` — the critical user paths driven through a **real
browser** against the **full-stack container lane** (static export served by
nginx with the `/api` proxy — the deploy lane, not a dev server), with real
API, real DBs and real auth: exactly what the component tests deliberately
mock out. Specs: auth-guard redirect + authenticated shell, real UI login,
notes CRUD through the UI, deploy-lane canary (`/env-config.js` + app title).

| Command | What it does |
|---|---|
| `make test-web-e2e` | Playwright, headless (chromium), against the container lane — fails fast if `make dev-container` isn't up |
| `make test-web-e2e-ui` | headed, prompts for lane (containers/dev), local-dev only; `E2E_SLOWMO_MS=<ms>` to make the flow watchable |
| `make dev-container` | Bring up the lane the specs target (postgres + mongodb + api + nginx static export; run `make stop` first if a different mode is up) |

- Config: `frontend/playwright.config.ts` — chromium only (opt into firefox/webkit with `E2E_ALL_BROWSERS=1`), `workers: 1` (specs share backend state), `retries: 2` in CI, trace `retain-on-failure`. `npx playwright test` in `frontend/` also works directly.
- Auth seeding: `e2e/helpers.ts` registers a fresh user through the API (unique username per run) and seeds the exact localStorage keys the shared auth-service hydrates (`accessToken`, `refreshToken`, `currentUser`) via `page.addInitScript` — survives reloads.
- CI: `frontend-ci.yml` `e2e` job brings up the lane (`make dev-container`), waits for API/frontend health, runs the suite headless, uploads the HTML report on failure.

## Mobile tests (Kotlin)

`make test-mobile` — Gradle unit tests across all mobile modules (JUnit4,
MockWebServer, kotlinx-coroutines-test `runTest`): auth wire flow (login /
session persistence, refresh-token swap, error envelope, logout incl.
unreachable backend), notes repository (blank-title omission, multipart
image upload), revert-last request format, calendar-week port, notes
autosave + markdown styler, i18n en/es key parity, theme-token WCAG
contrast. There are no instrumentation (`androidTest`) suites — the
MockWebServer repository tests are the closest thing to integration tests.

| Module | What it covers |
|---|---|
| `:domain` | Every repository against MockWebServer (auth, activities, calendar, finance, notes, profile, data backup, reminders, routines, follows, subscriptions, time) — request target/method/body/query assertions — plus the logic layer: datetime/format helpers, `SessionAuthenticator` (single-flight refresh, retry-once, force-logout), input validators, `ActiveTimeSession`, filters, and the activity-template catalog |
| `:core:i18n` | en/es message-asset key-set parity + anchor strings |

On-device E2E is **Maestro**: `make e2e-mobile` boots the
AVD, builds + installs a debug APK baked to the local API (`10.0.2.2:8080`),
seeds a social target user, and runs the 7 flows in `apps/mobile/e2e/flows/`
(auth, activities, time, notes, finance, social, profile) — the local
pre-push gate. CI (`mobile-ci.yml`) runs build + unit tests only.

The full mobile test breakdown — per-flow scope, setup, and the
**happy-path coverage matrix mapping every app action to its e2e flow** —
lives in [`mobile.md`](./mobile.md).

| Command | What it does |
|---|---|
| `make test-mobile` | `cd apps/mobile && ./gradlew test` (all modules) |
| `make e2e-mobile` | Maestro suite on the local AVD (needs Android SDK + Maestro in `~/.maestro/bin`) |
| `./gradlew :app:assembleDebug` | compile gate for the whole app |
| `./gradlew jacocoTestReport` | aggregate Jacoco XML/HTML report (runs the unit tests first) |

Conventions: JUnit4, MockWebServer3 for transport-level tests, kotlinx-coroutines-test
`runTest` for suspend flows. The AuthRepository refresh path mirrors the OkHttp
`SessionAuthenticator` (single-flight refresh, retry-once, force-logout events).
Context-bound classes (EncryptedSharedPreferences/DataStore) are untested —
Robolectric is deliberately not used.

Coverage is a **hard gate** on the **logic layer** (`:domain` + `:core:network`,
Jacoco LINE counters parsed from the aggregate XML): CI fails below **50.0%**
(set just under the Nov 2026 baseline of 52.05%; `:domain` alone sits at
~74.6%). Compose UI (`feature/*`, `:app`, designsystem) is deliberately outside
the floor — it is disproportionately expensive to test; wiring test
dependencies for the feature ViewModels is the next ratchet step. Same policy
as everywhere else: floors only move up.

Compose UI instrumentation tests stay out of scope; behavior parity on device
is covered by the Maestro flows above.

## CI

PR CI is dependency-aware: each workflow's `paths:` filter triggers only the suites that could be affected.

- `frontend-ci.yml` → prettier, `npm test` (vitest), **coverage hard gate** (`test:coverage` with per-glob thresholds, pipefail-preserved exit code; artifact + job summary), `tsc --noEmit`, a **`shared-tests` job** (shared suite with its own coverage gate — previously the shared package was never tested in CI), and the **`e2e` job** (Playwright essential suite on the full-stack container lane). Triggers on `frontend/**` + `packages/shared/**`.
- `mobile-ci.yml` → Kotlin `assembleDebug` + unit tests across all mobile Gradle modules, then the **logic-layer coverage floor gate** (aggregate Jacoco XML, `:domain` + `:core:network` LINE counters vs 50.0%). Triggers on `apps/mobile/**` only (the mobile app does not consume `packages/shared`).
- `backend-ci.yml` → Rust `fmt` · `clippy` · hermetic `cargo test` · release build, a serial **DB integration job** (real Postgres + Mongo service containers; a silent skip fails the job) and a Docker image build from `./backend`. Triggers on `backend/**`, `packages/shared/**`, `loadtest/**`, the compose file and `Makefile`.
- `nightly-loadtest.yml` → full k6 suite on a daily cron (`0 3 * * *`) + manual dispatch (`REMOTE_WRITE=0`, reports artifact). Heavy lanes are nightly-only; PRs get the smoke lane only.
- `release.yml` / `pr-title.yml` unchanged (release-please + Conventional Commits enforcement).

## Load testing (k6)

Stress tests live in [`loadtest/`](../loadtest/) — k6 scenarios that fire hundreds of requests per second across hundreds of users at different rhythms, with **live metrics in Grafana while a test runs**. k6 runs in Docker, so no local install is needed.

**Test lanes** — the same scripts target any lane via `BASE_URL`:

| Lane | Target | Default URL |
|---|---|---|
| Backend direct | compose `api` container | `http://localhost:8080` |
| Full stack | nginx frontend proxy (`make loadtest-fe-up`) | `http://localhost:3000` |
| Static assets | nginx static export (frontend serving) | `http://localhost:3000` |

**One command — the full suite**:

```bash
make loadtest                  # stack up -> provision users -> smoke -> read/write/auth/mixed
                               # -> features (full API coverage) -> cleanup.
                               # Watch Grafana (:3001) while it runs.
```

Overrides propagate to every step: `make loadtest USERS=500 RATE=600 DURATION=2m` (full list in [`loadtest.md`](./loadtest.md)). Skip the final user cleanup with `CLEANUP=0`.

**Advanced runs** (fine-tuning / specialized):

```bash
make loadtest-breakpoint       # ramp VUs until the app collapses
make loadtest-soak SOAK_RATE=200 SOAK_DURATION=30m
make loadtest-static           # frontend serving lane (needs fe-up)
make loadtest-tap              # live API responses in the terminal
make loadtest-provision USERS=500   # just create users
make loadtest-cleanup          # just delete test users
```

Every scenario streams its metrics live to Prometheus and stops on error-rate/p95 thresholds. Key overrides: `USERS`, `PREFIX`, `RATE`, `DURATION`, `BASE_URL`, `MAX_VUS`, `SOAK_*`, `LOGIN_RATE` (full table in [`loadtest.md`](./loadtest.md)).

**Live monitoring** — k6 pushes metrics to the compose Prometheus every 1s (remote write), so Grafana (`http://localhost:3001`, default `admin/admin`) shows the load side and the app side while a test runs:

- **Load Test** dashboard — merged view: VUs, req/s, error rate, p50/p95/p99, checks, plus app latency/errors by endpoint, DB connections, host CPU/mem.
- **k6 Prometheus (Native Histograms)** — official Grafana k6 dashboard.
- Existing per-domain dashboards (Activities, Finance, Notes, Time, Users & Auth, Nginx).

```bash
make loadtest-stack-up                 # Prometheus + Grafana included
make loadtest-read-heavy RATE=600 DURATION=2m   # watch it live on :3001
make loadtest-tap                      # raw API responses in the terminal
make loadtest-tap TAP_PATH=/api/notes TAP_INTERVAL=2   # time | status | latency | body
```

Notes: disable live streaming with `REMOTE_WRITE=0`. The load-test stack is self-contained (the `loadtest` profile services in `docker-compose.yml` — pinned credentials, their own volumes), so it works regardless of `.env` and never touches dev DB data. Prometheus runs with remote-write receiver + native histograms enabled (`docker-compose.yml`), and app metrics are scraped every 5s (`docker/monitoring/prometheus.yml`). Dashboards are provisioned automatically from `docker/monitoring/grafana/provisioning/dashboards/`.

**In CI**: the full k6 suite runs nightly via `nightly-loadtest.yml` (cron `0 3 * * *`, also manual via workflow_dispatch; results artifact in `loadtest/reports/`). Heavy lanes are deliberately kept out of PRs.
