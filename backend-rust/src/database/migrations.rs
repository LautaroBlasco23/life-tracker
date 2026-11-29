//! golang-migrate-compatible migration runner.
//!
//! The SQL files stay in their single source of truth,
//! `backend/internal/database/migrations/` (they are not copied). The runner:
//!
//! * reads `*.up.sql` / `*.down.sql` pairs and sorts them by numeric version;
//! * maintains the same `schema_migrations (version bigint primary key,
//!   dirty boolean)` table as golang-migrate;
//! * uses the same PostgreSQL advisory-lock key derivation, so a Rust
//!   migration and a concurrent Go migration cannot run at the same time;
//! * records `dirty = true` *before* executing a migration and clears it after,
//!   leaving the database dirty on failure exactly like golang-migrate;
//! * treats a version with only one direction present as an empty migration
//!   and still advances the version (this is why `000002_seed_categories`
//!   needs no up file);
//! * never runs in serverless mode (the caller decides, see
//!   [`crate::database::initialize`]).

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use futures::future::BoxFuture;
use sqlx::{Connection, PgConnection, PgPool};
use tracing::info;

/// golang-migrate's advisory lock salt (`database.GenerateAdvisoryLockId`).
const ADVISORY_LOCK_SALT: u32 = 1_486_364_155;
const MIGRATIONS_TABLE: &str = "schema_migrations";

/// One version and its available direction files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationSet {
    pub version: i64,
    pub name: String,
    pub up: Option<PathBuf>,
    pub down: Option<PathBuf>,
}

/// Migration failures.
#[derive(Debug, thiserror::Error)]
pub enum MigrationError {
    #[error("migrations directory {0} does not exist")]
    DirectoryNotFound(PathBuf),
    #[error("failed to read migrations directory {path}: {source}")]
    ReadDir {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("failed to read migration file {path}: {source}")]
    ReadFile {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("invalid migration filename: {0}")]
    InvalidFilename(String),
    #[error("duplicate migration version {0}")]
    DuplicateVersion(i64),
    #[error(
        "database is dirty at version {0}; fix it and force the version before migrating again"
    )]
    Dirty(i64),
    #[error("current migration version {0} is not present in the migrations directory")]
    UnknownVersion(i64),
    #[error("invalid migration version {0}")]
    InvalidVersion(i64),
    #[error("no PostgreSQL schema is available (current_schema() is null)")]
    NoSchema,
    #[error("database error: {0}")]
    Database(#[from] sqlx::Error),
}

/// Default migration directory: the Go backend's files, resolved at compile
/// time relative to this crate. `MIGRATIONS_DIR` overrides it at runtime.
pub fn default_migrations_dir() -> PathBuf {
    if let Some(dir) = std::env::var("MIGRATIONS_DIR")
        .ok()
        .filter(|v| !v.is_empty())
    {
        return PathBuf::from(dir);
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../backend/internal/database/migrations")
        .to_path_buf()
}

/// Parse `<version>_<name>.up.sql` / `<version>_<name>.down.sql`.
fn parse_filename(filename: &str) -> Option<(i64, String, bool)> {
    let (stem, is_up) = if let Some(stem) = filename.strip_suffix(".up.sql") {
        (stem, true)
    } else {
        (filename.strip_suffix(".down.sql")?, false)
    };
    let (version, name) = stem.split_once('_')?;
    if version.is_empty() || name.is_empty() {
        return None;
    }
    let version = version.parse::<i64>().ok()?;
    Some((version, name.to_string(), is_up))
}

/// Discover and validate migration files, sorted by version ascending.
pub fn discover(dir: impl AsRef<Path>) -> Result<Vec<MigrationSet>, MigrationError> {
    let dir = dir.as_ref();
    if !dir.is_dir() {
        return Err(MigrationError::DirectoryNotFound(dir.to_path_buf()));
    }

    let entries = std::fs::read_dir(dir).map_err(|source| MigrationError::ReadDir {
        path: dir.to_path_buf(),
        source,
    })?;

    let mut sets: BTreeMap<i64, MigrationSet> = BTreeMap::new();
    for entry in entries {
        let entry = entry.map_err(|source| MigrationError::ReadDir {
            path: dir.to_path_buf(),
            source,
        })?;
        let filename = entry.file_name().to_string_lossy().to_string();
        let Some((version, name, is_up)) = parse_filename(&filename) else {
            continue;
        };
        if version < 0 {
            return Err(MigrationError::InvalidFilename(filename));
        }

        let set = sets.entry(version).or_insert_with(|| MigrationSet {
            version,
            name: name.clone(),
            up: None,
            down: None,
        });
        if set.name != name {
            // golang-migrate's iofs source also keys by version; mismatched
            // names are a broken migration pair.
            return Err(MigrationError::DuplicateVersion(version));
        }
        let slot = if is_up { &mut set.up } else { &mut set.down };
        if slot.is_some() {
            return Err(MigrationError::DuplicateVersion(version));
        }
        *slot = Some(entry.path());
    }

    Ok(sets.into_values().collect())
}

fn ensure_current_exists(sets: &[MigrationSet], current: i64) -> Result<(), MigrationError> {
    if current < 0 {
        return Ok(());
    }
    if sets.iter().any(|set| set.version == current) {
        Ok(())
    } else {
        Err(MigrationError::UnknownVersion(current))
    }
}

/// Versions that [`up`] would apply, in order.
pub fn up_plan(sets: &[MigrationSet], current: i64) -> Result<Vec<i64>, MigrationError> {
    ensure_current_exists(sets, current)?;
    Ok(sets
        .iter()
        .filter(|set| set.version > current)
        .map(|set| set.version)
        .collect())
}

/// `(from_version, target_version)` pairs that [`down`] would apply, in order.
/// `steps == None` means all the way to the nil version.
pub fn down_plan(
    sets: &[MigrationSet],
    current: i64,
    steps: Option<usize>,
) -> Result<Vec<(i64, i64)>, MigrationError> {
    ensure_current_exists(sets, current)?;
    if current < 0 || steps == Some(0) {
        return Ok(Vec::new());
    }

    let mut plan = Vec::new();
    let mut from = current;
    while from >= 0 {
        if let Some(limit) = steps
            && plan.len() >= limit
        {
            break;
        }
        let target = sets
            .iter()
            .filter(|set| set.version < from)
            .map(|set| set.version)
            .max()
            .unwrap_or(-1);
        plan.push((from, target));
        from = target;
    }
    Ok(plan)
}

/// Acquire the same advisory lock key golang-migrate uses for this database,
/// schema and migration table.
async fn advisory_lock_key(conn: &mut PgConnection) -> Result<i64, MigrationError> {
    let database: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&mut *conn)
        .await?;
    let schema: Option<String> = sqlx::query_scalar("SELECT current_schema()")
        .fetch_one(&mut *conn)
        .await?;
    let schema = schema.ok_or(MigrationError::NoSchema)?;
    Ok(advisory_lock_key_for(&schema, MIGRATIONS_TABLE, &database))
}

/// Pure lock-key derivation, tested against a value computed by Go's
/// `database.GenerateAdvisoryLockId`.
fn advisory_lock_key_for(schema: &str, table: &str, database: &str) -> i64 {
    // Go: strings.Join(append(additionalNames, databaseName), "\x00")
    // with additionalNames = [schema, migrationsTable].
    let joined = format!("{schema}\x00{table}\x00{database}");
    crc32_ieee(joined.as_bytes()).wrapping_mul(ADVISORY_LOCK_SALT) as i64
}

/// CRC-32/IEEE, matching Go's `crc32.ChecksumIEEE`.
fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

async fn ensure_version_table(conn: &mut PgConnection) -> Result<(), MigrationError> {
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "CREATE TABLE IF NOT EXISTS {MIGRATIONS_TABLE} (version bigint not null primary key, dirty boolean not null)"
    )))
    .execute(&mut *conn)
    .await?;
    Ok(())
}

async fn get_version(conn: &mut PgConnection) -> Result<(i64, bool), MigrationError> {
    let row: Option<(i64, bool)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT version, dirty FROM {MIGRATIONS_TABLE} LIMIT 1"
    )))
    .fetch_optional(&mut *conn)
    .await?;
    Ok(row.unwrap_or((-1, false)))
}

/// Exactly `golang-migrate`'s SetVersion: truncate then insert the new row.
/// A nil version (`-1`) with `dirty = true` still inserts the row (Go issue
/// #330 behavior); a clean nil version leaves the table empty.
async fn set_version(
    conn: &mut PgConnection,
    version: i64,
    dirty: bool,
) -> Result<(), MigrationError> {
    let mut tx = conn.begin().await?;
    sqlx::query(sqlx::AssertSqlSafe(format!("TRUNCATE {MIGRATIONS_TABLE}")))
        .execute(&mut *tx)
        .await?;
    if version >= 0 || dirty {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO {MIGRATIONS_TABLE} (version, dirty) VALUES ($1, $2)"
        )))
        .bind(version)
        .bind(dirty)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

async fn execute_file(conn: &mut PgConnection, path: &Path) -> Result<(), MigrationError> {
    let sql = tokio::fs::read_to_string(path)
        .await
        .map_err(|source| MigrationError::ReadFile {
            path: path.to_path_buf(),
            source,
        })?;
    // raw_sql uses the simple-query protocol and therefore supports the
    // multi-statement migration files without prepared-statement limits.
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
        .execute(&mut *conn)
        .await?;
    Ok(())
}

async fn lock(conn: &mut PgConnection, key: i64) -> Result<(), MigrationError> {
    sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(key)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

async fn unlock(conn: &mut PgConnection, key: i64) -> Result<(), MigrationError> {
    sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(key)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

async fn with_lock<T, F>(pool: &PgPool, f: F) -> Result<T, MigrationError>
where
    F: for<'c> FnOnce(&'c mut PgConnection) -> BoxFuture<'c, Result<T, MigrationError>>,
{
    let mut conn = pool.acquire().await?;
    let key = advisory_lock_key(&mut conn).await?;
    lock(&mut conn, key).await?;

    let result = f(&mut conn).await;
    let unlock_result = unlock(&mut conn, key).await;

    match (result, unlock_result) {
        (Ok(value), Ok(())) => Ok(value),
        (Err(err), _) => Err(err),
        (Ok(_), Err(err)) => Err(err),
    }
}

async fn up_locked(
    conn: &mut PgConnection,
    sets: &[MigrationSet],
) -> Result<Vec<i64>, MigrationError> {
    ensure_version_table(conn).await?;
    let (current, dirty) = get_version(conn).await?;
    if dirty {
        return Err(MigrationError::Dirty(current));
    }

    let plan = up_plan(sets, current)?;
    let mut applied = Vec::with_capacity(plan.len());
    for version in plan {
        let set = sets
            .iter()
            .find(|set| set.version == version)
            .expect("planned version exists");
        set_version(conn, version, true).await?;
        if let Some(up) = &set.up {
            info!(version, name = %set.name, "applying migration");
            execute_file(conn, up).await?;
        } else {
            info!(version, name = %set.name, "migration has no up file; advancing version");
        }
        set_version(conn, version, false).await?;
        applied.push(version);
    }
    Ok(applied)
}

async fn down_locked(
    conn: &mut PgConnection,
    sets: &[MigrationSet],
    steps: Option<usize>,
) -> Result<Vec<i64>, MigrationError> {
    ensure_version_table(conn).await?;
    let (current, dirty) = get_version(conn).await?;
    if dirty {
        return Err(MigrationError::Dirty(current));
    }

    let plan = down_plan(sets, current, steps)?;
    let mut applied = Vec::with_capacity(plan.len());
    for (from, target) in plan {
        let set = sets
            .iter()
            .find(|set| set.version == from)
            .expect("planned version exists");
        // golang-migrate records the *target* version as dirty while the down
        // migration for `from` runs.
        set_version(conn, target, true).await?;
        if let Some(down) = &set.down {
            info!(version = from, name = %set.name, "reverting migration");
            execute_file(conn, down).await?;
        } else {
            info!(version = from, name = %set.name, "migration has no down file; stepping back");
        }
        set_version(conn, target, false).await?;
        applied.push(from);
    }
    Ok(applied)
}

/// Apply all pending up migrations.
pub async fn up(pool: &PgPool, dir: impl AsRef<Path>) -> Result<Vec<i64>, MigrationError> {
    let sets = discover(dir)?;
    with_lock(pool, move |conn| {
        Box::pin(async move { up_locked(conn, &sets).await })
    })
    .await
}

/// Revert `steps` migrations (`None` = all the way to the nil version).
pub async fn down(
    pool: &PgPool,
    dir: impl AsRef<Path>,
    steps: Option<usize>,
) -> Result<Vec<i64>, MigrationError> {
    let sets = discover(dir)?;
    with_lock(pool, move |conn| {
        Box::pin(async move { down_locked(conn, &sets, steps).await })
    })
    .await
}

/// Read the current `(version, dirty)` state.
pub async fn version(pool: &PgPool, dir: impl AsRef<Path>) -> Result<(i64, bool), MigrationError> {
    // Validate the directory too so a typo fails loudly.
    let _ = discover(dir)?;
    with_lock(pool, |conn| {
        Box::pin(async move {
            ensure_version_table(conn).await?;
            get_version(conn).await
        })
    })
    .await
}

/// Force the recorded version (and clear dirty), like `migrate force`.
pub async fn force(
    pool: &PgPool,
    dir: impl AsRef<Path>,
    target: i64,
) -> Result<(), MigrationError> {
    if target < -1 {
        return Err(MigrationError::InvalidVersion(target));
    }
    let _ = discover(dir)?;
    with_lock(pool, move |conn| {
        Box::pin(async move {
            ensure_version_table(conn).await?;
            set_version(conn, target, false).await?;
            Ok(())
        })
    })
    .await
}

/// Convenience wrapper used by the server bootstrap: discover and apply all
/// pending migrations from the default directory.
pub async fn run(pool: &PgPool) -> Result<Vec<i64>, MigrationError> {
    up(pool, default_migrations_dir()).await
}

/// Validate that all discovered versions are unique and at least one exists.
pub fn validate_sets(sets: &[MigrationSet]) -> Result<(), MigrationError> {
    let mut seen = HashSet::new();
    for set in sets {
        if !seen.insert(set.version) {
            return Err(MigrationError::DuplicateVersion(set.version));
        }
        if set.up.is_none() && set.down.is_none() {
            return Err(MigrationError::InvalidVersion(set.version));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn write(dir: &Path, name: &str) {
        fs::write(dir.join(name), "-- test\n").unwrap();
    }

    fn fixture() -> (TempDir, Vec<MigrationSet>) {
        let tmp = TempDir::new().unwrap();
        write(tmp.path(), "000001_init_schema.up.sql");
        write(tmp.path(), "000001_init_schema.down.sql");
        // Mirrors the real repo: version 2 has only a down file.
        write(tmp.path(), "000002_seed_categories.down.sql");
        write(tmp.path(), "000003_drop_categories.up.sql");
        write(tmp.path(), "000003_drop_categories.down.sql");
        write(tmp.path(), "not_a_migration.sql");
        write(tmp.path(), "000010_add_field.up.sql");
        let sets = discover(tmp.path()).unwrap();
        (tmp, sets)
    }

    #[test]
    fn discovers_and_sorts_migrations() {
        let (_tmp, sets) = fixture();
        assert_eq!(
            sets.iter().map(|s| s.version).collect::<Vec<_>>(),
            vec![1, 2, 3, 10]
        );
        assert!(sets[0].up.is_some());
        assert!(sets[1].up.is_none());
        assert!(sets[1].down.is_some());
        assert_eq!(sets[1].name, "seed_categories");
    }

    #[test]
    fn up_plan_skips_up_to_current_and_includes_empty_versions() {
        let (_tmp, sets) = fixture();
        assert_eq!(up_plan(&sets, -1).unwrap(), vec![1, 2, 3, 10]);
        assert_eq!(up_plan(&sets, 1).unwrap(), vec![2, 3, 10]);
        assert_eq!(up_plan(&sets, 2).unwrap(), vec![3, 10]);
        assert!(up_plan(&sets, 99).is_err());
    }

    #[test]
    fn down_plan_uses_previous_available_version() {
        let (_tmp, sets) = fixture();
        assert_eq!(down_plan(&sets, 10, Some(1)).unwrap(), vec![(10, 3)]);
        assert_eq!(
            down_plan(&sets, 3, None).unwrap(),
            vec![(3, 2), (2, 1), (1, -1)]
        );
        assert_eq!(down_plan(&sets, -1, None).unwrap(), Vec::new());
        assert_eq!(down_plan(&sets, 3, Some(0)).unwrap(), Vec::new());
    }

    #[test]
    fn duplicate_versions_are_rejected() {
        let tmp = TempDir::new().unwrap();
        write(tmp.path(), "000001_a.up.sql");
        write(tmp.path(), "000001_a.down.sql");
        write(tmp.path(), "000001_a.up.sql");
        // Overwriting via fs::write means we need a distinct second up file
        // with the same version and name to trigger the duplicate branch.
        write(tmp.path(), "000001_b.up.sql");
        assert!(matches!(
            discover(tmp.path()),
            Err(MigrationError::DuplicateVersion(1))
        ));
    }

    #[test]
    fn crc32_matches_go() {
        assert_eq!(crc32_ieee(b"123456789"), 0xcbf4_3926);
    }

    #[test]
    fn advisory_lock_key_matches_golang_migrate() {
        // Computed with Go's database.GenerateAdvisoryLockId semantics:
        // crc32("public\0schema_migrations\0life_tracker_test") * 1486364155.
        assert_eq!(
            advisory_lock_key_for("public", "schema_migrations", "life_tracker_test"),
            2_816_109_271
        );
    }

    #[test]
    fn missing_directory_errors() {
        let err = discover("/definitely/not/a/directory").unwrap_err();
        assert!(matches!(err, MigrationError::DirectoryNotFound(_)));
    }

    #[test]
    fn real_migration_directory_is_parseable() {
        let sets = discover(default_migrations_dir()).unwrap();
        assert!(sets.iter().any(|s| s.version == 1 && s.up.is_some()));
        assert!(sets.iter().any(|s| s.version == 23));
        // Sanity: the known 000002 down-only migration stays up-less.
        let v2 = sets.iter().find(|s| s.version == 2).unwrap();
        assert!(v2.up.is_none());
        assert!(v2.down.is_some());
        validate_sets(&sets).unwrap();
    }
}
