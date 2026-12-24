//! Rule 2 (RULES.md section 2): move Fuel Scalar so that the short-term trims go toward zero.

use std::collections::{BTreeMap, BTreeSet};

use tune_core::TableView;

use crate::context::Context;
use crate::data::Frame;
use crate::tables;
use crate::types::*;

const MIN_WEIGHT: f64 = 10.0;
const MIN_LOGS: usize = 2;
/// A log counts for a cell when one of its samples has at least this share in it.
const LOG_WEIGHT: f64 = 0.25;
/// Trims smaller than this are left alone, percent.
const DEAD_BAND: f64 = 2.0;
const STEP: f64 = 5.0;
const STEP_DOWN_LOADED: f64 = 3.0;
const LOADED: f64 = 145.0;
const LOW: f64 = 0.85;
const HIGH: f64 = 1.50;

/// The trims that fell on one cell.
#[derive(Default, Clone)]
pub(crate) struct Trim {
    pub weight: f64,
    sum: f64,
    logs: BTreeSet<usize>,
}

impl Trim {
    pub fn mean(&self) -> f64 {
        self.sum / self.weight
    }
}

/// The trims per cell (row, column) of the scalar table, from rows where the trim is the whole error; and
/// how many rows that were.
pub(crate) fn trims<'f>(
    frames: impl IntoIterator<Item = &'f Frame<'f>>,
    scalar: &TableView,
    lambda: &TableView,
    input: &Input,
) -> Trims {
    let mut out = Trims::default();
    for f in frames {
        let Ok(rail_target) = tables::rail_target(input.xdf, f.bin) else {
            continue;
        };
        out.add(f, scalar, lambda, &rail_target);
    }
    out
}

#[derive(Default)]
pub(crate) struct Trims {
    pub cells: BTreeMap<(usize, usize), Trim>,
    pub rows: usize,
}

impl Trims {
    fn add(&mut self, f: &Frame, scalar: &TableView, lambda: &TableView, rail_target: &TableView) {
        let names = [
            "rpm",
            "load_actual",
            "stft_b1",
            "stft_b2",
            "lambda_b1",
            "lambda_b2",
            "rail_pressure",
        ];
        let v: Vec<&[f64]> = names.iter().filter_map(|n| f.get(n)).collect();
        let [rpm, load, s1, s2, l1, l2, rail] = v[..] else {
            return;
        };
        let first_load = scalar.x.values.first().copied().unwrap_or(f64::INFINITY);
        // optional channels: a missing one passes, a missing value does not
        let at_least = |name: &str, i: usize, least: f64| f.get(name).is_none_or(|c| c[i] >= least);
        let moved = |c: &[f64], r: std::ops::Range<usize>| -> f64 {
            let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
            for v in &c[r] {
                if v.is_nan() {
                    return f64::INFINITY;
                }
                low = low.min(*v);
                high = high.max(*v);
            }
            high - low
        };
        for i in 0..f.t.len() {
            let running = (1500.0..=6900.0).contains(&rpm[i]) && load[i] >= first_load;
            let trimming = !(s1[i] == 0.0 && s2[i] == 0.0) && (s1[i] - s2[i]).abs() <= 6.0;
            if !running || !trimming || !at_least("fuel_low_pressure", i, 50.0) || !at_least("coolant", i, 80.0) {
                continue;
            }
            let rail_ok = rail[i] >= 0.75 * tables::lookup(rail_target, rpm[i], load[i]);
            let reached = (l1[i] + l2[i]) / 2.0 / 14.7 / tables::lookup(lambda, load[i], rpm[i]) - 1.0;
            // NaN (a bank out of range) fails the comparison
            let on_target = reached.abs() <= 0.04;
            let steady = f
                .full_trail(i, 1.0)
                .is_some_and(|r| moved(load, r.clone()) <= 10.0 && moved(rpm, r) <= 400.0);
            if !rail_ok || !on_target || !steady {
                continue;
            }
            self.rows += 1;
            let z = (s1[i] + s2[i]) / 2.0;
            for (row, col, w) in tables::corners(scalar, load[i], rpm[i]) {
                if w <= 0.0 {
                    continue;
                }
                let c = self.cells.entry((row, col)).or_default();
                c.weight += w;
                c.sum += w * z;
                if w > LOG_WEIGHT {
                    c.logs.insert(f.source);
                }
            }
        }
    }
}

pub(crate) fn run(ctx: &mut Context) -> Outcome {
    let held = ctx.stopped_by(Block::Fuel);
    match (propose(ctx), held) {
        (Err(why), None) => ctx.refuse(why),
        (Err(_), Some(why)) => ctx.refuse(why),
        (Ok(reasons), Some(why)) => ctx.hold(why, reasons),
        (Ok(reasons), None) => ctx.answer(reasons, "the fuel trims ask for nothing that may be done"),
    }
}

fn propose(ctx: &mut Context) -> Result<Vec<CellReason>, String> {
    ctx.gate(true)?;
    let input = ctx.input;
    if input.car.injectors == Injectors::Other {
        return Err("the numbers of this rule hold for the stock injectors only".into());
    }
    let slot = ctx.slot()?;
    let scalar = tables::scalar(input.xdf, input.bin, slot)?;
    let lambda = tables::lambda(input.xdf, input.bin, slot)?;
    tables::rail_target(input.xdf, input.bin)?;
    ctx.pool(|f, s| {
        let one = tables::scalar(input.xdf, f.bin, s).is_ok_and(|t| tables::same(&t, &scalar, 0.0));
        one && tables::lambda(input.xdf, f.bin, s).is_ok_and(|t| tables::same(&t, &lambda, 0.0))
    });
    if ctx.frames.is_empty() {
        return Err("no log ran on these fuel tables with the channels this rule needs".into());
    }
    if ctx
        .frames
        .iter()
        .any(|f| f.get("ltft_b1").is_some() || f.get("ltft_b2").is_some())
    {
        ctx.notes
            .push("long-term trims are logged but not used: how they act on this ECU is unproven".into());
    }
    let mut copies = Vec::new();
    for i in (0..4).filter(|i| *i != slot) {
        if let Ok(t) = tables::scalar(input.xdf, input.bin, i) {
            if tables::same(&t, &scalar, 0.01) {
                copies.push(t);
            }
        }
    }
    let trims = trims(&ctx.frames, &scalar, &lambda, input);
    ctx.notes
        .push(format!("{} steady rows from {} logs", trims.rows, ctx.frames.len()));
    let (under_load, less_fuel) = (ctx.stopped_by(Block::FuelUnderLoad), ctx.stopped_by(Block::TakeFuelOut));
    let less_under_load = ctx.stopped_by(Block::TakeFuelOutUnderLoad);
    let mut reasons = Vec::new();
    for (&(row, col), c) in &trims.cells {
        let mean = c.mean();
        if c.weight < MIN_WEIGHT || c.logs.len() < MIN_LOGS || mean.abs() < DEAD_BAND {
            continue;
        }
        let load = scalar.x.values[col];
        let down = if load >= LOADED { STEP_DOWN_LOADED } else { STEP };
        let mut percent = mean.clamp(-down, STEP);
        let mut cut =
            (percent != mean).then(|| format!("at most {} % per revision here", if mean < 0.0 { down } else { STEP }));
        if let Some(why) = under_load.as_ref().filter(|_| load >= LOADED) {
            (percent, cut) = (0.0, Some(why.clone()));
        } else if let Some(why) = less_fuel.as_ref().filter(|_| mean < 0.0) {
            (percent, cut) = (0.0, Some(why.clone()));
        } else if let Some(why) = less_under_load.as_ref().filter(|_| mean < 0.0 && load >= LOADED) {
            (percent, cut) = (0.0, Some(why.clone()));
        }
        for (i, t) in std::iter::once(&scalar).chain(&copies).enumerate() {
            if i > 0 && percent == 0.0 {
                break;
            }
            let old = t.cells[row][col];
            let mut limited_by = cut.clone();
            let mut new = old * (1.0 + percent / 100.0);
            // a value outside the range may come back, not go further
            let edge = if new > old { HIGH.max(old) } else { LOW.min(old) };
            if (new > old && new > edge) || (new < old && new < edge) {
                new = edge;
                limited_by = Some(format!("the scalar stays between {LOW} and {HIGH}"));
            }
            if new != old {
                let fits = |v: f64| {
                    let p = (v / old - 1.0) * 100.0;
                    p <= STEP && p >= -down && (v <= HIGH || v < old) && (v >= LOW || v > old)
                };
                new = ctx.storable((&t.id, row, col), old, new, fits);
            }
            reasons.push(CellReason {
                table: t.id.clone(),
                title: t.title.clone(),
                row,
                col,
                x: load,
                y: t.y.values[row],
                old,
                new,
                wish: old * (1.0 + mean / 100.0),
                samples: c.weight,
                logs: c.logs.len(),
                events: 0,
                limited_by,
                mirrored: i > 0,
            });
        }
    }
    Ok(reasons)
}
