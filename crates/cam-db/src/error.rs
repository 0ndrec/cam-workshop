//! The one error of the index database.

use std::backtrace::Backtrace;
use std::error::Error;
use std::fmt;

/// Why the database did not do what was asked.
#[derive(Debug)]
pub struct DbError {
    /// Boxed: a failed migration carries much with it.
    reason: Box<Reason>,
    backtrace: Backtrace,
}

#[derive(Debug, thiserror::Error)]
enum Reason {
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("schema migration failed: {0}")]
    Migration(#[from] rusqlite_migration::Error),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid JSON in the database: {0}")]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    Refused(String),
    #[error("cannot start the scan threads: {0}")]
    Threads(#[from] rayon::ThreadPoolBuildError),
}

/// The result of asking the database.
pub type Result<T, E = DbError> = std::result::Result<T, E>;

impl DbError {
    /// A change of the plan that makes no sense (any more), for the reason
    /// `why`.
    pub(crate) fn refused(why: impl Into<String>) -> Self {
        Reason::Refused(why.into()).into()
    }

    /// A change of the plan was refused: the message says why, and nothing
    /// was changed.
    #[must_use]
    pub fn is_refused(&self) -> bool {
        matches!(*self.reason, Reason::Refused(_))
    }

    /// The database could not be brought up to the present schema.
    #[must_use]
    pub fn is_migration(&self) -> bool {
        matches!(*self.reason, Reason::Migration(_))
    }

    /// Where it happened, with `RUST_BACKTRACE` set. The message leaves it
    /// out, as it is shown to people.
    #[must_use]
    pub fn backtrace(&self) -> &Backtrace {
        &self.backtrace
    }
}

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.reason.fmt(f)
    }
}

impl Error for DbError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.reason.source()
    }
}

impl From<Reason> for DbError {
    fn from(reason: Reason) -> Self {
        Self {
            reason: Box::new(reason),
            backtrace: Backtrace::capture(),
        }
    }
}

impl From<rusqlite::Error> for DbError {
    fn from(e: rusqlite::Error) -> Self {
        Reason::from(e).into()
    }
}

impl From<rusqlite_migration::Error> for DbError {
    fn from(e: rusqlite_migration::Error) -> Self {
        Reason::from(e).into()
    }
}

impl From<std::io::Error> for DbError {
    fn from(e: std::io::Error) -> Self {
        Reason::from(e).into()
    }
}

impl From<serde_json::Error> for DbError {
    fn from(e: serde_json::Error) -> Self {
        Reason::from(e).into()
    }
}

impl From<rayon::ThreadPoolBuildError> for DbError {
    fn from(e: rayon::ThreadPoolBuildError) -> Self {
        Reason::from(e).into()
    }
}
