//! Logs made ready for the rules: one name and one unit per channel, no window across a time gap,
//! which logs count, which map was driven.

use std::collections::BTreeMap;
use std::ops::Range;

use tune_core::Bin;

use crate::tables;
use crate::types::*;

/// A longer step between two rows ends a segment.
const GAP_S: f64 = 0.25;
/// Slack for the jitter of a 10 Hz clock.
const JITTER_S: f64 = 0.05;
const ECU_AT: Range<usize> = 0x1FC07..0x1FC0C;
pub(crate) const CYL: [&str; 6] = [
    "cyl1_timing_cor",
    "cyl2_timing_cor",
    "cyl3_timing_cor",
    "cyl4_timing_cor",
    "cyl5_timing_cor",
    "cyl6_timing_cor",
];

/// (name here, name in the log, units that may be given with the factor to ours)
type Source = (&'static str, &'static str, &'static [(&'static str, f64)]);
const PSI: &[(&str, f64)] = &[
    ("psi", 1.0),
    ("hPa", 0.014503774),
    ("bar", 14.503774),
    ("MPa", tables::PSI_PER_MPA),
];
const GAUGE: &[(&str, f64)] = &[("psi", 1.0)];
const PLAIN: &[(&str, f64)] = &[("", 1.0), ("-", 1.0), ("%", 1.0)];
const RPM: &[(&str, f64)] = &[("rpm", 1.0), ("", 1.0), ("1/min", 1.0)];
const PERCENT: &[(&str, f64)] = &[("%", 1.0)];
const DEGREES: &[(&str, f64)] = &[("deg", 1.0), ("deg crank", 1.0)];
const CELSIUS: &[(&str, f64)] = &[("degC", 1.0)];
const AFR: &[(&str, f64)] = &[("AFR", 1.0)];
const LAMBDA: &[(&str, f64)] = &[("-", 14.7), ("", 14.7), ("lambda", 14.7)];
const AIR: &[(&str, f64)] = &[("g/s", 1.0)];
const NM: &[(&str, f64)] = &[("Nm", 1.0)];

/// The first entry whose channel is in the log with a known unit is taken.
const SOURCES: &[Source] = &[
    ("rpm", "rpm", RPM),
    ("load_actual", "load_actual", PLAIN),
    ("load_req", "load_req", PLAIN),
    ("accel_ped_pos", "accel_ped_pos", PERCENT),
    ("accel_ped_pos", "accelerator_pedal", PERCENT),
    ("throttle", "throttle", PLAIN),
    ("gear", "gear", PLAIN),
    ("boost", "boost", GAUGE),
    ("boost_target", "boost_target", GAUGE),
    ("boost_setpoint", "boost_setpoint", PLAIN),
    ("amb_pressure", "amb_pressure", PSI),
    ("iat", "iat", CELSIUS),
    ("iat", "intake_air_temp_tans", CELSIUS),
    ("coolant", "coolant", CELSIUS),
    ("coolant", "coolant_temp", CELSIUS),
    ("rail_pressure", "rail_pressure", PSI),
    ("rail_pressure", "rail_pressure_actual", PSI),
    ("fuel_low_pressure", "fuel_low_pressure", PSI),
    ("fuel_low_pressure", "low_pressure_fuel", PSI),
    ("lambda_b1", "lambda_b1", AFR),
    ("lambda_b2", "lambda_b2", AFR),
    ("lambda_b1", "lambda_bank_1_sensor", LAMBDA),
    ("lambda_b2", "lambda_bank_2_sensor", LAMBDA),
    ("stft_b1", "stft_b1", PERCENT),
    ("stft_b2", "stft_b2", PERCENT),
    ("ltft_b1", "ltft_b1", PERCENT),
    ("ltft_b2", "ltft_b2", PERCENT),
    ("wgdc_after_pid", "wgdc_after_pid", PERCENT),
    ("wgdc_base", "wgdc_base", PERCENT),
    ("maf_req_wgdc", "maf_req_wgdc", AIR),
    ("maf", "maf", AIR),
    ("torque_actual", "torque_actual", NM),
    ("misfires", "misfires_since_engine_start", PLAIN),
    (CYL[0], CYL[0], DEGREES),
    (CYL[1], CYL[1], DEGREES),
    (CYL[2], CYL[2], DEGREES),
    (CYL[3], CYL[3], DEGREES),
    (CYL[4], CYL[4], DEGREES),
    (CYL[5], CYL[5], DEGREES),
];

/// One usable log.
pub(crate) struct Frame<'a> {
    pub source: usize,
    pub name: String,
    pub bin: &'a Bin,
    /// It ran on the bin that is being changed.
    pub current: bool,
    /// `YYYY-MM-DD`.
    pub date: Option<String>,
    /// The map it was driven in, when only one fits.
    pub slot: Option<u8>,
    /// Every map (from 0) it may have been driven in; all four when it doesn't show.
    pub maybe: Vec<usize>,
    pub t: Vec<f64>,
    seg_start: Vec<usize>,
    channels: BTreeMap<&'static str, Vec<f64>>,
    /// AFR per bank before the valid range was applied (a bank that does not burn reads far above 30).
    pub afr_raw: [Option<Vec<f64>>; 2],
}

impl Frame<'_> {
    pub fn get(&self, name: &str) -> Option<&[f64]> {
        self.channels.get(name).map(Vec::as_slice)
    }

    /// The channel, or an error naming it.
    pub fn need(&self, name: &str) -> Result<&[f64], String> {
        self.get(name).ok_or_else(|| name.to_string())
    }

    pub fn missing(&self, names: &[&str]) -> Vec<String> {
        names
            .iter()
            .filter(|n| self.get(n).is_none())
            .map(|n| n.to_string())
            .collect()
    }

    /// The rows of the last `seconds` up to row `i`, inside its segment.
    pub fn trail(&self, i: usize, seconds: f64) -> Range<usize> {
        let from = self.t[i] - seconds - JITTER_S;
        let mut a = i;
        while a > self.seg_start[i] && self.t[a - 1] >= from {
            a -= 1;
        }
        a..i + 1
    }

    /// Like [`Frame::trail`]; `None` when the segment is not that old yet.
    pub fn full_trail(&self, i: usize, seconds: f64) -> Option<Range<usize>> {
        (self.t[i] - self.t[self.seg_start[i]] >= seconds - JITTER_S).then(|| self.trail(i, seconds))
    }

    /// `n` rows before and after row `i`, cut at the segment.
    pub fn around(&self, i: usize, n: usize) -> Range<usize> {
        let a = i.saturating_sub(n).max(self.seg_start[i]);
        let mut b = i + 1;
        while b < self.t.len() && b <= i + n && self.seg_start[b] == self.seg_start[i] {
            b += 1;
        }
        a..b
    }

    /// The row before, when it is in the same segment.
    pub fn before(&self, i: usize) -> Option<usize> {
        (i > self.seg_start[i]).then(|| i - 1)
    }

    /// The pedal was lifted by more than 20 points in the last 0.5 s.
    pub fn lift(&self, pedal: &[f64], i: usize) -> bool {
        let peak = self.trail(i, 0.5).map(|k| pedal[k]).fold(f64::NEG_INFINITY, f64::max);
        peak - pedal[i] > 20.0
    }

    /// The pedal stayed at or above `least` for the last 0.5 s. An unknown value does not end it.
    pub fn held(&self, pedal: &[f64], i: usize, least: f64) -> bool {
        self.full_trail(i, 0.5)
            .is_some_and(|mut r| r.all(|k| pedal[k].is_nan() || pedal[k] >= least))
    }

    /// The gear channel moved in the last 0.8 s. A gear that is not known is not a change.
    pub fn gear_change(&self, i: usize) -> bool {
        self.get("gear").is_some_and(|g| {
            let r = self.trail(i, 0.7);
            r.clone()
                .any(|k| self.before(k).is_some_and(|p| (g[k] - g[p]).abs() > 0.0))
        })
    }

    /// Whether [`Frame::gear_change`] can tell at all around row `i`.
    pub fn gear_known(&self, i: usize) -> bool {
        self.get("gear")
            .is_some_and(|g| self.trail(i, 0.8).all(|k| !g[k].is_nan()))
    }

    /// Every map this log may have been driven in passes.
    pub fn in_every_map(&self, pass: impl Fn(usize) -> bool) -> bool {
        self.maybe.iter().all(|&s| pass(s))
    }

    /// The runs of rows that pass, inside segments.
    pub fn runs(&self, keep: impl Fn(usize) -> bool) -> Vec<Range<usize>> {
        let mut out: Vec<Range<usize>> = Vec::new();
        for i in (0..self.t.len()).filter(|&i| keep(i)) {
            match out.last_mut() {
                Some(r) if r.end == i && self.seg_start[i] == self.seg_start[i - 1] => r.end = i + 1,
                _ => out.push(i..i + 1),
            }
        }
        out
    }

    /// The stretches without a time gap.
    pub fn segments(&self) -> Vec<Range<usize>> {
        self.runs(|_| true)
    }

    /// The seconds a run of rows stands for: its span plus one step.
    pub fn seconds(&self, r: &Range<usize>) -> f64 {
        let n = r.len();
        if n < 2 {
            return 0.0;
        }
        (self.t[r.end - 1] - self.t[r.start]) * n as f64 / (n - 1) as f64
    }

    /// Full-throttle pulls: pedal >= 95, load >= 150, rpm >= 3000, at least 1.5 s.
    pub fn pulls(&self) -> Vec<Range<usize>> {
        let (Some(p), Some(l), Some(n)) = (self.get("accel_ped_pos"), self.get("load_actual"), self.get("rpm")) else {
            return Vec::new();
        };
        self.runs(|i| p[i] >= 95.0 && l[i] >= 150.0 && n[i] >= 3000.0)
            .into_iter()
            .filter(|r| self.seconds(r) >= 1.5 - JITTER_S)
            .collect()
    }
}

/// The ECU software id a bin carries.
pub(crate) fn bin_ecu(bin: &Bin) -> Option<&str> {
    let id = std::str::from_utf8(bin.bytes().get(ECU_AT)?).ok()?;
    id.bytes().all(|b| b.is_ascii_alphanumeric()).then_some(id)
}

/// `YYYY-MM-DD`, a day that exists.
pub(crate) fn date(text: &str) -> Option<String> {
    let d = text.get(..10)?;
    let ok = d.bytes().enumerate().all(|(i, b)| match i {
        4 | 7 => b == b'-',
        _ => b.is_ascii_digit(),
    });
    let part = |r: Range<usize>| d.get(r).and_then(|s| s.parse::<u32>().ok());
    let (year, month, day) = (part(0..4)?, part(5..7)?, part(8..10)?);
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => 0,
    };
    (ok && (1..=days).contains(&day)).then(|| d.to_string())
}

pub(crate) fn median(mut v: Vec<f64>) -> Option<f64> {
    v.retain(|a| !a.is_nan());
    v.sort_by(f64::total_cmp);
    let n = v.len();
    match n {
        0 => None,
        _ if n % 2 == 1 => Some(v[n / 2]),
        _ => Some((v[n / 2 - 1] + v[n / 2]) / 2.0),
    }
}

/// The logs that count, and what became of each.
pub(crate) fn frames<'a>(input: &Input<'a>) -> (Vec<Frame<'a>>, Vec<LogUse>) {
    let ours = bin_ecu(input.bin);
    let mut frames = Vec::new();
    let mut uses = Vec::new();
    for (source, s) in input.sources.iter().enumerate() {
        // An N54Logger file names the A2L it was made with (4CC3KM0S); its last four letters are the ECU's.
        let ecu = s.log.ecu.clone().or_else(|| {
            let c = s.log.calid.as_deref()?;
            Some(format!("I{}", c.get(c.len().checked_sub(4)?..)?))
        });
        let why = match (&ecu, ours, s.bin) {
            (_, None, _) => Some("wrong_ecu: the bin carries no readable ECU id".to_string()),
            (None, ..) => Some("wrong_ecu: the log does not say which ECU it is from".into()),
            (Some(e), Some(o), _) if e != o => Some(format!("wrong_ecu: the log is from {e:?}, the bin is {o:?}")),
            (.., None) => Some("unknown_bin: nobody confirmed which revision this log ran on".into()),
            (_, Some(o), Some(b)) if bin_ecu(b) != Some(o) => {
                Some("wrong_ecu: the bin it ran on is from another ECU".into())
            }
            _ if s.log.time.is_empty() => Some("the log has no rows".into()),
            _ => None,
        };
        let frame = match (&why, s.bin) {
            (None, Some(bin)) => Some(frame(input, source, s, bin)),
            _ => None,
        };
        uses.push(LogUse {
            source,
            log: s.log.name.clone(),
            used: frame.is_some(),
            why: why.unwrap_or_default(),
            slot: frame.as_ref().and_then(|f| f.slot),
            pulls: frame.as_ref().map_or(0, |f| f.pulls().len()),
        });
        frames.extend(frame);
    }
    (frames, uses)
}

fn frame<'a>(input: &Input<'a>, source: usize, s: &LogSource<'a>, bin: &'a Bin) -> Frame<'a> {
    let t = s.log.time.clone();
    let mut seg_start = vec![0; t.len()];
    for i in 1..t.len() {
        let step = t[i] - t[i - 1];
        seg_start[i] = if step > 0.0 && step <= GAP_S {
            seg_start[i - 1]
        } else {
            i
        };
    }
    let mut channels: BTreeMap<&'static str, Vec<f64>> = BTreeMap::new();
    let mut afr_raw = [None, None];
    for (name, from, units) in SOURCES {
        let Some(c) = s.log.channel(from).filter(|c| c.values.len() == t.len()) else {
            continue;
        };
        let Some((_, factor)) = units.iter().find(|(u, _)| *u == c.unit) else {
            continue;
        };
        if channels.contains_key(name) {
            continue;
        }
        let clean = |v: &f64| if v.is_finite() { v * factor } else { f64::NAN };
        let mut values: Vec<f64> = c.values.iter().map(clean).collect();
        if let Some(bank) = ["lambda_b1", "lambda_b2"].iter().position(|n| n == name) {
            let raw = c.raw.as_ref().filter(|r| r.len() == t.len()).unwrap_or(&c.values);
            afr_raw[bank] = Some(raw.iter().map(clean).collect());
            values
                .iter_mut()
                .filter(|v| !(8.0..=30.0).contains(*v))
                .for_each(|v| *v = f64::NAN);
        }
        channels.insert(name, values);
    }
    let mut f = Frame {
        source,
        name: s.log.name.clone(),
        bin,
        current: bin.bytes() == input.bin.bytes(),
        date: date(&s.log.label()),
        slot: None,
        maybe: Vec::new(),
        t,
        seg_start,
        channels,
        afr_raw,
    };
    f.maybe = driven(input, &f).unwrap_or_else(|| (0..4).collect());
    f.slot = match f.maybe[..] {
        [one] => Some(one as u8 + 1),
        _ => None,
    };
    f
}

/// The maps (from 0) whose load target the full-throttle request follows within 3 points, never empty.
fn driven(input: &Input, f: &Frame) -> Option<Vec<usize>> {
    let (pedal, request, rpm) = (f.get("accel_ped_pos")?, f.get("load_req")?, f.get("rpm")?);
    let rows: Vec<usize> = (0..f.t.len())
        .filter(|&i| pedal[i] >= 97.0 && !request[i].is_nan() && !rpm[i].is_nan())
        .collect();
    if rows.len() < 10 {
        return None;
    }
    let hits = (0..4).filter(|&i| {
        tables::load_target(input.xdf, f.bin, i).is_ok_and(|t| {
            t.y.values.iter().any(|gear| {
                let off = rows
                    .iter()
                    .map(|&k| request[k] - tables::lookup(&t, rpm[k], *gear))
                    .collect();
                median(off).is_some_and(|m| m.abs() <= 3.0)
            })
        })
    });
    Some(hits.collect::<Vec<_>>()).filter(|h| !h.is_empty())
}

/// The map a rule works on: the profile's, or the one all clear logs agree on. They may not contradict.
pub(crate) fn slot(input: &Input, frames: &[Frame]) -> Result<usize, String> {
    let mut seen: Vec<u8> = frames.iter().filter_map(|f| f.slot).collect();
    seen.sort_unstable();
    seen.dedup();
    match (input.car.slot, seen.as_slice()) {
        (Some(p), _) if tables::slot_index(p).is_none() => Err(format!("map slot {p} does not exist (1 to 4)")),
        (Some(p), []) => Ok(usize::from(p) - 1),
        (Some(p), s) if s.contains(&p) => Ok(usize::from(p) - 1),
        (Some(p), s) => Err(format!("the profile says map {p}, but the logs show map {s:?}")),
        (None, [one]) => tables::slot_index(*one).ok_or_else(|| "no such map slot".into()),
        (None, []) => Err(
            "the logs do not show which map was driven: name the slot in the car profile, or log a full-throttle pull"
                .into(),
        ),
        (None, s) => Err(format!(
            "the logs are from several maps {s:?}: name the slot in the car profile"
        )),
    }
}
