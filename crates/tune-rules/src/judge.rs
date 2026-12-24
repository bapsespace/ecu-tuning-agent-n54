//! How the last change turned out (RULES.md section 7).

use std::collections::BTreeMap;

use tune_core::{CellEdit, TableView};

use crate::data::{self, median, Frame};
use crate::fuel;
use crate::review::{self, CANNOT_SEE, HUNTING};
use crate::tables;
use crate::timing;
use crate::types::*;

/// A changed table: before and after, and which cells differ.
struct Change {
    old: TableView,
    new: TableView,
    cells: Vec<(usize, usize)>,
}

struct Measured {
    measure: &'static str,
    before: Option<f64>,
    after: Option<f64>,
    /// `Err` says what is missing.
    result: Result<Judgement, String>,
    notes: Vec<String>,
}

/// Only the logs that ran on the bin being judged.
fn own<'a>(input: &Input<'a>) -> Vec<LogSource<'a>> {
    input
        .sources
        .iter()
        .filter(|s| s.bin.is_some_and(|b| b.bytes() == input.bin.bytes()))
        .copied()
        .collect()
}

/// The tables the rules write that differ, by rule.
fn changes(before: &Input, after: &Input) -> BTreeMap<u8, (&'static RuleInfo, Vec<Change>)> {
    let mut out: BTreeMap<u8, (&'static RuleInfo, Vec<Change>)> = BTreeMap::new();
    for rule in crate::rules() {
        for title in rule.tables {
            let read = |i: &Input| {
                let def = i.xdf.tables().iter().find(|t| t.title == *title)?;
                tune_core::read_table(def, i.bin).ok()
            };
            let (Some(old), Some(new)) = (read(before), read(after)) else {
                continue;
            };
            let cells: Vec<(usize, usize)> = (0..old.cells.len().min(new.cells.len()))
                .flat_map(|r| (0..old.cells[r].len().min(new.cells[r].len())).map(move |c| (r, c)))
                .filter(|&(r, c)| old.cells[r][c] != new.cells[r][c])
                .collect();
            if !cells.is_empty() {
                let entry = out.entry(rule.order).or_insert_with(|| (rule, Vec::new()));
                entry.1.push(Change { old, new, cells });
            }
        }
    }
    out
}

/// Median of a channel at full throttle; over the whole drive when there was none.
fn weather(frames: &[Frame], channel: &str) -> Option<f64> {
    let rows = |least: f64| -> Vec<f64> {
        frames
            .iter()
            .filter_map(|f| f.get(channel).zip(f.get("accel_ped_pos")))
            .flat_map(|(v, p)| v.iter().zip(p).filter(|(_, p)| **p >= least).map(|(v, _)| *v))
            .collect()
    };
    median(rows(95.0)).or_else(|| median(rows(f64::NEG_INFINITY)))
}

/// Why the two drives cannot be compared, if so.
fn weather_differs(before: &[Frame], after: &[Frame]) -> Option<String> {
    for (channel, name, unit, most) in [
        ("iat", "intake temperature", "C", 10.0),
        ("amb_pressure", "ambient pressure", "psi", 0.5),
    ] {
        match (weather(before, channel), weather(after, channel)) {
            (Some(a), Some(b)) if (a - b).abs() <= most => {}
            (Some(a), Some(b)) => return Some(format!("{name} was {a:.1} {unit} before and {b:.1} {unit} after")),
            _ => return Some(format!("{name} is not logged in both drives")),
        }
    }
    None
}

pub(crate) fn judge(before: &Input, after: &Input) -> Verdict {
    let (logs_a, logs_b) = (own(before), own(after));
    let before = &Input {
        sources: &logs_a,
        ..before.clone()
    };
    let after = &Input {
        sources: &logs_b,
        ..after.clone()
    };
    let (frames_a, uses_a) = data::frames(before);
    let (frames_b, uses_b) = data::frames(after);
    let review_a = review::of(before, &frames_a, uses_a);
    let review_b = review::of(after, &frames_b, uses_b);
    let new_stops: Vec<Finding> = review_b
        .findings
        .iter()
        .filter(|f| {
            f.severity == Severity::Stop && !["wrong_ecu", "unknown_bin", "bad_change_date"].contains(&f.id.as_str())
        })
        .filter(|f| {
            !review_a
                .findings
                .iter()
                .any(|g| g.id == f.id && g.severity == Severity::Stop)
        })
        .cloned()
        .collect();

    let changed = changes(before, after);
    let single = if changed.len() == 1 {
        changed.values().next()
    } else {
        None
    };
    let mut verdict = Verdict {
        result: Judgement::TooLittleData,
        rule: single.map(|(r, _)| r.id.to_string()),
        measure: String::new(),
        before: None,
        after: None,
        what: String::new(),
        new_stops,
        revert: Vec::new(),
        notes: Vec::new(),
    };
    if before.bin.bytes() == after.bin.bytes() {
        verdict.result = Judgement::NotComparable;
        verdict.what = "both are the same bin: there is no change to judge".into();
        return verdict;
    }
    if frames_a.is_empty() || frames_b.is_empty() {
        let which = if frames_b.is_empty() { "new" } else { "previous" };
        verdict.what = format!("no usable log of the {which} revision");
        return verdict;
    }
    let slots = (data::slot(before, &frames_a), data::slot(after, &frames_b));
    let measured = match (&slots, single) {
        ((Ok(a), Ok(b)), _) if a != b => Err((
            Judgement::NotComparable,
            format!("the drives used different maps ({} and {})", a + 1, b + 1),
        )),
        (_, None) if changed.len() > 1 => Err((
            Judgement::NotComparable,
            "more than one kind of table changed, so no measure can be tied to one of them".into(),
        )),
        ((Err(why), _) | (_, Err(why)), Some((rule, _))) if ["timing", "fuel"].contains(&rule.id) => {
            Err((Judgement::TooLittleData, why.clone()))
        }
        ((slot, _), Some((rule, list))) => {
            let slot = slot.as_ref().copied().unwrap_or(0);
            Ok(match rule.id {
                "timing" => timing_measure(before, after, &frames_a, &frames_b, slot, list),
                "fuel" => fuel_measure(before, after, &frames_a, &frames_b, slot, list),
                "wgdc" => boost_measure(before.car, &frames_a, &frames_b),
                _ => load_measure(&frames_a, &frames_b, &review_a, &review_b, list),
            })
        }
        // something no rule writes: boost is the best general measure
        (_, None) => Ok(boost_measure(before.car, &frames_a, &frames_b)),
    };
    match measured {
        Err((result, why)) => {
            verdict.result = result;
            verdict.what = why;
        }
        Ok(m) => {
            verdict.measure = m.measure.into();
            verdict.before = m.before;
            verdict.after = m.after;
            verdict.notes.extend(m.notes);
            match m.result {
                Ok(j) => {
                    verdict.result = j;
                    verdict.what = match j {
                        Judgement::Better => "the change helped".into(),
                        Judgement::Worse => "the change hurt: go back first".into(),
                        _ => "no clear effect: do not repeat the same step a third time".into(),
                    };
                }
                Err(why) => verdict.what = why,
            }
            if let Some(why) = weather_differs(&frames_a, &frames_b) {
                if verdict.result != Judgement::TooLittleData {
                    verdict.result = Judgement::NotComparable;
                    verdict.what = format!("the drives cannot be compared: {why}");
                }
            }
        }
    }
    if let Some(f) = review_b.findings.iter().find(|f| f.id == CANNOT_SEE) {
        verdict.notes.push(f.what.clone());
    }
    if !verdict.new_stops.is_empty() {
        let ids: Vec<&str> = verdict.new_stops.iter().map(|f| f.id.as_str()).collect();
        verdict.result = Judgement::Worse;
        verdict.what = format!("new since this change: {}. Go back first", ids.join(", "));
    }
    if verdict.result == Judgement::Worse {
        revert(&mut verdict, after, single.map(|(_, list)| list.as_slice()));
    }
    verdict
}

/// The old values, when they may be put back as a normal proposal.
fn revert(verdict: &mut Verdict, after: &Input, list: Option<&[Change]>) {
    let Some(list) = list else {
        verdict
            .notes
            .push("the change is not one a rule makes: go back by using the previous bin".into());
        return;
    };
    let edits: Vec<CellEdit> = list
        .iter()
        .flat_map(|t| {
            t.cells.iter().map(|&(row, col)| CellEdit {
                table: t.new.id.clone(),
                row,
                col,
                value: t.old.cells[row][col],
            })
        })
        .collect();
    let input = Input {
        approved: None,
        ..after.clone()
    };
    match crate::check_limits(&input, &edits).first() {
        None => verdict.revert = edits,
        Some(v) => verdict.notes.push(format!(
            "the old values cannot be proposed ({}: {}); a person can go back to the previous bin",
            v.limit, v.what
        )),
    }
}

fn compare(before: f64, after: f64, better: f64, worse: f64) -> Judgement {
    // both are "smaller is better"
    if before - after >= better - 1e-9 {
        Judgement::Better
    } else if after - before >= worse - 1e-9 {
        Judgement::Worse
    } else {
        Judgement::Unchanged
    }
}

fn mean(v: &[f64]) -> Option<f64> {
    (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64)
}

/// Means over the changed cells that have enough data in both drives.
fn cell_means(
    changed: &[(usize, usize)],
    value: impl Fn(bool, (usize, usize)) -> Option<f64>,
) -> (Option<f64>, Option<f64>, Result<(), String>) {
    let both: Vec<(f64, f64)> = changed
        .iter()
        .filter_map(|c| value(false, *c).zip(value(true, *c)))
        .collect();
    let (a, b): (Vec<f64>, Vec<f64>) = both.iter().copied().unzip();
    let enough = if 2 * both.len() >= changed.len() && !both.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "only {} of the {} changed cells were driven enough in both drives",
            both.len(),
            changed.len()
        ))
    };
    (mean(&a), mean(&b), enough)
}

fn cells_of<'c>(list: &'c [Change], title: &str) -> &'c [(usize, usize)] {
    list.iter()
        .find(|c| c.new.title == title)
        .map_or(&[], |c| c.cells.as_slice())
}

fn missing(measure: &'static str, why: String) -> Measured {
    Measured {
        measure,
        before: None,
        after: None,
        result: Err(why),
        notes: Vec::new(),
    }
}

fn timing_measure(before: &Input, after: &Input, a: &[Frame], b: &[Frame], slot: usize, list: &[Change]) -> Measured {
    let measure = "mean knock correction in the changed cells, deg";
    let grid = match tables::timing(after.xdf, after.bin, slot) {
        Ok(t) => t,
        Err(why) => return missing(measure, why),
    };
    let own = |i: &Input, f: &Frame| {
        timing::after_change(before.car, f) && f.in_every_map(|s| timing::same_table(i.xdf, (f.bin, s), (i.bin, slot)))
    };
    let ka = timing::knock(a.iter().filter(|f| own(before, f)), &grid);
    let kb = timing::knock(b.iter().filter(|f| own(after, f)), &grid);
    let cells = cells_of(list, tables::TIMING[slot]);
    let (x, y, enough) = cell_means(cells, |after, c| {
        let k = if after { &kb } else { &ka }.get(&c)?;
        (k.rows >= 15).then(|| k.mean())
    });
    let onsets = |k: &BTreeMap<(usize, usize), timing::Knock>| -> f64 {
        let (n, rows) = cells
            .iter()
            .filter_map(|c| k.get(c))
            .fold((0, 0), |s, k| (s.0 + k.onsets.len(), s.1 + k.rows));
        100.0 * n as f64 / rows.max(1) as f64
    };
    Measured {
        measure,
        before: x,
        after: y,
        result: match (x, y, enough) {
            (_, _, Err(why)) => Err(why),
            // less retard is better
            (Some(x), Some(y), _) => Ok(compare(-x, -y, 0.3, 0.3)),
            _ => Err("no data in the changed cells".into()),
        },
        notes: vec![format!(
            "knock onsets per 100 rows there: {:.1} before, {:.1} after",
            onsets(&ka),
            onsets(&kb)
        )],
    }
}

fn fuel_measure(before: &Input, after: &Input, a: &[Frame], b: &[Frame], slot: usize, list: &[Change]) -> Measured {
    let measure = "mean size of the short-term trim in the changed cells, %";
    let trims = |i: &Input, f: &[Frame]| {
        let scalar = tables::scalar(i.xdf, i.bin, slot)?;
        let lambda = tables::lambda(i.xdf, i.bin, slot)?;
        // only drives on this map's tables, as in the rule
        let own = f.iter().filter(|f| {
            f.in_every_map(|s| {
                tables::scalar(i.xdf, f.bin, s).is_ok_and(|t| tables::same(&t, &scalar, 0.0))
                    && tables::lambda(i.xdf, f.bin, s).is_ok_and(|t| tables::same(&t, &lambda, 0.0))
            })
        });
        Ok::<_, String>(fuel::trims(own, &scalar, &lambda, i))
    };
    let (ta, tb) = match (trims(before, a), trims(after, b)) {
        (Ok(x), Ok(y)) => (x, y),
        (Err(why), _) | (_, Err(why)) => return missing(measure, why),
    };
    let (x, y, enough) = cell_means(cells_of(list, tables::SCALAR[slot]), |after, c| {
        let t = if after { &tb } else { &ta }.cells.get(&c)?;
        (t.weight >= 10.0).then(|| t.mean().abs())
    });
    Measured {
        measure,
        before: x,
        after: y,
        result: match (x, y, enough) {
            (_, _, Err(why)) => Err(why),
            (Some(x), Some(y), _) => Ok(compare(x, y, 1.0, 1.0)),
            _ => Err("no data in the changed cells".into()),
        },
        notes: Vec::new(),
    }
}

fn boost_measure(car: &CarProfile, a: &[Frame], b: &[Frame]) -> Measured {
    let errors = |f: &[Frame]| -> Vec<f64> { f.iter().flat_map(|f| review::pull_errors(car, f, 4000.0)).collect() };
    let swing = |f: &[Frame]| median(f.iter().flat_map(review::hunting).collect());
    let (ea, eb) = (errors(a), errors(b));
    let counts = (ea.len(), eb.len());
    let (x, y) = (median(ea), median(eb));
    let hunts = swing(b).is_some_and(|s| s >= HUNTING) && !swing(a).is_some_and(|s| s >= HUNTING);
    let result = match (x, y) {
        (Some(x), Some(y)) if counts.0.min(counts.1) >= 3 => Ok(if hunts {
            Judgement::Worse
        } else {
            compare(x.abs(), y.abs(), 0.3, 0.5)
        }),
        _ => Err(format!(
            "{} pulls before and {} after; 3 of each are needed",
            counts.0, counts.1
        )),
    };
    let mut notes = vec![format!("{} pulls before, {} after", counts.0, counts.1)];
    if hunts {
        notes.push("the wastegate duty now swings".into());
    }
    Measured {
        measure: "median boost error of the full-throttle pulls, psi",
        before: x,
        after: y,
        result,
        notes,
    }
}

fn load_measure(a: &[Frame], b: &[Frame], ra: &Review, rb: &Review, list: &[Change]) -> Measured {
    let peak = |t: &TableView| t.cells.iter().flatten().copied().fold(f64::MIN, f64::max);
    let up = list.iter().any(|c| peak(&c.new) > peak(&c.old));
    let count = |r: &Review| {
        r.findings
            .iter()
            .find(|f| f.id == "rail_collapse")
            .map_or(0, |f| f.events) as f64
    };
    let enough = ra.pulls >= 3 && rb.pulls >= 3;
    let short = format!("{} pulls before and {} after; 3 of each are needed", ra.pulls, rb.pulls);
    if !up {
        let per = |r: &Review| (r.pulls > 0).then(|| count(r) / r.pulls as f64);
        let (x, y) = (per(ra), per(rb));
        let result = match (x, y) {
            (Some(x), Some(y)) if enough => Ok(compare(x, y, 1e-6, 1e-6)),
            _ => Err(short),
        };
        return Measured {
            measure: "rail pressure collapses per full-throttle pull",
            before: x,
            after: y,
            result,
            notes: Vec::new(),
        };
    }
    let lowest = |frames: &[Frame]| {
        median(
            frames
                .iter()
                .filter_map(|f| Some((f, f.get("rail_pressure")?)))
                .flat_map(|(f, rail)| {
                    f.pulls()
                        .into_iter()
                        .map(|r| rail[r].iter().copied().fold(f64::INFINITY, f64::min))
                        .collect::<Vec<_>>()
                })
                .collect(),
        )
    };
    let against: Vec<&str> = rb
        .blocking(Block::RaiseLoad)
        .iter()
        .map(|f| f.id.as_str())
        .filter(|id| !["missing_channel", "too_little_data", CANNOT_SEE].contains(id))
        .collect();
    Measured {
        measure: "lowest rail pressure of a pull (median), psi",
        before: lowest(a),
        after: lowest(b),
        result: match (enough, against.is_empty()) {
            (false, _) => Err(short),
            (true, true) if rb.findings.iter().any(|f| f.id == CANNOT_SEE) => {
                Err("the new logs can't show whether the car ran safely: see cannot_see_danger".into())
            }
            (true, true) => Ok(Judgement::Better),
            (true, false) => Ok(Judgement::Worse),
        },
        notes: if against.is_empty() {
            Vec::new()
        } else {
            vec![format!("findings against more load: {}", against.join(", "))]
        },
    }
}
