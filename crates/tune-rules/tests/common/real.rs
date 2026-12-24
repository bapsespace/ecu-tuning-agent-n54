//! The author's real files, read where they are: `N54_LOGS_DIR`, `N54_XDF`, `N54_BIN_<revision>`, and the numbers expected
//! on them, `N54_EXPECTED` (see `tools/real_files.py`). `None`, and a line saying so, when one is absent.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::Value;
use tune_core::{Bin, Xdf};
use tune_logs::Log;

pub struct Real {
    /// The part of `N54_EXPECTED` this test asked for.
    pub expected: Value,
    pub xdf: Xdf,
    /// (revision, bin), oldest first
    pub bins: Vec<(u32, Bin)>,
    /// (revision, log), by file name
    pub logs: Vec<(u32, Log)>,
}

/// The path in this variable. The line goes to the real stderr, so it shows without `--nocapture`.
fn path(name: &str) -> Option<PathBuf> {
    let why = match std::env::var_os(name).filter(|v| !v.is_empty()) {
        None => "is not set".to_string(),
        Some(v) if Path::new(&v).exists() => return Some(v.into()),
        Some(v) => format!("is {}, which does not exist", Path::new(&v).display()),
    };
    // in one piece: the tests run side by side
    let line = format!("skipped: needs the author's real files; {name} {why}\n");
    let _ = std::io::stderr().write_all(line.as_bytes());
    None
}

/// The revision a log ran on: the two digits after the first dot in its file name.
fn revision(name: &str) -> Option<u32> {
    let two = name.split_once('.')?.1.get(..2)?;
    two.bytes().all(|b| b.is_ascii_digit()).then(|| two.parse().ok())?
}

/// `part` of the expected numbers, the bins it lists under "revisions" and the logs of its "logs".
pub fn load(part: &str) -> Option<Real> {
    let folder = path("N54_LOGS_DIR")?;
    let xdf = path("N54_XDF")?;
    let expected = std::fs::read(path("N54_EXPECTED")?).expect("N54_EXPECTED can be read");
    let expected: Value = serde_json::from_slice(&expected).expect("N54_EXPECTED is JSON");
    let expected = expected[part].clone();
    let bins: Vec<_> = numbers(&expected["revisions"])
        .into_iter()
        .map(|v| Some((v, path(&format!("N54_BIN_{v}"))?)))
        .collect::<Option<_>>()?;
    let revisions = numbers(&expected["logs"]);
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder)
        .ok()?
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "csv"))
        .collect();
    files.sort();
    let mut logs = Vec::new();
    for p in files {
        if let Some(v) = revision(p.file_name()?.to_str()?).filter(|v| revisions.contains(v)) {
            logs.push((v, Log::load(&p).expect("a real log loads")));
        }
    }
    Some(Real {
        expected,
        xdf: Xdf::load(&xdf).expect("the real XDF loads"),
        bins: bins
            .iter()
            .map(|(v, p)| (*v, Bin::load(p).expect("a real bin loads")))
            .collect(),
        logs,
    })
}

/// A list of revisions.
pub fn numbers(v: &Value) -> Vec<u32> {
    serde_json::from_value(v.clone()).expect("a list of revisions")
}

impl Real {
    /// The bin of a revision; for an older one than the bins go back, the oldest (only for the review).
    pub fn bin(&self, revision: u32) -> &Bin {
        let revision = revision.max(self.bins[0].0);
        &self
            .bins
            .iter()
            .find(|(v, _)| *v == revision)
            .expect("that revision's bin")
            .1
    }

    /// The logs of these revisions, each with its bin.
    pub fn sources(&self, revisions: &[u32]) -> Vec<tune_rules::LogSource<'_>> {
        self.logs
            .iter()
            .filter(|(v, _)| revisions.contains(v))
            .map(|(v, log)| tune_rules::LogSource {
                log,
                bin: Some(self.bin(*v)),
            })
            .collect()
    }
}
