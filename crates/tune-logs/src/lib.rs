//! Datalogs (MHD CSV, N54Logger CSV) and the numbers taken from them: channels, sample masks,
//! wide-open-throttle pulls and per-cell statistics on a table grid. See docs/DESIGN.md.
//!
//! The behaviour follows the Python program's `tp4l.logs` (channel names, invalid lambda, filters,
//! cell statistics). No VIN survives parsing: the header line that carries it is never stored and
//! every text taken from a file is passed through [`scrub`].
#![forbid(unsafe_code)]

mod channels;
mod grid;
mod mask;
mod parse;
mod pulls;
pub mod series;

pub use channels::{default_slug, scrub, ALIASES};
pub use grid::{
    cell_stats, fsum, percentile, samples, BilinearStat, CellStat, Grid, NearestStat, Outside,
    Sample,
};
pub use mask::{Mask, Preset};
pub use parse::{Format, SkippedLine};
pub use pulls::{find_pulls, Pull};

use serde::Serialize;
use std::path::Path;

/// What can go wrong when reading or using a log. No message contains file content that could be a VIN.
#[derive(Debug, thiserror::Error)]
pub enum LogError {
    /// The file could not be read.
    #[error("can't read {name}: {source}")]
    Io {
        /// Scrubbed file name.
        name: String,
        /// The system's error.
        source: std::io::Error,
    },
    /// No header line was found where one must be.
    #[error("not a readable log: {name} has no header line starting '{expected}' in its first {lines} lines")]
    NoHeader {
        /// Scrubbed file name.
        name: String,
        /// How the header line has to start.
        expected: &'static str,
        /// How many lines were looked at.
        lines: usize,
    },
    /// The file is larger than the reader accepts (size, columns or rows).
    #[error("{name} is too large to be a datalog ({what})")]
    TooLarge {
        /// Scrubbed file name.
        name: String,
        /// Which limit was passed.
        what: &'static str,
    },
    /// A channel that the operation needs is not in this log.
    #[error("{log} has no channel {channel}")]
    NoSuchChannel {
        /// Log name.
        log: String,
        /// The channel asked for.
        channel: String,
    },
}

/// Result of the functions of this crate.
pub type Result<T> = std::result::Result<T, LogError>;

/// One log channel: a column of the file.
#[derive(Debug, Clone, Serialize)]
pub struct Channel {
    /// Stable name (`rpm`, `boost`, `stft_b1`, `cyl1_timing_cor` ...), the same as the Python program's.
    pub name: String,
    /// The column name as written in the file, e.g. `RPM (RPM)`.
    pub header: String,
    /// Canonical unit (`rpm`, `psi`, `degC`, `hPa` ...), `""` when the file gives none.
    pub unit: String,
    /// One value per row; NaN = invalid or missing.
    pub values: Vec<f64>,
    /// The values before the valid range was applied; `None` when no value was changed.
    #[serde(skip)]
    pub raw: Option<Vec<f64>>,
}

impl Channel {
    /// A channel made in code (tests, derived values): the header is the name.
    pub fn new(name: &str, unit: &str, values: Vec<f64>) -> Channel {
        Channel {
            name: name.into(),
            header: name.into(),
            unit: unit.into(),
            values,
            raw: None,
        }
    }
}

/// A datalog in memory.
#[derive(Debug, Clone, Serialize)]
pub struct Log {
    /// The file name, with anything that looks like a VIN removed.
    pub name: String,
    /// ECU software id from MHD's stamp (`IKM0S`); `None` for N54Logger files.
    pub ecu: Option<String>,
    /// The bin named in MHD's stamp (MHD may cut it short).
    pub bin_name: Option<String>,
    /// The `Time` column in seconds, on the logger's own clock (not zero at the start).
    pub time: Vec<f64>,
    /// The channels in file order (`Time` is not among them).
    pub channels: Vec<Channel>,
    /// Which reader made it.
    pub format: Format,
    /// `YYYY-MM-DD HH_MM_SS` from the N54Logger's `#Started:` line.
    pub started: Option<String>,
    /// MHD version or N54Logger version.
    pub logger_version: Option<String>,
    /// Software the N54Logger's A2L belongs to (`4CC3KM0S`), from its header.
    pub calid: Option<String>,
    /// Lines that could not be used (at most the first 100 are listed).
    pub skipped: Vec<SkippedLine>,
    /// How many lines were skipped in all.
    pub skipped_total: usize,
    /// Notes about the file (skipped rows, converted units, time going backwards ...).
    pub warnings: Vec<String>,
}

/// Files larger than this are refused.
pub const MAX_BYTES: u64 = 256 * 1024 * 1024;

impl Log {
    /// A log made in code (tests of the rules): no file behind it.
    pub fn new(name: &str, time: Vec<f64>, channels: Vec<Channel>) -> Log {
        Log {
            name: scrub(name),
            ecu: None,
            bin_name: None,
            time,
            channels,
            format: Format::Mhd,
            started: None,
            logger_version: None,
            calid: None,
            skipped: Vec::new(),
            skipped_total: 0,
            warnings: Vec::new(),
        }
    }

    /// Reads a log file. The log's name is the file name, VIN-like text removed.
    pub fn load(path: impl AsRef<Path>) -> Result<Log> {
        use std::io::Read;
        let path = path.as_ref();
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let shown = scrub(&name);
        let io = |source| LogError::Io {
            name: shown.clone(),
            source,
        };
        let file = std::fs::File::open(path).map_err(io)?;
        let mut data = Vec::new();
        file.take(MAX_BYTES + 1)
            .read_to_end(&mut data)
            .map_err(io)?;
        Log::parse(&name, &data)
    }

    /// Reads a log from bytes; `name` is its file name. The format is recognised from the content.
    pub fn parse(name: &str, data: &[u8]) -> Result<Log> {
        parse::parse(name, data)
    }

    /// Number of rows.
    pub fn rows(&self) -> usize {
        self.time.len()
    }

    /// The channel with this stable name, or with a short alias of it (`ped`, `target`, `stft1` ...).
    pub fn channel(&self, name: &str) -> Option<&Channel> {
        let find = |n: &str| self.channels.iter().find(|c| c.name == n);
        find(name).or_else(|| {
            ALIASES
                .iter()
                .find(|(alias, _)| *alias == name)
                .and_then(|(_, target)| find(target))
        })
    }

    /// Like [`Log::channel`], with an error naming what is missing.
    pub fn require(&self, name: &str) -> Result<&Channel> {
        self.channel(name).ok_or_else(|| LogError::NoSuchChannel {
            log: self.name.clone(),
            channel: scrub(name),
        })
    }

    /// Index ranges of the stretches without a time step longer than `gap_s`.
    pub fn segments(&self, gap_s: f64) -> Vec<std::ops::Range<usize>> {
        series::segments(&self.time, gap_s)
    }

    /// The short name the Python program prints: the N54Logger's start time, or `YYYY-MM-DD
    /// HH_MM_SS` from the file name, else the file name without `.csv`.
    pub fn label(&self) -> String {
        self.started
            .clone()
            .unwrap_or_else(|| channels::label(&self.name))
    }
}
