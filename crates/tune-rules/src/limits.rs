//! The hard limits (RULES.md section 6), checked on stored values whatever made the edit.
//!
//! On purpose this file repeats titles and numbers that the rules also have: a mistake in a rule's own
//! clamping must not pass here as well. Don't factor them together.

use std::collections::{BTreeMap, BTreeSet};

use tune_core::{apply, read_table, Bin, CellEdit, TableDef, TableView, Xdf};

use crate::types::*;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Kind {
    Scalar,
    Wgdc,
    Timing,
    Load,
}

/// Every table that may be written, by exact title, with its rows and columns. Nothing else ever.
const ALLOWED: &[(&str, Kind, usize, usize)] = &[
    ("Fuel Scalar", Kind::Scalar, 16, 16),
    ("Fuel Scalar (Map 2)", Kind::Scalar, 16, 16),
    ("Fuel Scalar (Map 3)", Kind::Scalar, 16, 16),
    ("Fuel Scalar (Map 4)", Kind::Scalar, 16, 16),
    ("WGDC (Base)", Kind::Wgdc, 20, 16),
    ("Timing (Main)", Kind::Timing, 20, 16),
    ("Timing (Map 2)", Kind::Timing, 20, 16),
    ("Timing (Map 3)", Kind::Timing, 20, 16),
    ("Timing (Map 4)", Kind::Timing, 20, 16),
    ("Load Target per Gear", Kind::Load, 6, 16),
    ("Load Target per Gear (Map 2)", Kind::Load, 6, 16),
    ("Load Target per Gear (Map 3)", Kind::Load, 6, 16),
    ("Load Target per Gear (Map 4)", Kind::Load, 6, 16),
];

/// Slack for the last digit of a computed value.
const EPS: f64 = 1e-6;
/// Slack for monotony and steps of the duty table (the running table holds steps of 6.001).
const STEP_SLACK: f64 = 0.01;

struct Check<'a, 'b> {
    input: &'a Input<'b>,
    review: Review,
    out: Vec<Violation>,
}

/// One changed cell.
struct Cell<'t> {
    table: &'t TableView,
    row: usize,
    col: usize,
    x: f64,
    y: f64,
    old: f64,
    new: f64,
}

fn plain(limit: &str, table: &str, title: &str, what: String) -> Violation {
    Violation {
        limit: limit.into(),
        table: table.into(),
        title: title.into(),
        row: None,
        col: None,
        value: None,
        what,
    }
}

fn at(e: &CellEdit, limit: &str, title: &str, what: String) -> Violation {
    Violation {
        row: Some(e.row),
        col: Some(e.col),
        value: Some(e.value).filter(|v| v.is_finite()),
        ..plain(limit, &e.table, title, what)
    }
}

/// The table of an edit, when it may be written at all.
fn allowed<'x>(xdf: &'x Xdf, e: &CellEdit) -> Result<(&'x TableDef, Kind), Box<Violation>> {
    let def = xdf
        .find(&e.table)
        .map_err(|why| Box::new(at(e, "unknown_table", "", why.to_string())))?;
    let refuse = |limit: &str, what: String| Err(Box::new(at(e, limit, &def.title, what)));
    let Some((_, kind, rows, cols)) = ALLOWED.iter().find(|a| a.0 == def.title) else {
        return refuse(
            "not_allowed_table",
            format!("\"{}\" is not a table the rules may write", def.title),
        );
    };
    if xdf.tables().iter().filter(|t| t.title == def.title).count() != 1 {
        return refuse(
            "ambiguous_table",
            format!("the XDF has more than one \"{}\"", def.title),
        );
    }
    if (def.rows, def.cols) != (*rows, *cols) {
        return refuse(
            "wrong_shape",
            format!("\"{}\" is {} x {}, not {rows} x {cols}", def.title, def.rows, def.cols),
        );
    }
    if e.row >= *rows || e.col >= *cols {
        return refuse("no_such_cell", format!("\"{}\" has no such cell", def.title));
    }
    if !e.value.is_finite() {
        return refuse("not_a_number", "the value is not a number".into());
    }
    Ok((def, *kind))
}

pub(crate) fn check_limits(input: &Input, edits: &[CellEdit]) -> Vec<Violation> {
    if edits.is_empty() {
        return Vec::new();
    }
    let mut bad = Vec::new();
    let mut kinds = BTreeSet::new();
    for e in edits {
        match allowed(input.xdf, e) {
            Ok((_, kind)) => {
                kinds.insert(kind);
            }
            Err(v) => bad.push(*v),
        }
    }
    if !bad.is_empty() {
        return bad;
    }
    let new = match apply(input.xdf, input.bin, edits) {
        Ok(done) => done.bin,
        Err(all) => {
            for e in edits {
                if let Err(why) = apply(input.xdf, input.bin, std::slice::from_ref(e)) {
                    bad.push(at(e, "cannot_store", "", why.to_string()));
                }
            }
            if bad.is_empty() {
                bad.push(plain("cannot_store", "", "", all.to_string()));
            }
            return bad;
        }
    };
    let mut check = Check {
        input,
        review: crate::review(input),
        out: Vec::new(),
    };
    check.revision(&new, kinds, edits);
    check.out
}

impl Check<'_, '_> {
    /// Compares the whole result with the last approved revision, not only the edited cells.
    fn revision(&mut self, new: &Bin, mut kinds: BTreeSet<Kind>, edits: &[CellEdit]) {
        let input = self.input;
        let approved = input.approved.unwrap_or(input.bin);
        let mut changed: Vec<CellEdit> = Vec::new();
        for (title, kind, ..) in ALLOWED {
            let mut defs = input.xdf.tables().iter().filter(|t| t.title == *title);
            let (Some(def), None) = (defs.next(), defs.next()) else {
                continue;
            };
            let edited = edits.iter().any(|e| e.table == def.id || e.table == *title);
            let (old, now) = match (read_table(def, approved), read_table(def, new)) {
                (Ok(a), Ok(b)) => (a, b),
                (Err(e), _) | (_, Err(e)) => {
                    // a table the edits don't touch may be unreadable; the byte comparison below covers it
                    if edited {
                        self.out.push(plain("unreadable", &def.id, title, e.to_string()));
                    }
                    continue;
                }
            };
            let cells = cells(&old, &now);
            changed.extend(cells.iter().map(|c| CellEdit {
                table: def.id.clone(),
                row: c.row,
                col: c.col,
                value: c.new,
            }));
            if cells.is_empty() {
                continue;
            }
            kinds.insert(*kind);
            if let Some(why) = bad_axes(*kind, &now) {
                self.out.push(plain("axis", &def.id, title, why));
                continue;
            }
            for c in &cells {
                match kind {
                    Kind::Scalar => self.scalar(c),
                    Kind::Wgdc => self.wgdc(c),
                    Kind::Timing => self.timing(c),
                    Kind::Load => self.load(c),
                }
            }
            match kind {
                Kind::Wgdc => self.wgdc_shape(&old, &now),
                Kind::Load => self.load_shape(&old, &now),
                _ => {}
            }
        }
        if kinds.len() > 1 {
            self.out.push(plain(
                "one_rule",
                "",
                "",
                format!("a revision changes one kind of table only, this one changes {kinds:?}"),
            ));
        }
        let explained = apply(input.xdf, approved, &changed).is_ok_and(|a| a.bin.bytes() == new.bytes());
        if !explained {
            self.out.push(plain(
                "other_changes",
                "",
                "",
                "the bin differs from the last approved revision in more than the tables the rules may write".into(),
            ));
        }
        self.review_blocks();
    }

    fn say(&mut self, c: &Cell, limit: &str, what: String) {
        self.out.push(Violation {
            limit: limit.into(),
            table: c.table.id.clone(),
            title: c.table.title.clone(),
            row: Some(c.row),
            col: Some(c.col),
            value: Some(c.new),
            what,
        });
    }

    /// Outside the range is allowed only for a cell that was outside and moves toward it.
    fn absolute(&mut self, c: &Cell, low: f64, high: f64) {
        let above = c.new > high + EPS && c.new > c.old - EPS;
        let below = c.new < low - EPS && c.new < c.old + EPS;
        if above || below {
            self.say(c, "absolute", format!("{:.4} is outside {low} to {high}", c.new));
        }
    }

    /// Records that a cell needs something no finding blocks; one violation per finding and cell.
    fn blocked(&mut self, c: &Cell, what: Block) {
        let findings: Vec<String> = self.review.blocking(what).iter().map(|f| f.id.clone()).collect();
        for id in findings {
            self.say(c, "blocked", format!("the finding {id} stands against it"));
        }
    }

    /// More boost, more load or less fuel without a single usable log is a guess.
    fn needs_logs(&mut self, c: &Cell) {
        if !self.review.logs.iter().any(|l| l.used) {
            self.say(c, "no_evidence", "no usable log supports this change".into());
        }
    }

    fn scalar(&mut self, c: &Cell) {
        self.absolute(c, 0.85, 1.50);
        let percent = (c.new / c.old - 1.0) * 100.0;
        let down = if c.x >= 145.0 { -3.0 } else { -5.0 };
        // written so that NaN (old = 0) also counts as a violation
        if !(percent <= 5.0 + 1e-4 && percent >= down - 1e-4) {
            self.say(
                c,
                "step",
                format!("{percent:+.2} % is more than {down} to +5 % in one revision"),
            );
        }
        self.blocked(c, Block::Fuel);
        if c.x >= 145.0 {
            self.blocked(c, Block::FuelUnderLoad);
        }
        if c.new < c.old {
            self.blocked(c, Block::TakeFuelOut);
            if c.x >= 145.0 {
                self.blocked(c, Block::TakeFuelOutUnderLoad);
            }
            self.needs_logs(c);
        }
        let car = self.input.car;
        if car.injectors == Injectors::Other || matches!(car.fuel, Fuel::EthanolBlend | Fuel::Other) {
            self.say(
                c,
                "profile",
                "the fuel numbers hold for stock injectors and petrol only".into(),
            );
        }
    }

    fn wgdc(&mut self, c: &Cell) {
        self.absolute(c, 0.0, 54.0);
        let step = c.new - c.old;
        if step.abs() > 3.0 + STEP_SLACK {
            self.say(c, "step", format!("{step:+.2} points is more than 3 in one revision"));
        }
        self.blocked(c, Block::Wgdc);
        if step > 0.0 {
            if self.input.car.turbo != Turbo::T17 {
                self.say(
                    c,
                    "profile",
                    "with these (or unknown) turbos the duty may only go down".into(),
                );
            }
            self.blocked(c, Block::RaiseWgdc);
            self.needs_logs(c);
        }
    }

    fn wgdc_shape(&mut self, old: &TableView, new: &TableView) {
        let (rows, cols) = (new.cells.len(), new.x.values.len());
        for (r, c) in (0..rows).flat_map(|r| (0..cols).map(move |c| (r, c))) {
            for (r2, c2) in [(r + 1, c), (r, c + 1)] {
                if r2 >= rows || c2 >= cols {
                    continue;
                }
                let before = old.cells[r2][c2] - old.cells[r][c];
                let after = new.cells[r2][c2] - new.cells[r][c];
                if (after - before).abs() < EPS {
                    continue;
                }
                let cell = Cell {
                    table: new,
                    row: r2,
                    col: c2,
                    x: new.x.values[c2],
                    y: new.y.values[r2],
                    old: old.cells[r2][c2],
                    new: new.cells[r2][c2],
                };
                if after < -STEP_SLACK && after < before {
                    self.say(
                        &cell,
                        "monotony",
                        format!("the duty would fall by {:.2} from the cell before it", -after),
                    );
                }
                if after > before.max(6.0) + STEP_SLACK {
                    self.say(
                        &cell,
                        "neighbour_step",
                        format!("a step of {after:.2} points from the cell before it"),
                    );
                }
            }
        }
    }

    fn timing(&mut self, c: &Cell) {
        let step = c.new - c.old;
        if step > EPS {
            self.say(c, "never_up", "timing is never added".into());
        }
        let most = if c.x >= 174.0 { 1.5 } else { 2.0 };
        if -step > most + EPS {
            self.say(
                c,
                "step",
                format!("{:.1} deg is more than {most} in one revision", -step),
            );
        }
        if c.x >= 151.0 && c.y >= 3000.0 && c.new < -EPS {
            self.say(c, "absolute", format!("{:.1} deg is below 0 under load", c.new));
        }
        let earlier: f64 = self
            .input
            .timing_taken
            .iter()
            .filter(|t| (t.table == c.table.id || t.table == c.table.title) && (t.row, t.col) == (c.row, c.col))
            .map(|t| {
                if t.value.is_finite() {
                    t.value.abs()
                } else {
                    f64::INFINITY
                }
            })
            .sum();
        if earlier - step > 4.0 + EPS {
            self.say(
                c,
                "total",
                format!("{:.1} deg in all; after 4 deg timing is not the cause", earlier - step),
            );
        }
        self.blocked(c, Block::Timing);
        if matches!(self.input.car.fuel, Fuel::EthanolBlend | Fuel::Other) {
            self.say(c, "profile", "the timing numbers hold for petrol only".into());
        }
    }

    fn load(&mut self, c: &Cell) {
        let car = self.input.car;
        let proven = car.turbo == Turbo::T17 && car.bottom_end == BottomEnd::Built;
        self.absolute(c, 100.0, if proven { 195.0 } else { 158.0 });
        let step = c.new - c.old;
        if step > 2.0 + EPS {
            self.say(c, "step", format!("{step:+.2} is more than +2 in one revision"));
        }
        if step > 0.0 {
            if car.map_sensor != MapSensor::Bar35 {
                self.say(
                    c,
                    "profile",
                    "no more load with the stock (or an unknown) boost sensor".into(),
                );
            }
            if matches!(car.fuel, Fuel::EthanolBlend | Fuel::Other) {
                self.say(c, "profile", "the load limits hold for petrol only".into());
            }
            self.blocked(c, Block::RaiseLoad);
            self.needs_logs(c);
        }
    }

    fn load_shape(&mut self, old: &TableView, new: &TableView) {
        let peak = |t: &TableView| t.cells.iter().flatten().copied().fold(f64::MIN, f64::max);
        // the same shape at another height has proportionally larger steps
        let scale = (peak(new) / peak(old)).max(1.0);
        let cols = new.x.values.len();
        for c in 0..cols {
            let factor = |r: usize| new.cells[r][c] / old.cells[r][c];
            for r in 0..new.cells.len() {
                let cell = Cell {
                    table: new,
                    row: r,
                    col: c,
                    x: new.x.values[c],
                    y: r as f64,
                    old: old.cells[r][c],
                    new: new.cells[r][c],
                };
                // compared in load, against rounding of both cells; a cell held at 100 is not an outlier
                let off = (factor(r) - factor(0)).abs() * cell.old;
                let held = |r: usize| (new.cells[r][c] - 100.0).abs() < 0.02;
                if (off.is_nan() || off > 0.03) && !held(r) && !held(0) {
                    self.say(&cell, "gears_alike", "all gears of a column must change alike".into());
                }
                if c > 0 {
                    let before = (old.cells[r][c] - old.cells[r][c - 1]).abs();
                    let after = (cell.new - new.cells[r][c - 1]).abs();
                    if after > before * scale + 0.03 {
                        self.say(
                            &cell,
                            "neighbour_step",
                            format!("the step to the column before grows from {before:.2} to {after:.2}"),
                        );
                    }
                }
            }
        }
    }

    /// Many cells of one table blocked by one finding are one violation, on the first cell.
    fn review_blocks(&mut self) {
        let mut seen: BTreeMap<(String, String, String), usize> = BTreeMap::new();
        let mut kept: Vec<Violation> = Vec::new();
        for v in std::mem::take(&mut self.out) {
            let same_for_all = ["blocked", "profile", "no_evidence"].contains(&v.limit.as_str());
            let key = (v.limit.clone(), v.table.clone(), v.what.clone());
            if same_for_all {
                if let Some(count) = seen.get_mut(&key) {
                    *count += 1;
                    continue;
                }
                seen.insert(key, 1);
            }
            kept.push(v);
        }
        for v in &mut kept {
            let key = (v.limit.clone(), v.table.clone(), v.what.clone());
            if let Some(n) = seen.get(&key).filter(|n| **n > 1) {
                v.what = format!("{} ({n} cells)", v.what);
            }
        }
        self.out = kept;
    }
}

fn cells<'t>(old: &TableView, new: &'t TableView) -> Vec<Cell<'t>> {
    let mut out = Vec::new();
    for (row, (a, b)) in old.cells.iter().zip(&new.cells).enumerate() {
        for (col, (old, new_value)) in a.iter().zip(b).enumerate() {
            // NaN differs from everything, so an unreadable cell is looked at, not skipped
            if old != new_value {
                out.push(Cell {
                    table: new,
                    row,
                    col,
                    x: new.x.values.get(col).copied().unwrap_or(f64::NAN),
                    y: new.y.values.get(row).copied().unwrap_or(f64::NAN),
                    old: *old,
                    new: *new_value,
                });
            }
        }
    }
    out
}

/// The per-load and per-rpm limits only mean something on the axes they were written for.
fn bad_axes(kind: Kind, t: &TableView) -> Option<String> {
    let rising = |v: &[f64]| v.windows(2).all(|w| w[1] > w[0]);
    let last = |v: &[f64]| v.last().copied().unwrap_or(f64::NAN);
    let (x, y) = (&t.x.values, &t.y.values);
    let ok = match kind {
        Kind::Scalar | Kind::Timing => {
            rising(x) && rising(y) && (100.0..=400.0).contains(&last(x)) && (5000.0..=10_000.0).contains(&last(y))
        }
        Kind::Wgdc => rising(x) && rising(y) && (100.0..=1000.0).contains(&last(x)) && (1.5..=5.0).contains(&last(y)),
        Kind::Load => rising(x) && (5000.0..=10_000.0).contains(&last(x)),
    };
    (!ok).then(|| format!("the axes of \"{}\" are not the ones the limits are made for", t.title))
}
