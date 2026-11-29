# syntax=docker/dockerfile:1

# Build from the repository root so the Rust crate can consume the shared
# golang-migrate SQL files under backend/internal/database/migrations:
#
#   docker build -f backend-rust/Dockerfile -t life-tracker-backend-rust .

# ---------------------------------------------------------------------------
# Build stage: stable Rust with the native toolchain aws-lc-sys needs.
# The crate and its locked dependencies (sqlx 0.9) require Rust 1.94.
# ---------------------------------------------------------------------------
FROM rust:1.94.0-bookworm AS builder

# Debian package versions move; pinning them would make the image brittle.
# hadolint ignore=DL3008
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        build-essential \
        ca-certificates \
        clang \
        cmake \
        libclang-dev \
        perl \
        pkg-config \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /build/backend-rust

# Dependency layer: compile the real manifest/lockfile against a stub crate so
# third-party crates are cached independently of the application source.
COPY backend-rust/Cargo.toml backend-rust/Cargo.lock ./
RUN mkdir -p src/bin \
    && printf 'fn main() {}\n' > src/main.rs \
    && printf 'fn main() {}\n' > src/bin/migrate.rs \
    && : > src/lib.rs \
    && cargo build --release --locked --bins \
    && cargo clean -p life-tracker-backend

# Application layer: changes here rebuild only this crate and link the cached
# dependencies above. Docker preserves host file mtimes, so touch the copied
# sources: otherwise Cargo can consider the stub artifacts fresh and ship the
# placeholder binaries.
COPY backend-rust/src ./src
RUN find src -type f -exec touch {} + \
    && rm -rf target/release/.fingerprint/life-tracker-backend-* \
    && cargo build --release --locked --bins \
    && install -D -m 0755 target/release/life-tracker-api /out/life-tracker-api \
    && install -D -m 0755 target/release/life-tracker-migrate /out/life-tracker-migrate

# ---------------------------------------------------------------------------
# Runtime stage: minimal Debian with CA certs and a health-probe client.
# ---------------------------------------------------------------------------
FROM debian:bookworm-slim AS runtime

# Debian package versions move; pinning them would make the image brittle.
# hadolint ignore=DL3008
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        ca-certificates \
        tzdata \
        wget \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid 1001 appgroup \
    && useradd --uid 1001 --gid appgroup --no-create-home \
        --shell /usr/sbin/nologin appuser \
    && mkdir -p /app/migrations \
    && chown -R appuser:appgroup /app

WORKDIR /app

COPY --from=builder --chown=appuser:appgroup /out/life-tracker-api ./life-tracker-api
COPY --from=builder --chown=appuser:appgroup /out/life-tracker-migrate ./life-tracker-migrate
COPY --chown=appuser:appgroup backend/internal/database/migrations/ ./migrations/

# Normal (non-serverless) runtime: the process runs the shared SQL migrations
# and creates the MongoDB indexes during startup. Ports match main.rs.
ENV APP_RUNTIME=server \
    PORT=8080 \
    MIGRATIONS_DIR=/app/migrations \
    LOG_LEVEL=info

USER 1001:1001

EXPOSE 8080 9091

HEALTHCHECK --interval=30s --timeout=3s --start-period=60s --retries=5 \
    CMD ["wget", "--no-verbose", "--tries=1", "--spider", "http://127.0.0.1:8080/health"]

ENTRYPOINT ["./life-tracker-api"]
