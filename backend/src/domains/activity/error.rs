//! Error and repository-failure types shared by the activity, routine and
//! social ports.
//!
//! The HTTP contract only surfaces the Go error *strings*. Database driver
//! details never leak: services translate [`RepoError`] into the exact Go
//! message before the controller maps it to a status code.

/// A user-facing domain error. The inner string is the exact Go message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DomainError(pub String);

impl DomainError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }

    pub fn message(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for DomainError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DomainError {}

impl From<&str> for DomainError {
    fn from(value: &str) -> Self {
        Self(value.to_string())
    }
}

impl From<String> for DomainError {
    fn from(value: String) -> Self {
        Self(value)
    }
}

pub type DomainResult<T> = std::result::Result<T, DomainError>;

/// Repository-level failure. `NotFound` lets services distinguish a missing
/// row from a database error, matching the Go `ErrXNotFound` sentinels.
#[derive(Debug)]
pub enum RepoError {
    NotFound,
    Database(sqlx::Error),
    Mongo(mongodb::error::Error),
}

impl std::fmt::Display for RepoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RepoError::NotFound => f.write_str("not found"),
            RepoError::Database(err) => write!(f, "database error: {err}"),
            RepoError::Mongo(err) => write!(f, "mongo error: {err}"),
        }
    }
}

impl std::error::Error for RepoError {}

impl From<sqlx::Error> for RepoError {
    fn from(value: sqlx::Error) -> Self {
        if matches!(value, sqlx::Error::RowNotFound) {
            RepoError::NotFound
        } else {
            RepoError::Database(value)
        }
    }
}

impl From<mongodb::error::Error> for RepoError {
    fn from(value: mongodb::error::Error) -> Self {
        RepoError::Mongo(value)
    }
}

impl From<&sqlx::Error> for RepoError {
    fn from(value: &sqlx::Error) -> Self {
        if matches!(value, sqlx::Error::RowNotFound) {
            RepoError::NotFound
        } else {
            RepoError::Database(sqlx::Error::Protocol(value.to_string()))
        }
    }
}
