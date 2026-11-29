//! Migration CLI (`life-tracker-migrate`).
//!
//! Mirrors `backend/cmd/migrate/main.go` for the SQL side and adds down/force
//! support. Mongo index creation is included in `up` (Go's migrate command
//! creates indexes too); it is harmless to repeat.
//!
//! Usage:
//!   life-tracker-migrate up
//!   life-tracker-migrate down [n|all]    (default: 1)
//!   life-tracker-migrate version
//!   life-tracker-migrate force <version>
//!
//! `MIGRATIONS_DIR` overrides the default shared directory.

use anyhow::{Context, Result, bail};
use life_tracker_backend::config::Config;
use life_tracker_backend::database::{self, migrations};
use life_tracker_backend::infrastructure::logging;

#[tokio::main]
async fn main() -> Result<()> {
    logging::init();

    let mut args = std::env::args().skip(1);
    let command = args.next().unwrap_or_else(|| "help".to_string());

    if matches!(command.as_str(), "help" | "-h" | "--help") {
        print_help();
        return Ok(());
    }

    let cfg = Config::load();
    let dir = migrations::default_migrations_dir();
    let pool = database::postgres::connect_raw(&cfg)
        .await
        .context("failed to connect to PostgreSQL")?;

    match command.as_str() {
        "up" => {
            let applied = migrations::up(&pool, &dir)
                .await
                .context("failed to apply migrations")?;
            if applied.is_empty() {
                println!("no change");
            } else {
                println!("applied versions: {applied:?}");
            }
            let mongo = database::mongo::connect(&cfg)
                .await
                .context("failed to connect to MongoDB")?;
            database::mongo::create_indexes(&mongo)
                .await
                .context("failed to create MongoDB indexes")?;
            println!("MongoDB indexes created");
        }
        "down" => {
            let arg = args.next();
            let steps = match arg.as_deref() {
                None => Some(1usize),
                Some("all") => None,
                Some(value) => Some(
                    value
                        .parse::<usize>()
                        .with_context(|| format!("invalid down step count {value:?}"))?,
                ),
            };
            let reverted = migrations::down(&pool, &dir, steps)
                .await
                .context("failed to revert migrations")?;
            if reverted.is_empty() {
                println!("no change");
            } else {
                println!("reverted versions: {reverted:?}");
            }
        }
        "version" => {
            let (version, dirty) = migrations::version(&pool, &dir)
                .await
                .context("failed to read migration version")?;
            println!("version: {version} dirty: {dirty}");
        }
        "force" => {
            let value = args
                .next()
                .context("force requires a version number (use -1 for nil)")?;
            let version = value
                .parse::<i64>()
                .with_context(|| format!("invalid version {value:?}"))?;
            migrations::force(&pool, &dir, version)
                .await
                .context("failed to force migration version")?;
            println!("forced version: {version} (dirty: false)");
        }
        other => bail!("unknown command {other:?}; run with --help"),
    }

    Ok(())
}

fn print_help() {
    println!(
        "Life Tracker migration runner\n\n\
         Usage:\n  \
         life-tracker-migrate up\n  \
         life-tracker-migrate down [n|all]\n  \
         life-tracker-migrate version\n  \
         life-tracker-migrate force <version>\n\n\
         Environment:\n  \
         MIGRATIONS_DIR  override the shared Go migrations directory\n  \
         DB_*            PostgreSQL connection (same names as the Go backend)"
    );
}
