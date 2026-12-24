use std::path::PathBuf;

/// Why something could not be done. Every message is meant for a person.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A file could not be read or written.
    #[error("{path}: {source}", path = path.display())]
    Io {
        /// The file.
        path: PathBuf,
        /// What the system said.
        source: std::io::Error,
    },
    /// The file is not a usable XDF.
    #[error("not an XDF file: {0}")]
    NotXdf(String),
    /// No table has this id or title.
    #[error("no table \"{0}\"{1}")]
    NotFound(String, String),
    /// Several tables have this title.
    #[error("{count} tables are titled \"{name}\": {ids}; use an id")]
    Ambiguous {
        /// What was asked for.
        name: String,
        /// How many match.
        count: usize,
        /// Their ids.
        ids: String,
    },
    /// The table uses something this program does not handle, or its definition is broken.
    #[error("{0}")]
    Unsupported(String),
    /// The bin does not fit the definition.
    #[error("{0}")]
    BinMismatch(String),
    /// An edit or a write was refused so that nothing wrong gets written.
    #[error("{0}")]
    Refused(String),
}

/// Result with [`Error`].
pub type Result<T> = std::result::Result<T, Error>;
