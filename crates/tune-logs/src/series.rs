//! Time tools on one log: segments between gaps, dwell weights, rolling spread, hold time, rate.
//! Nothing here reaches across a gap.

use std::ops::Range;

/// A time step longer than this ends a segment.
pub const DEFAULT_GAP_S: f64 = 1.0;
/// The longest half-step that counts toward a sample's dwell weight.
pub const DWELL_CAP_S: f64 = 0.25;
/// The rolling window never looks further back than this many samples (guards against a file whose
/// time stands still).
const MAX_WINDOW: usize = 20_000;

/// Index ranges of the runs of samples whose steps are all `<= gap_s`.
pub fn segments(time: &[f64], gap_s: f64) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    for i in 1..time.len() {
        if time[i] - time[i - 1] > gap_s {
            out.push(start..i);
            start = i;
        }
    }
    if !time.is_empty() {
        out.push(start..time.len());
    }
    out
}

/// The time each sample stands for: half the step before plus half the step after, each at most
/// [`DWELL_CAP_S`], inside its segment.
pub fn dwell(time: &[f64], segs: &[Range<usize>]) -> Vec<f64> {
    let mut out = vec![0.0; time.len()];
    for s in segs {
        for i in s.clone() {
            let mut w = 0.0;
            if i > s.start {
                w += ((time[i] - time[i - 1]) / 2.0).min(DWELL_CAP_S);
            }
            if i + 1 < s.end {
                w += ((time[i + 1] - time[i]) / 2.0).min(DWELL_CAP_S);
            }
            out[i] = w;
        }
    }
    out
}

/// Compensated (Neumaier) sum, as Python 3.12's `sum` of floats.
fn sum(values: impl Iterator<Item = f64>) -> f64 {
    let (mut s, mut c) = (0.0f64, 0.0f64);
    for x in values {
        let t = s + x;
        if s.abs() >= x.abs() {
            c += (s - t) + x;
        } else {
            c += (x - t) + s;
        }
        s = t;
    }
    if c != 0.0 && c.is_finite() {
        s + c
    } else {
        s
    }
}

/// Sample standard deviation of the values in the trailing window `(t - window_s, t]` of the
/// segment, NaN ignored; NaN where the window holds fewer than 5 values.
pub fn rolling_std(values: &[f64], time: &[f64], window_s: f64, segs: &[Range<usize>]) -> Vec<f64> {
    let mut out = vec![f64::NAN; time.len()];
    // whole nanoseconds, so a sample exactly window_s back is outside the window
    let tick = |t: f64| (t * 1e9).round_ties_even() as i64;
    let span = tick(window_s);
    let mut window = Vec::new();
    for s in segs {
        let mut start = s.start;
        for i in s.clone() {
            while start < i && tick(time[start]) <= tick(time[i]).saturating_sub(span) {
                start += 1;
            }
            start = start.max(i.saturating_sub(MAX_WINDOW));
            window.clear();
            window.extend(values[start..=i].iter().copied().filter(|v| !v.is_nan()));
            let k = window.len();
            if k >= 5 {
                let mean = sum(window.iter().copied()) / k as f64;
                let sq = sum(window.iter().map(|v| (v - mean) * (v - mean)));
                out[i] = (sq / (k - 1) as f64).sqrt();
            }
        }
    }
    out
}

/// Seconds since the current hold began: a hold restarts when the value moves by more than
/// `deadband` from the previous sample (or is NaN), and at every segment start.
pub fn hold_time(values: &[f64], time: &[f64], deadband: f64, segs: &[Range<usize>]) -> Vec<f64> {
    let mut out = vec![0.0; time.len()];
    for s in segs {
        let mut began = s.start;
        for i in s.clone() {
            let v = values[i];
            if v.is_nan() {
                out[i] = f64::NAN;
                began = i + 1;
                continue;
            }
            if i > s.start && (values[i - 1].is_nan() || (v - values[i - 1]).abs() > deadband) {
                began = i;
            }
            out[i] = if began <= i {
                time[i] - time[began]
            } else {
                0.0
            };
        }
    }
    out
}

/// d(value)/dt per second: the difference between the samples `span` places before and after,
/// one-sided at the ends of a segment; NaN for a lone sample.
pub fn rate(values: &[f64], time: &[f64], span: usize, segs: &[Range<usize>]) -> Vec<f64> {
    let mut out = vec![f64::NAN; time.len()];
    for s in segs.iter().filter(|s| s.len() >= 2) {
        for i in s.clone() {
            let a = i.saturating_sub(span).max(s.start);
            let b = i.saturating_add(span).min(s.end - 1);
            let dt = time[b] - time[a];
            if dt > 0.0 {
                out[i] = (values[b] - values[a]) / dt;
            }
        }
    }
    out
}
