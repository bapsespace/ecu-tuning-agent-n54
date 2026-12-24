//! One error type for the whole program. Every message says what to do next where that is known.

/// Why something was not done.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The request is not allowed or makes no sense; the text says why and what to do.
    #[error("{0}")]
    Refused(String),
    /// Nothing by that name.
    #[error("{0}")]
    NotFound(String),
    /// A stored or logged file is not what it was.
    #[error("{0}")]
    Damaged(String),
    /// Someone else changed the project meanwhile, or holds its lock.
    #[error("{0}")]
    Busy(String),
    /// Reading or writing failed.
    #[error("{0}: {1}")]
    Io(String, std::io::Error),
    /// From the XDF / bin part.
    #[error(transparent)]
    Core(#[from] tune_core::Error),
    /// From the log reader.
    #[error(transparent)]
    Log(#[from] tune_logs::LogError),
    /// From the rules.
    #[error(transparent)]
    Rule(#[from] tune_rules::RuleError),
}

/// Result with [`Error`].
pub type Result<T> = std::result::Result<T, Error>;

/// Shorthand for a refusal.
pub fn refuse<T>(why: impl Into<String>) -> Result<T> {
    Err(Error::Refused(why.into()))
}
