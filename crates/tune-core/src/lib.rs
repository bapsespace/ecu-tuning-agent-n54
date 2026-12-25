//! XDF definitions, the tables of a bin, edits with TunerPro's rounding, diff and safe writing of a new bin.
//!
//! See `docs/DESIGN.md`. The reference is the Python program TunerPro4Linux; the format notes are its
//! `docs/dev/XDF_FORMAT.md`. Nothing here flashes an ECU.
#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod bin;
mod checksum;
mod diff;
mod edit;
mod equation;
mod error;
mod rational;
mod table;
mod xdf;

pub use bin::{write_new, Bin};
pub use checksum::{fix_checksums, Checked};
pub use diff::{diff, Diff, TableChange, UncomparedTable};
pub use edit::{apply, Applied, CellChange, CellEdit};
pub use error::{Error, Result};
pub use table::{read_table, AxisView, TableView};
pub use xdf::{TableDef, Xdf};
