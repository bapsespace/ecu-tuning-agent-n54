//! Rule 3 (RULES.md section 3): fit `WGDC (Base)` to the duty that held the target.

use std::collections::BTreeSet;

use tune_core::{read_table, Bin, TableView, Xdf};
use tune_logs::series;

use crate::context::Context;
use crate::data::Frame;
use crate::refit::{self, Point};
use crate::review::sensor_ok;
use crate::tables::{self, Axes};
use crate::types::*;

/// Table points per psi still missing.
const DUTY_PER_PSI: f64 = 2.5;
const MIN_SAMPLES: usize = 30;
const MIN_PULLS: usize = 3;
const MIN_EVIDENCE: f64 = 5.0;
const MIN_CELL_PULLS: usize = 2;
const STEP: f64 = 3.0;
const NEIGHBOUR: f64 = 6.0;
const DEAD_BAND: f64 = 0.3;
const TOP: f64 = 54.0;
/// A setpoint worked out from the table is only reliable from here up.
const DERIVED_FROM: f64 = 2.6;

/// Tables that shape the duty: a log on other values says nothing about this one.
const EQUAL: [&str; 9] = [
    "WGDC (Base)",
    "WGDC to WGDC Position",
    "WGDC Position back to WGDC",
    "WGDC Adder (Airflow)",
    "WGDC D-Factor Multiplier",
    "WGDC Ceiling (Adder)",
    "WGDC P-Factor",
    "WGDC I-Factor",
    "WGDC D-Factor",
];

/// `logged base = T + back(pos(T, MAF))`.
struct Loop {
    position: TableView,
    back: TableView,
}

impl Loop {
    fn new(xdf: &Xdf, bin: &Bin) -> Result<Loop, String> {
        Ok(Loop {
            position: tables::load(xdf, bin, "WGDC to WGDC Position", (14, 10), Axes::Any)?,
            back: tables::load(xdf, bin, "WGDC Position back to WGDC", (1, 8), Axes::Any)?,
        })
    }

    /// The table value whose logged base would be `duty`.
    fn invert(&self, duty: f64, maf: f64) -> f64 {
        let (mut low, mut high) = (0.0, 100.0);
        for _ in 0..40 {
            let mid = (low + high) / 2.0;
            let position = tables::lookup(&self.position, mid, maf);
            if mid + tables::lookup(&self.back, position, 0.0) < duty {
                low = mid;
            } else {
                high = mid;
            }
        }
        (low + high) / 2.0
    }
}

struct Sample {
    setpoint: f64,
    maf_req: f64,
    maf: f64,
    duty: f64,
    error: f64,
    /// Which stretch of driving it is from.
    pull: usize,
    /// Which log.
    source: usize,
}

/// The setpoint at which the running table gives `value` in the column of `maf_req`.
fn setpoint(t: &TableView, value: f64, maf_req: f64) -> f64 {
    let y = &t.y.values;
    let column: Vec<f64> = y.iter().map(|sp| tables::lookup(t, maf_req, *sp)).collect();
    let last = column.len() - 1;
    let v = value.clamp(column[0], column[last].max(column[0]));
    let flat: Vec<f64> = (0..=last)
        .filter(|&i| (column[i] - v).abs() < 0.05)
        .map(|i| y[i])
        .collect();
    if flat.len() > 1 {
        return flat.iter().sum::<f64>() / flat.len() as f64;
    }
    let i = column.partition_point(|c| *c <= v);
    if i == 0 {
        y[0]
    } else if i > last {
        y[last]
    } else {
        y[i - 1] + (y[i] - y[i - 1]) * (v - column[i - 1]) / (column[i] - column[i - 1])
    }
}

/// The samples of one log; `pull` counts on from `pulls`.
fn samples(car: &CarProfile, f: &Frame, table: &TableView, own: &Loop, limit: f64, pulls: &mut usize) -> Vec<Sample> {
    let names = [
        "rpm",
        "boost",
        "boost_target",
        "accel_ped_pos",
        "throttle",
        "wgdc_after_pid",
        "wgdc_base",
        "maf_req_wgdc",
    ];
    let v: Vec<&[f64]> = names.iter().filter_map(|n| f.get(n)).collect();
    let [rpm, boost, target, pedal, throttle, duty, base, maf_req] = v[..] else {
        return Vec::new();
    };
    let n = f.t.len();
    let logged = f.get("boost_setpoint").zip(f.get("maf"));
    let recovered: Vec<f64>;
    let (sp, maf) = match logged {
        Some(both) => both,
        None => {
            recovered = (0..n)
                .map(|i| {
                    if base[i].is_nan() || maf_req[i].is_nan() {
                        f64::NAN
                    } else {
                        setpoint(table, own.invert(base[i], maf_req[i]), maf_req[i])
                    }
                })
                .collect();
            (recovered.as_slice(), maf_req)
        }
    };
    let usable = |i: usize, s: &Sample| {
        s.duty < limit - 1.0
            && duty[i] < limit - 1.0
            && sensor_ok(car, f, boost[i], i)
            && [s.setpoint, s.maf_req, s.maf, s.duty, s.error]
                .iter()
                .all(|v| v.is_finite())
    };
    let mut out: Vec<Sample> = Vec::new();
    let mut last: Option<f64> = None;
    let mut keep = |i: usize, mut s: Sample, last: &mut Option<f64>| {
        if last.is_none_or(|t| !(0.0..=1.0).contains(&(f.t[i] - t))) {
            *pulls += 1;
        }
        *last = Some(f.t[i]);
        s.pull = *pulls;
        out.push(s);
    };
    if logged.is_some() {
        let segs = f.segments();
        let held = series::hold_time(target, &f.t, 0.3, &segs);
        let spread = series::rolling_std(duty, &f.t, 1.0, &segs);
        for i in 0..n {
            let error = boost[i] - target[i];
            let settled = target[i] > 3.0
                && held[i] >= 1.0
                && error.abs() <= 2.5
                && spread[i] < 2.0
                && rpm[i] > 2600.0
                && !(pedal[i] > 60.0 && throttle[i] < 81.0);
            let s = Sample {
                setpoint: sp[i],
                maf_req: maf_req[i],
                maf: maf[i],
                duty: duty[i],
                error,
                pull: 0,
                source: f.source,
            };
            if settled && usable(i, &s) {
                keep(i, s, &mut last);
            }
        }
    }
    last = None;
    let mut kept = 0usize;
    for i in 0..n {
        if !(pedal[i] >= 95.0 && throttle[i] >= 78.0 && rpm[i] > 4000.0 && target[i] > 8.0) {
            continue;
        }
        let w = f.around(i, 5);
        if w.len() < 9 {
            continue;
        }
        let mean = |c: &[f64]| c[w.clone()].iter().sum::<f64>() / w.len() as f64;
        let error = mean(boost) - mean(target);
        let high = target[w.clone()].iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let low = target[w.clone()].iter().copied().fold(f64::INFINITY, f64::min);
        let s = Sample {
            setpoint: mean(sp),
            maf_req: mean(maf_req),
            maf: mean(maf),
            duty: mean(duty),
            error,
            pull: 0,
            source: f.source,
        };
        if !(high - low < 0.5 && error > -5.0) || !usable(i, &s) {
            continue;
        }
        kept += 1;
        if (kept - 1).is_multiple_of(3) && (logged.is_some() || s.setpoint >= DERIVED_FROM) {
            keep(i, s, &mut last);
        }
    }
    out
}

fn same_loop(xdf: &Xdf, a: &Bin, b: &Bin) -> bool {
    a.bytes() == b.bytes()
        || EQUAL.iter().all(|title| {
            let mut defs = xdf.tables().iter().filter(|t| t.title == *title);
            match (defs.next(), defs.next()) {
                (Some(d), None) => match (read_table(d, a), read_table(d, b)) {
                    (Ok(p), Ok(q)) => p.cells == q.cells && p.x.text == q.x.text && p.y.text == q.y.text,
                    _ => false,
                },
                _ => false,
            }
        })
}

pub(crate) fn run(ctx: &mut Context) -> Outcome {
    let held = ctx.stopped_by(Block::Wgdc);
    match (propose(ctx), held) {
        (Err(why), None) => ctx.refuse(why),
        (Err(why), Some(block)) => ctx.refuse(format!("{block}; {why}")),
        (Ok(reasons), Some(block)) => ctx.hold(block, reasons),
        (Ok(reasons), None) => ctx.answer(reasons, "the wastegate table stays as it is"),
    }
}

fn propose(ctx: &mut Context) -> Result<Vec<CellReason>, String> {
    ctx.gate(false)?;
    let input = ctx.input;
    let table = tables::wgdc(input.xdf, input.bin)?;
    let (rows, cols) = (table.cells.len(), table.x.values.len());
    let old = &table.cells;
    let falls = |a: f64, b: f64| b < a - 0.01;
    if old.iter().any(|r| r.windows(2).any(|w| falls(w[0], w[1])))
        || old
            .windows(2)
            .any(|w| w[0].iter().zip(&w[1]).any(|(a, b)| falls(*a, *b)))
    {
        return Err("the running WGDC (Base) does not rise with airflow and setpoint; fix that by hand first".into());
    }
    let own = Loop::new(input.xdf, input.bin)?;
    let limit = tables::load(input.xdf, input.bin, "WGDC Limit", (1, 1), Axes::Any)?.cells[0][0];
    ctx.pool(|f, _| same_loop(input.xdf, f.bin, input.bin));
    let mut pulls = 0;
    let mut all = Vec::new();
    for f in &ctx.frames {
        all.extend(samples(input.car, f, &table, &own, limit, &mut pulls));
    }
    let mean_error = all.iter().map(|s| s.error).sum::<f64>() / all.len().max(1) as f64;
    let counted = format!(
        "{} samples from {pulls} pulls, mean boost error {mean_error:+.2} psi",
        all.len()
    );
    if all.len() < MIN_SAMPLES || pulls < MIN_PULLS {
        return Err(format!(
            "too little data: {counted}; {MIN_SAMPLES} samples from {MIN_PULLS} pulls above 4000 rpm are needed"
        ));
    }
    ctx.notes.push(counted);
    let points: Vec<Point> = all
        .iter()
        .map(|s| Point {
            corners: tables::corners(&table, s.maf_req, s.setpoint),
            value: own.invert(s.duty, s.maf) - DUTY_PER_PSI * s.error,
        })
        .collect();
    let mut seen_in = vec![vec![BTreeSet::<(usize, usize)>::new(); cols]; rows];
    for (p, s) in points.iter().zip(&all) {
        for (r, c, w) in p.corners {
            if w > 0.0 {
                seen_in[r][c].insert((s.source, s.pull));
            }
        }
    }
    let evidence = refit::evidence(&points, rows, cols);
    let fitted = refit::least_squares(&points, old).ok_or("the fit has no solution for this data")?;
    let fitted = refit::rising(fitted, &evidence);

    let no_raise = if input.car.turbo == Turbo::T17 {
        ctx.stopped_by(Block::RaiseWgdc)
    } else {
        Some("with these (or unknown) turbos the duty may only go down".into())
    };
    let proven = |r: usize, c: usize| evidence[r][c] >= MIN_EVIDENCE && seen_in[r][c].len() >= MIN_CELL_PULLS;
    let mut change = vec![vec![0.0; cols]; rows];
    for r in 0..rows {
        for c in 0..cols {
            let wish = fitted[r][c] - old[r][c];
            if proven(r, c) && !(wish > 0.0 && no_raise.is_some()) {
                // a value outside the range may come back, not go further
                let room = (-old[r][c].max(0.0), (TOP - old[r][c]).max(0.0));
                change[r][c] = wish.clamp(-STEP, STEP).clamp(room.0, room.1);
            }
        }
    }
    // dropping a small change can leave a neighbour without room, so both until nothing is dropped
    loop {
        change = refit::shrink(old, &change, NEIGHBOUR);
        let mut dropped = false;
        for v in change.iter_mut().flatten() {
            if *v != 0.0 && v.abs() < DEAD_BAND {
                *v = 0.0;
                dropped = true;
            }
        }
        if !dropped {
            break;
        }
    }
    let mut reasons = Vec::new();
    for r in 0..rows {
        for c in 0..cols {
            let wish = fitted[r][c] - old[r][c];
            if !proven(r, c) || wish.abs() < DEAD_BAND {
                continue;
            }
            let limited_by = if change[r][c] == wish {
                None
            } else if let Some(why) = no_raise.as_ref().filter(|_| wish > 0.0) {
                Some(why.clone())
            } else if change[r][c].abs() == STEP {
                Some(format!("at most {STEP} points per revision"))
            } else {
                Some(format!(
                    "its neighbours: the table must rise, in steps of {NEIGHBOUR} at most, and stay in 0 to {TOP}"
                ))
            };
            let mut new = old[r][c] + change[r][c];
            if new != old[r][c] {
                let fits = |v: f64| (v - old[r][c]).abs() <= STEP && (v <= TOP || v < old[r][c]);
                new = ctx.storable((&table.id, r, c), old[r][c], new, fits);
            }
            reasons.push(CellReason {
                table: table.id.clone(),
                title: table.title.clone(),
                row: r,
                col: c,
                x: table.x.values[c],
                y: table.y.values[r],
                old: old[r][c],
                new,
                wish: fitted[r][c],
                samples: evidence[r][c],
                logs: seen_in[r][c].iter().map(|s| s.0).collect::<BTreeSet<_>>().len(),
                events: seen_in[r][c].len(),
                limited_by,
                mirrored: false,
            });
        }
    }
    Ok(reasons)
}
