//! Rule 4 (RULES.md section 4): take timing out where knock repeats. It never adds any.

use std::collections::{BTreeMap, BTreeSet};

use tune_core::{Bin, CellEdit, TableView, Xdf};

use crate::context::Context;
use crate::data::{date, Frame, CYL};
use crate::tables;
use crate::types::*;

const MIN_RPM: f64 = 1000.0;
const MIN_LOAD: f64 = 35.0;
const MIN_ROWS: usize = 15;
const MIN_SHARE: f64 = 0.15;
const MAX_MEAN: f64 = -0.6;
const MIN_ONSETS: usize = 3;
const MIN_LOGS: usize = 2;
const ONSET: f64 = -1.0;
const ONSET_APART_S: f64 = 2.0;
/// Most degrees out of one cell over all revisions.
const TOTAL: f64 = 4.0;

/// One drop of a cylinder's correction.
pub(crate) struct Onset {
    pub source: usize,
    pub log: String,
    pub t: f64,
    pub worst: f64,
}

/// The knock numbers of one cell.
#[derive(Default)]
pub(crate) struct Knock {
    pub rows: usize,
    retarded: usize,
    sum: f64,
    pub onsets: Vec<Onset>,
    logs: BTreeSet<usize>,
    by_cylinder: [usize; 6],
    /// The same numbers per log.
    parts: BTreeMap<usize, Part>,
}

#[derive(Default, Clone, Copy)]
struct Part {
    rows: usize,
    retarded: usize,
    sum: f64,
    onsets: usize,
}

impl Part {
    fn mean(&self) -> f64 {
        self.sum / self.rows.max(1) as f64
    }
    fn share(&self) -> f64 {
        self.retarded as f64 / self.rows.max(1) as f64
    }
}

impl Knock {
    pub fn mean(&self) -> f64 {
        self.sum / self.rows.max(1) as f64
    }

    pub fn share(&self) -> f64 {
        self.retarded as f64 / self.rows.max(1) as f64
    }

    pub fn logs(&self) -> usize {
        self.logs.len()
    }

    /// The rule on rows.
    pub fn often(&self) -> bool {
        self.rows >= MIN_ROWS && self.share() >= MIN_SHARE && self.mean() <= MAX_MEAN
    }

    pub fn repeats(&self) -> bool {
        self.often() && self.onsets.len() >= MIN_ONSETS && self.logs() >= MIN_LOGS
    }

    /// The mean correction when knock repeats in all logs together or in the worst of them: healthy driving
    /// in the same cell must not dilute it.
    pub fn repeats_somewhere(&self) -> Option<f64> {
        let mut parts: Vec<Part> = self.parts.values().copied().collect();
        let mut worst: Option<f64> = None;
        for by in [Part::mean as fn(&Part) -> f64, |p: &Part| -p.share()] {
            parts.sort_by(|a, b| by(a).total_cmp(&by(b)));
            let (mut all, mut logs) = (Part::default(), 0);
            for p in &parts {
                all.rows += p.rows;
                all.retarded += p.retarded;
                all.sum += p.sum;
                all.onsets += p.onsets;
                logs += usize::from(p.onsets > 0);
                let often = all.rows >= MIN_ROWS && all.share() >= MIN_SHARE && all.mean() <= MAX_MEAN;
                if often && all.onsets >= MIN_ONSETS && logs >= MIN_LOGS {
                    worst = Some(worst.map_or(all.mean(), |w| w.min(all.mean())));
                }
            }
        }
        worst
    }
}

/// Logs before the last hardware change say nothing about the car as it is; nor do logs without a date.
pub(crate) fn after_change(car: &CarProfile, f: &Frame) -> bool {
    match &car.changed_on {
        None => true,
        Some(changed) => match (date(changed), &f.date) {
            (Some(c), Some(d)) => *d >= c,
            _ => false,
        },
    }
}

/// Map `i` of bin `a` and map `j` of bin `b` hold the same timing.
pub(crate) fn same_table(xdf: &Xdf, (a, i): (&Bin, usize), (b, j): (&Bin, usize)) -> bool {
    match (tables::timing(xdf, a, i), tables::timing(xdf, b, j)) {
        (Ok(a), Ok(b)) => tables::same(&a, &b, 0.0),
        _ => false,
    }
}

/// Surely from before the last hardware change, or on timing that was changed since: its knock may be cured.
pub(crate) fn outdated(input: &Input, f: &Frame) -> bool {
    let earlier = match (input.car.changed_on.as_deref().and_then(date), &f.date) {
        (Some(changed), Some(d)) => *d < changed,
        _ => false,
    };
    earlier || !f.in_every_map(|s| same_table(input.xdf, (f.bin, s), (input.bin, s)))
}

/// Knock per cell (row, column) of the table; a log without rpm, load or any correction adds nothing.
pub(crate) fn knock<'f>(frames: impl Iterator<Item = &'f Frame<'f>>, t: &TableView) -> BTreeMap<(usize, usize), Knock> {
    let mut out: BTreeMap<(usize, usize), Knock> = BTreeMap::new();
    for f in frames {
        let (Ok(rpm), Ok(load)) = (f.need("rpm"), f.need("load_actual")) else {
            continue;
        };
        let pedal = f.get("accel_ped_pos");
        let cyl: Vec<&[f64]> = CYL.iter().filter_map(|c| f.get(c)).collect();
        let mut last: BTreeMap<(usize, usize), f64> = BTreeMap::new();
        for i in 0..f.t.len() {
            let worst = cyl.iter().map(|c| c[i]).fold(0.0, f64::min);
            let known = cyl.iter().any(|c| !c[i].is_nan());
            // a comparison with NaN is false: such a row is skipped
            let running = rpm[i] >= MIN_RPM && load[i] >= MIN_LOAD;
            if !running || !known || pedal.is_some_and(|p| f.lift(p, i)) {
                continue;
            }
            let at = (
                tables::nearest(&t.y.values, rpm[i]),
                tables::nearest(&t.x.values, load[i]),
            );
            let k = out.entry(at).or_default();
            k.rows += 1;
            k.sum += worst;
            k.retarded += usize::from(worst <= -1.0);
            let part = k.parts.entry(f.source).or_default();
            part.rows += 1;
            part.sum += worst;
            part.retarded += usize::from(worst <= -1.0);
            let Some(p) = f.before(i) else { continue };
            // after an unknown value the whole correction counts as the drop
            let was = |c: &[f64]| if c[p].is_nan() { 0.0 } else { c[p] };
            let dropped: Vec<usize> = (0..cyl.len())
                .filter(|&c| cyl[c][i] - was(cyl[c]) <= ONSET + 1e-9)
                .collect();
            if dropped.is_empty() {
                continue;
            }
            if last.insert(at, f.t[i]).is_none_or(|t| f.t[i] - t > ONSET_APART_S) {
                k.logs.insert(f.source);
                part.onsets += 1;
                dropped.iter().for_each(|&c| k.by_cylinder[c] += 1);
                k.onsets.push(Onset {
                    source: f.source,
                    log: f.name.clone(),
                    t: f.t[i],
                    worst,
                });
            }
        }
    }
    out
}

fn taken(list: &[CellEdit], t: &TableView, row: usize, col: usize) -> f64 {
    list.iter()
        .filter(|e| (e.table == t.id || e.table == t.title) && (e.row, e.col) == (row, col))
        .map(|e| if e.value.is_finite() { e.value.abs() } else { TOTAL })
        .sum()
}

/// Half degrees, never more than asked.
fn half_down(v: f64) -> f64 {
    ((v + 1e-9) * 2.0).floor() / 2.0
}

pub(crate) fn run(ctx: &mut Context) -> Outcome {
    match propose(ctx) {
        Ok(o) => o,
        Err(why) => ctx.refuse(why),
    }
}

fn propose(ctx: &mut Context) -> Result<Outcome, String> {
    ctx.gate(true)?;
    if let Some(why) = ctx.stopped_by(Block::Timing) {
        return Err(why);
    }
    let input = ctx.input;
    if input.car.changed_on.as_deref().is_some_and(|d| date(d).is_none()) {
        return Err("changed_on in the car profile is not a date like 2020-01-31".into());
    }
    let slot = ctx.slot()?;
    let table = tables::timing(input.xdf, input.bin, slot)?;
    for f in &ctx.frames {
        if !after_change(input.car, f) {
            ctx.notes.push(match f.date {
                Some(_) => format!("{} is not used: it is from before the last hardware change", f.name),
                None => format!(
                    "{} is not used: its date is not known, so it may be from before the last hardware change",
                    f.name
                ),
            });
        }
    }
    ctx.frames.retain(|f| after_change(input.car, f));
    ctx.pool(|f, s| same_table(input.xdf, (f.bin, s), (input.bin, slot)));
    if ctx.frames.is_empty() {
        return Err("no log ran on this timing table with all six corrections logged".into());
    }
    let mut others = Vec::new();
    for i in (0..4).filter(|i| *i != slot) {
        // a map that is missing or unreadable is simply not a copy
        if let Ok(t) = tables::timing(input.xdf, input.bin, i) {
            if tables::same(&t, &table, 0.0) {
                others.push(t);
            }
        }
    }
    let cells = knock(ctx.frames.iter(), &table);
    let mut reasons = Vec::new();
    let mut by_cylinder = [0usize; 6];
    for (&(row, col), k) in cells.iter().filter(|(_, k)| k.often()) {
        let (load, rpm, old) = (table.x.values[col], table.y.values[row], table.cells[row][col]);
        let mean = k.mean();
        let wish = if mean > -1.0 {
            1.0
        } else if mean > -1.5 {
            1.5
        } else {
            2.0
        };
        let mut pull: f64 = wish;
        let mut cut: Option<String> = None;
        let mut limit = |most: f64, why: &str| {
            if most < pull {
                pull = half_down(most.max(0.0));
                cut = Some(why.into());
            }
        };
        if !k.repeats() {
            limit(
                0.0,
                &format!(
                    "does not repeat: {} onsets in {} logs, {MIN_ONSETS} in {MIN_LOGS} are needed",
                    k.onsets.len(),
                    k.logs()
                ),
            );
        } else {
            for (c, n) in k.by_cylinder.iter().enumerate() {
                by_cylinder[c] += n;
            }
            if load >= 174.0 {
                limit(1.5, "at most 1.5 deg per revision at this load");
            }
            if load >= 151.0 && rpm >= 3000.0 {
                limit(old, "timing under load stays at 0 deg or more");
            }
            let before = std::iter::once(&table)
                .chain(&others)
                .map(|t| taken(input.timing_taken, t, row, col))
                .fold(0.0, f64::max);
            limit(
                TOTAL - before,
                "4 deg are out already: timing is not the cause; check plugs, coil, fuel, intake temperature",
            );
        }
        for (i, t) in std::iter::once(&table).chain(&others).enumerate() {
            if i > 0 && pull == 0.0 {
                break;
            }
            reasons.push(CellReason {
                table: t.id.clone(),
                title: t.title.clone(),
                row,
                col,
                x: load,
                y: rpm,
                old: t.cells[row][col],
                new: t.cells[row][col] - pull,
                wish: t.cells[row][col] - wish,
                samples: k.rows as f64,
                logs: k.logs(),
                events: k.onsets.len(),
                limited_by: cut.clone(),
                mirrored: i > 0,
            });
        }
    }
    let all: usize = by_cylinder.iter().sum();
    if let Some((c, n)) = by_cylinder.iter().enumerate().max_by_key(|(_, n)| **n) {
        if *n as f64 > 0.6 * all as f64 {
            ctx.notes.push(format!(
                "cylinder {} has {n} of {all} onsets: a table acts on all six; check its plug, coil and injector first",
                c + 1
            ));
        }
    }
    Ok(ctx.answer(reasons, "no cell shows knock that repeats, so timing stays"))
}
