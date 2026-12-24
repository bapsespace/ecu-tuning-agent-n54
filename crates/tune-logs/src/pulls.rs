//! Wide-open-throttle pulls: the Python program's `pulls` search (pedal >= 95 % with rpm rising,
//! at least 2 s, no time gap) with a few numbers about each.

use crate::{Log, Mask, Preset};
use serde::Serialize;

/// The shortest pull, seconds from its first to its last sample.
const MIN_SECONDS: f64 = 2.0;

/// One pull. `None` means the log lacks the channel or has no value for it during the pull.
#[derive(Debug, Clone, Serialize)]
pub struct Pull {
    /// Index of the log in the slice given to [`find_pulls`].
    pub log: usize,
    /// First row.
    pub start: usize,
    /// One past the last row (`start..end`).
    pub end: usize,
    /// Time of the first sample on the log's clock.
    pub t_start: f64,
    /// Time of the last sample.
    pub t_end: f64,
    /// `t_end - t_start`.
    pub seconds: f64,
    /// rpm at the first sample with a value.
    pub rpm_from: Option<f64>,
    /// rpm at the last sample with a value.
    pub rpm_to: Option<f64>,
    /// The gear logged most often (a tie goes to the lower number).
    pub gear: Option<f64>,
    /// Highest `boost` (psi gauge in MHD logs).
    pub boost_peak: Option<f64>,
    /// Highest `boost_target`.
    pub boost_target_peak: Option<f64>,
    /// Mean of `boost_target - boost` over the samples with a target above 0: positive = under target.
    pub boost_error_mean: Option<f64>,
    /// Largest `boost_target - boost` (worst underboost) over the same samples.
    pub boost_error_max: Option<f64>,
    /// Smallest `boost_target - boost`: negative = overshoot.
    pub boost_error_min: Option<f64>,
    /// Per cylinder 1..6 the most knock retard: the *minimum* of `cylN_timing_cor`, which is logged
    /// as 0 or negative degrees (negative = timing taken out).
    pub knock: [Option<f64>; 6],
    /// Lowest valid reading of either lambda channel, in its unit (AFR in MHD logs): the richest.
    pub lambda_min: Option<f64>,
    /// Highest valid reading of either lambda channel: the leanest.
    pub lambda_max: Option<f64>,
    /// Lowest `rail_pressure` (psi in MHD logs).
    pub rail_min: Option<f64>,
}

/// All pulls of all logs, in log then time order. A log without `accel_ped_pos` or `rpm` (N54Logger
/// files have no such pedal channel) has none: check for those channels before reading "no pulls".
pub fn find_pulls(logs: &[Log]) -> Vec<Pull> {
    let mut out = Vec::new();
    for (index, log) in logs.iter().enumerate() {
        let (Ok(wot), Ok(rising)) = (Mask::preset(log, Preset::Wot), Mask::rising(log, "rpm"))
        else {
            continue;
        };
        for run in wot.and(&rising).runs(log) {
            let (start, end) = (run.start, run.end);
            if log.time[end - 1] - log.time[start] >= MIN_SECONDS - 1e-9 {
                out.push(describe(log, index, start, end));
            }
        }
    }
    out
}

fn describe(log: &Log, index: usize, start: usize, end: usize) -> Pull {
    let slice = |name: &str| log.channel(name).map(|c| &c.values[start..end]);
    let values = |name: &str| {
        slice(name)
            .into_iter()
            .flatten()
            .copied()
            .filter(|v| !v.is_nan())
    };
    let min = |name: &str| values(name).reduce(f64::min);
    let max = |name: &str| values(name).reduce(f64::max);

    let errors: Vec<f64> = match (slice("boost_target"), slice("boost")) {
        (Some(t), Some(b)) => t
            .iter()
            .zip(b)
            .filter(|(t, b)| **t > 0.0 && !b.is_nan())
            .map(|(t, b)| t - b)
            .collect(),
        _ => Vec::new(),
    };
    let mut gears: Vec<f64> = values("gear").collect();
    gears.sort_by(f64::total_cmp);
    let gear = gears
        .chunk_by(|a, b| a == b)
        .fold(None, |best: Option<&[f64]>, c| match best {
            Some(b) if b.len() >= c.len() => Some(b),
            _ => Some(c),
        })
        .map(|c| c[0]);
    let both = || values("lambda_b1").chain(values("lambda_b2"));
    Pull {
        log: index,
        start,
        end,
        t_start: log.time[start],
        t_end: log.time[end - 1],
        seconds: log.time[end - 1] - log.time[start],
        rpm_from: values("rpm").next(),
        rpm_to: values("rpm").next_back(),
        gear,
        boost_peak: max("boost"),
        boost_target_peak: max("boost_target"),
        boost_error_mean: (!errors.is_empty())
            .then(|| errors.iter().sum::<f64>() / errors.len() as f64),
        boost_error_max: errors.iter().copied().reduce(f64::max),
        boost_error_min: errors.iter().copied().reduce(f64::min),
        knock: std::array::from_fn(|i| min(&format!("cyl{}_timing_cor", i + 1))),
        lambda_min: both().reduce(f64::min),
        lambda_max: both().reduce(f64::max),
        rail_min: min("rail_pressure"),
    }
}
