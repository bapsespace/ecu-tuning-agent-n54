//! Which rows of a log to use. A [`Mask`] is one flag per row; the stability filters work inside
//! segments, and [`Mask::runs`] cuts at time gaps, so nothing bridges a gap.

use crate::series::{hold_time, rate, rolling_std, DEFAULT_GAP_S};
use crate::{Log, Result};
use serde::Serialize;
use std::ops::Range;

/// The ready-made filters of `packs/bmw-n54/presets.json`, same numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Preset {
    /// Pedal at 95 % or more.
    Wot,
    /// Target over 3 psi and held within 0.3 psi for 1 s, wastegate duty std under 2 over 1 s, no
    /// lift-off (not: pedal over 60 with throttle under 81), actual within 2.5 psi of target.
    SteadyBoost,
    /// Both lambda readings are real (AFR 8 to 30).
    ValidLambda,
}

/// One flag per row of a log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Mask(pub Vec<bool>);

#[allow(clippy::should_implement_trait)]
impl Mask {
    /// The rows where `keep` is true for the channel's value (a NaN value is never kept).
    pub fn of(log: &Log, channel: &str, keep: impl Fn(f64) -> bool) -> Result<Mask> {
        let c = log.require(channel)?;
        Ok(Mask(
            c.values.iter().map(|&v| !v.is_nan() && keep(v)).collect(),
        ))
    }

    /// Rows where both are true.
    pub fn and(&self, other: &Mask) -> Mask {
        Mask(self.0.iter().zip(&other.0).map(|(a, b)| *a && *b).collect())
    }

    /// Rows where either is true.
    pub fn or(&self, other: &Mask) -> Mask {
        Mask(self.0.iter().zip(&other.0).map(|(a, b)| *a || *b).collect())
    }

    /// Rows where this one is false.
    pub fn not(&self) -> Mask {
        Mask(self.0.iter().map(|a| !a).collect())
    }

    /// Number of rows kept.
    pub fn count(&self) -> usize {
        self.0.iter().filter(|&&b| b).count()
    }

    /// The stretches of consecutive kept rows; a run also ends at a time gap longer than 1 s.
    pub fn runs(&self, log: &Log) -> Vec<Range<usize>> {
        let mut out = Vec::new();
        for s in log.segments(DEFAULT_GAP_S) {
            let mut start = None;
            for i in s.clone() {
                match (self.0.get(i).copied().unwrap_or(false), start) {
                    (true, None) => start = Some(i),
                    (false, Some(a)) => {
                        out.push(a..i);
                        start = None;
                    }
                    _ => {}
                }
            }
            if let Some(a) = start {
                out.push(a..s.end);
            }
        }
        out
    }

    /// Rows where the channel has held within `deadband` (sample to sample) for `seconds`.
    pub fn settled(log: &Log, channel: &str, deadband: f64, seconds: f64) -> Result<Mask> {
        let v = &log.require(channel)?.values;
        let hold = hold_time(v, &log.time, deadband, &log.segments(DEFAULT_GAP_S));
        Ok(Mask(hold.iter().map(|&h| h >= seconds).collect()))
    }

    /// Rows where the channel's standard deviation over the last `seconds` is under `max_std`.
    pub fn steady(log: &Log, channel: &str, max_std: f64, seconds: f64) -> Result<Mask> {
        let v = &log.require(channel)?.values;
        let std = rolling_std(v, &log.time, seconds, &log.segments(DEFAULT_GAP_S));
        Ok(Mask(std.iter().map(|&s| s < max_std).collect()))
    }

    /// Rows where the channel is rising (over 2 samples each way).
    pub fn rising(log: &Log, channel: &str) -> Result<Mask> {
        let v = &log.require(channel)?.values;
        let up = rate(v, &log.time, 2, &log.segments(DEFAULT_GAP_S));
        Ok(Mask(up.iter().map(|&r| r > 0.0).collect()))
    }

    /// One of the ready-made filters; an error names the channel the log lacks.
    pub fn preset(log: &Log, preset: Preset) -> Result<Mask> {
        match preset {
            Preset::Wot => Mask::of(log, "accel_ped_pos", |p| p >= 95.0),
            Preset::ValidLambda => {
                Ok(Mask::of(log, "lambda_b1", |_| true)?
                    .and(&Mask::of(log, "lambda_b2", |_| true)?))
            }
            Preset::SteadyBoost => {
                let target = &log.require("boost_target")?.values;
                let boost = &log.require("boost")?.values;
                let ped = &log.require("accel_ped_pos")?.values;
                let throttle = &log.require("throttle")?.values;
                // a comparison with NaN is false, as in the Python expression
                let held = Mask(
                    (0..log.rows())
                        .map(|i| {
                            target[i] > 3.0
                                && !(ped[i] > 60.0 && throttle[i] < 81.0)
                                && (target[i] - boost[i]).abs() <= 2.5
                        })
                        .collect(),
                );
                Ok(held
                    .and(&Mask::settled(log, "boost_target", 0.3, 1.0)?)
                    .and(&Mask::steady(log, "wgdc_after_pid", 2.0, 1.0)?))
            }
        }
    }
}
