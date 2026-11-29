//! API entrypoint. Mirrors `backend/cmd/main/main.go`:
//! normal server (`:8080` API + `:9091` metrics with graceful shutdown) or
//! `APP_RUNTIME=serverless` (Lambda adapter, no migrations/index creation).

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tracing::{error, info, warn};

use life_tracker_backend::auth::AuthConfig;
use life_tracker_backend::config::{Config, METRICS_PORT};
use life_tracker_backend::database;
use life_tracker_backend::domains;
use life_tracker_backend::infrastructure::logging;
use life_tracker_backend::infrastructure::metrics::AppMetrics;
use life_tracker_backend::infrastructure::s3::ImageStore;
use life_tracker_backend::infrastructure::secrets;
use life_tracker_backend::server::{self, AppState};

#[tokio::main]
async fn main() -> Result<()> {
    if let Err(err) = run().await {
        error!(error = %err, "fatal error");
        return Err(err);
    }
    Ok(())
}

async fn run() -> Result<()> {
    // Structured JSON logging first so every line (including config) is
    // parseable.
    logging::init();

    let mut cfg = Config::load();

    let secret = secrets::load_jwt_secret(&cfg)
        .await
        .context("failed to load JWT secret")?;
    cfg.jwt_secret = secret;

    cfg.validate().context("configuration validation failed")?;

    let connections = database::initialize(&cfg)
        .await
        .context("failed to connect to databases")?;

    let images = Arc::new(
        ImageStore::new(&cfg)
            .await
            .context("failed to create imagestore client")?,
    );
    info!("connected to ImageStore service");

    if !cfg.aws_endpoint_url.is_empty() {
        let mut last_error = None;
        for attempt in 1..=15 {
            match images.ensure_bucket().await {
                Ok(()) => {
                    last_error = None;
                    break;
                }
                Err(err) => {
                    warn!(attempt, error = %err, "image bucket not ready yet");
                    last_error = Some(err);
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            }
        }
        if let Some(err) = last_error {
            return Err(anyhow::anyhow!("failed to ensure image bucket: {err}"));
        }
    }

    let metrics = AppMetrics::new();
    let auth = AuthConfig::new(cfg.jwt_secret.clone());
    let state = AppState::new(
        cfg.clone(),
        connections,
        Arc::clone(&images),
        Arc::clone(&metrics),
        auth,
    );
    let router = server::build_router(state, domains::all());

    if cfg.is_serverless() {
        info!("starting Lambda handler");
        lambda_http::run(router)
            .await
            .map_err(|err| anyhow::anyhow!("Lambda runtime failed: {err}"))?;
        return Ok(());
    }

    info!(port = %cfg.port, "server starting");
    info!(
        port = METRICS_PORT,
        "metrics listening on separate internal port"
    );
    info!("health check available at /health");

    let api_port: u16 = cfg
        .port
        .parse()
        .with_context(|| format!("invalid PORT value {:?}", cfg.port))?;
    let api_listener = TcpListener::bind(("0.0.0.0", api_port))
        .await
        .with_context(|| format!("failed to bind API port {api_port}"))?;
    let metrics_listener = TcpListener::bind(("0.0.0.0", METRICS_PORT))
        .await
        .with_context(|| format!("failed to bind metrics port {METRICS_PORT}"))?;

    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    let api_shutdown = wait_for_shutdown(shutdown_rx.clone());
    let api = tokio::spawn(async move {
        axum::serve(
            api_listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(api_shutdown)
        .await
    });

    let metrics_shutdown = wait_for_shutdown(shutdown_rx);
    let metrics_router = server::metrics_router(metrics);
    let metrics_server = tokio::spawn(async move {
        axum::serve(metrics_listener, metrics_router)
            .with_graceful_shutdown(metrics_shutdown)
            .await
    });

    let mut api = api;
    let mut metrics_server = metrics_server;
    let mut api_done = false;
    let mut metrics_done = false;

    let outcome: Result<()> = tokio::select! {
        signal = shutdown_signal() => {
            if signal.is_ok() {
                info!("shutdown signal received");
            }
            signal
        }
        result = &mut api => {
            api_done = true;
            flatten_join(result).context("API server failed")
        }
        result = &mut metrics_server => {
            metrics_done = true;
            flatten_join(result).context("metrics server failed")
        }
    };

    let _ = shutdown_tx.send(true);
    // Give both listeners their five-second graceful drain; only await tasks
    // that have not already completed (polling a finished JoinHandle again is
    // not supported).
    if !api_done {
        let _ = api.await;
    }
    if !metrics_done {
        let _ = metrics_server.await;
    }
    images.close();
    outcome
}

fn flatten_join(result: Result<Result<(), std::io::Error>, tokio::task::JoinError>) -> Result<()> {
    result
        .context("server task panicked")?
        .context("server failed")
}

async fn wait_for_shutdown(mut rx: watch::Receiver<bool>) {
    // Initial value is `false`; any send (including `true`) ends the wait.
    let _ = rx.changed().await;
}

async fn shutdown_signal() -> Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};

        let mut terminate =
            signal(SignalKind::terminate()).context("failed to install SIGTERM handler")?;
        tokio::select! {
            result = tokio::signal::ctrl_c() => {
                result.context("failed to listen for SIGINT")?;
            }
            _ = terminate.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        tokio::signal::ctrl_c()
            .await
            .context("failed to listen for Ctrl-C")?;
    }
    Ok(())
}
