//! The review of the logs (RULES.md section 1): findings and what they block. No edits.

use std::collections::BTreeMap;
use std::ops::Range;

use tune_core::TableView;

use crate::data::{self, median, Frame, CYL};
use crate::tables;
use crate::timing;
use crate::types::*;

const RAISE: [Block; 3] = [Block::RaiseLoad, Block::RaiseWgdc, Block::AddTiming];
const ALL: [Block; 9] = [
    Block::Timing,
    Block::Fuel,
    Block::Wgdc,
    Block::RaiseLoad,
    Block::RaiseWgdc,
    Block::AddTiming,
    Block::TakeFuelOut,
    Block::FuelUnderLoad,
    Block::TakeFuelOutUnderLoad,
];
pub(crate) const CANNOT_SEE: &str = "cannot_see_danger";
/// What a log must show: from which load (and rpm) on, which channels, for the findings that block a raise.
const TO_SEE: [(f64, f64, &[&str]); 3] = [
    // knock_repeats, from the load and rpm where knock is judged
    (
        35.0,
        1000.0,
        &[
            "load_actual",
            "rpm",
            "accel_ped_pos",
            CYL[0],
            CYL[1],
            CYL[2],
            CYL[3],
            CYL[4],
            CYL[5],
        ],
    ),
    // over_boost: a target above 8 psi is far above this load
    (100.0, 0.0, &["boost", "boost_target"]),
    // rail, lean, cuts, overshoot
    (
        140.0,
        0.0,
        &["rail_pressure", "lambda_b1", "lambda_b2", "torque_actual", "load_req"],
    ),
];
/// The same for the findings that only stand against a fuel change.
const TO_SEE_FUEL: [(f64, f64, &[&str]); 2] = [
    (100.0, 0.0, &["stft_b1", "stft_b2"]),
    (140.0, 0.0, &["fuel_low_pressure"]),
];
const MAX_EVIDENCE: usize = 50;

pub(crate) fn review(input: &Input) -> Review {
    let (frames, uses) = data::frames(input);
    of(input, &frames, uses)
}

struct Reviewer<'f, 'a> {
    input: &'f Input<'a>,
    frames: &'f [Frame<'a>],
    findings: Vec<Finding>,
}

fn smallest(v: &[f64], r: &Range<usize>) -> f64 {
    v[r.clone()].iter().copied().fold(f64::INFINITY, f64::min)
}

fn largest(v: &[f64], r: &Range<usize>) -> f64 {
    v[r.clone()].iter().copied().fold(f64::NEG_INFINITY, f64::max)
}

/// The rows that pass, those less than 1 s apart as one event.
fn events(f: &Frame, pass: impl Fn(usize) -> bool) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    for i in (0..f.t.len()).filter(|&i| pass(i)) {
        match out.last_mut() {
            // time that jumps back starts a new event too
            Some(r) if (0.0..=1.0).contains(&(f.t[i] - f.t[r.end - 1])) => r.end = i + 1,
            _ => out.push(i..i + 1),
        }
    }
    out
}

fn evidence(f: &Frame, r: &Range<usize>, channels: &[&str], extra: &[(&str, f64)]) -> Evidence {
    // the state at the first row, plus the values that made the finding
    let mut values: BTreeMap<String, f64> = channels
        .iter()
        .filter_map(|c| Some((c.to_string(), f.get(c)?[r.start])))
        .chain(extra.iter().map(|(k, v)| (k.to_string(), *v)))
        .collect();
    values.retain(|_, v| v.is_finite());
    Evidence {
        source: f.source,
        log: f.name.clone(),
        t_start: f.t[r.start],
        t_end: f.t[r.end - 1],
        values,
    }
}

/// Full-throttle stretches in which boost is judged: pedal >= 95, rpm >= 4000, target > 8 psi, 1.5 s or more.
pub(crate) fn boost_pulls(f: &Frame) -> Vec<Range<usize>> {
    let (Some(p), Some(n), Some(t)) = (f.get("accel_ped_pos"), f.get("rpm"), f.get("boost_target")) else {
        return Vec::new();
    };
    f.runs(|i| p[i] >= 95.0 && n[i] >= 4000.0 && t[i] > 8.0)
        .into_iter()
        .filter(|r| r.len() >= 15)
        .collect()
}

/// Whether a boost reading can be believed: the stock sensor ends at 2.5 bar absolute.
pub(crate) fn sensor_ok(car: &CarProfile, f: &Frame, boost: f64, i: usize) -> bool {
    // not logged: the highest there is at sea level
    let ambient = f.get("amb_pressure").map_or(15.3, |a| a[i]);
    car.map_sensor == MapSensor::Bar35 || boost + ambient <= 2.3 * 14.503774
}

/// Median boost error of each pull at `rpm` and above.
pub(crate) fn pull_errors(car: &CarProfile, f: &Frame, least_rpm: f64) -> Vec<f64> {
    let (Some(b), Some(t), Some(n)) = (f.get("boost"), f.get("boost_target"), f.get("rpm")) else {
        return Vec::new();
    };
    boost_pulls(f)
        .into_iter()
        .filter_map(|r| {
            median(
                r.filter(|&i| n[i] >= least_rpm && sensor_ok(car, f, b[i], i))
                    .map(|i| b[i] - t[i])
                    .collect(),
            )
        })
        .collect()
}

/// How much the duty swings in each pull: sd of (after PID - its 1.1 s centred mean).
pub(crate) fn hunting(f: &Frame) -> Vec<f64> {
    let Some(duty) = f.get("wgdc_after_pid") else {
        return Vec::new();
    };
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
    boost_pulls(f)
        .into_iter()
        .filter_map(|r| {
            let off: Vec<f64> = r
                .clone()
                .filter_map(|i| {
                    let w = i.saturating_sub(5).max(r.start)..(i + 6).min(r.end);
                    (w.len() >= 9).then(|| duty[i] - mean(&duty[w]))
                })
                .filter(|v| !v.is_nan())
                .collect();
            if off.len() < 5 {
                return None;
            }
            let m = mean(&off);
            let sq: f64 = off.iter().map(|v| (v - m) * (v - m)).sum();
            Some((sq / (off.len() - 1) as f64).sqrt())
        })
        .collect()
}

fn gear_doubt(known: bool) -> &'static str {
    if known {
        ""
    } else {
        "; the gear was not logged there, so a gear change can't be ruled out"
    }
}

pub(crate) const HUNTING: f64 = 5.0;

/// The load no request may exceed on this car.
pub(crate) fn load_limit(car: &CarProfile) -> f64 {
    if car.turbo == Turbo::T17 && car.bottom_end == BottomEnd::Built {
        195.0
    } else {
        158.0
    }
}

pub(crate) fn of(input: &Input, frames: &[Frame], logs: Vec<LogUse>) -> Review {
    let slot = data::slot(input, frames);
    let pulls: usize = logs.iter().map(|l| l.pulls).sum();
    let mut r = Reviewer {
        input,
        frames,
        findings: Vec::new(),
    };
    r.sources(&logs);
    r.data(pulls);
    r.blind();
    r.rail();
    r.lean();
    r.cuts();
    r.knock(slot.as_ref().ok().copied().unwrap_or(0));
    r.boost();
    r.fuel_side();
    r.misfires();
    let mut findings = r.findings;
    findings.sort_by_key(|f| f.severity);
    let mut notes =
        vec!["No finding is not proof: a 10 Hz log cannot show a misfire of a single cylinder.".to_string()];
    if let Err(why) = &slot {
        notes.push(format!("Map slot: {why}."));
    }
    let limit = load_limit(input.car);
    let peak = |i: usize| {
        let t = tables::load_target(input.xdf, input.bin, i).ok()?;
        Some(t.cells.iter().flatten().copied().fold(f64::MIN, f64::max))
    };
    for i in 0..4 {
        if let Some(p) = peak(i).filter(|p| *p > limit) {
            notes.push(format!(
                "Map {} asks for load {p:.0}, above the limit of {limit:.0} for this car: it may only go down.",
                i + 1
            ));
        }
    }
    let collapses = findings
        .iter()
        .find(|f| f.id == "rail_collapse")
        .map_or(0, |f| f.events);
    if let (true, Some(p)) = (collapses >= 2, slot.as_ref().ok().and_then(|s| peak(*s))) {
        notes.push(format!(
            "The rail collapsed {collapses} times: a load target of {:.0} would leave room for the usual overshoot.",
            (p.min(limit) - 3.9).round()
        ));
    }
    Review {
        findings,
        logs,
        slot: slot.ok().map(|s| s as u8 + 1),
        pulls,
        notes,
    }
}

impl<'f, 'a> Reviewer<'f, 'a> {
    fn add(&mut self, id: &str, severity: Severity, what: String, mut seen: Vec<Evidence>, blocks: &[Block]) {
        let events = seen.len();
        seen.truncate(MAX_EVIDENCE);
        self.findings.push(Finding {
            id: id.into(),
            severity,
            what,
            evidence: seen,
            events,
            blocks: blocks.to_vec(),
        });
    }

    fn sources(&mut self, logs: &[LogUse]) {
        for (id, what) in [
            ("wrong_ecu", "logs from another (or an unnamed) ECU software"),
            ("unknown_bin", "logs nobody has tied to a revision"),
        ] {
            let of: Vec<&str> = logs
                .iter()
                .filter(|l| l.why.split(':').next() == Some(id))
                .map(|l| l.log.as_str())
                .collect();
            if !of.is_empty() {
                self.add(
                    id,
                    Severity::Stop,
                    format!("{what}: {}. Confirm or remove them", of.join(", ")),
                    Vec::new(),
                    &ALL,
                );
            }
        }
    }

    fn data(&mut self, pulls: usize) {
        for rule in crate::rules() {
            let block = match rule.id {
                "timing" => Block::Timing,
                "fuel" => Block::Fuel,
                "wgdc" => Block::Wgdc,
                _ => Block::RaiseLoad,
            };
            let missing: Vec<Vec<String>> = self.frames.iter().map(|f| f.missing(rule.channels)).collect();
            // the log that comes closest says what to add
            if let Some(least) = missing.iter().min_by_key(|m| m.len()).filter(|m| !m.is_empty()) {
                self.add(
                    "missing_channel",
                    Severity::Info,
                    format!("no log has all channels for \"{}\"; log {}", rule.id, least.join(", ")),
                    Vec::new(),
                    &[block],
                );
            }
        }
        if pulls < 3 {
            self.add(
                "too_little_data",
                Severity::Info,
                format!(
                    "{pulls} full-throttle pulls of 1.5 s or more above 3000 rpm; 3 are needed to judge boost or load"
                ),
                Vec::new(),
                &[Block::Wgdc, Block::RaiseLoad],
            );
        }
    }

    fn rail(&mut self) {
        let (mut collapse, mut low) = (Vec::new(), Vec::new());
        for f in self.frames {
            let (Some(rail), Some(load), Some(pedal), Some(rpm)) = (
                f.get("rail_pressure"),
                f.get("load_actual"),
                f.get("accel_ped_pos"),
                f.get("rpm"),
            ) else {
                continue;
            };
            let loaded = |i: usize| load[i] >= 140.0 && pedal[i] >= 50.0 && rpm[i] >= 2500.0;
            let show = |r: &Range<usize>| {
                evidence(
                    f,
                    r,
                    &["rpm", "load_actual", "load_req", "accel_ped_pos"],
                    &[("rail_pressure_min", smallest(rail, r))],
                )
            };
            collapse.extend(events(f, |i| loaded(i) && rail[i] < 1000.0).iter().map(show));
            low.extend(
                events(f, |i| loaded(i) && rail[i] < 1500.0)
                    .iter()
                    .filter(|r| smallest(rail, r) >= 1000.0)
                    .map(show),
            );
        }
        if !collapse.is_empty() {
            let severity = if collapse.len() >= 2 {
                Severity::Stop
            } else {
                Severity::Warn
            };
            self.add(
                "rail_collapse",
                severity,
                format!("rail pressure fell below 1000 psi under load {} times", collapse.len()),
                collapse,
                &[RAISE.as_slice(), &[Block::FuelUnderLoad]].concat(),
            );
        }
        if !low.is_empty() {
            self.add(
                "rail_low",
                Severity::Warn,
                format!("rail pressure fell to 1000 to 1500 psi under load {} times", low.len()),
                low,
                &[Block::RaiseLoad],
            );
        }
    }

    /// The lambda tables of the maps a log may have been driven in.
    fn lambda_tables(&self, f: &Frame) -> Vec<TableView> {
        let table = |s: &usize| tables::lambda(self.input.xdf, f.bin, *s).ok();
        f.maybe.iter().filter_map(table).collect()
    }

    /// What a log can't show, against the channels some findings need.
    fn unseen(&self, f: &Frame, needs: &[(f64, f64, &[&str])]) -> (Vec<String>, Option<usize>) {
        let (mut gaps, mut first) = (Vec::new(), None::<usize>);
        let load = f.get("load_actual");
        let rpm = f.get("rpm");
        // a value that is not known may be high
        let from = |c: Option<&[f64]>, i: usize, least: f64| c.is_none_or(|c| c[i].is_nan() || c[i] >= least);
        for (least, least_rpm, names) in needs {
            let rows: Vec<usize> = (0..f.t.len())
                .filter(|&i| from(load, i, *least) && from(rpm, i, *least_rpm))
                .collect();
            for name in *names {
                let real = |i: usize| match *name {
                    // below 8 is no reading; far above 30 is one: a bank that does not burn
                    "lambda_b1" => f.afr_raw[0].as_ref().is_some_and(|a| a[i] >= 8.0),
                    "lambda_b2" => f.afr_raw[1].as_ref().is_some_and(|a| a[i] >= 8.0),
                    _ => f.get(name).is_some_and(|c| !c[i].is_nan()),
                };
                let mut without = rows.iter().copied().filter(|&i| !real(i));
                let Some(start) = without.next() else { continue };
                let n = 1 + without.count();
                first = Some(first.map_or(start, |f| f.min(start)));
                gaps.push(if f.get(name).is_none() {
                    format!("no {name}")
                } else {
                    format!("{name} has no value in {n} of {} rows", rows.len())
                });
            }
        }
        (gaps, first)
    }

    /// Logs in which a danger would not show. What was not logged is never "no danger".
    fn blind(&mut self) {
        let mut found: Vec<(Vec<String>, Vec<Evidence>)> = vec![Default::default(); 2];
        for f in self.frames {
            let (mut raise, first) = self.unseen(f, &TO_SEE);
            let loaded = |i: usize| f.get("load_actual").is_some_and(|l| l[i] >= 140.0);
            let mut start = first;
            let (mut short, mut all) = (0, 0);
            for r in f.segments() {
                let rows = r.clone().filter(|&i| loaded(i)).count();
                all += rows;
                if f.t[r.end - 1] - f.t[r.start] < 0.45 {
                    short += rows;
                }
            }
            if 2 * short > all {
                raise.push("rows more than 0.25 s apart".into());
            }
            if all > 0 && self.lambda_tables(f).len() < f.maybe.len() {
                raise.push("no readable target lambda in its bin".into());
            }
            if !raise.is_empty() {
                start = start.or_else(|| (0..f.t.len()).find(|&i| loaded(i)));
            }
            let (fuel, fuel_start) = self.unseen(f, &TO_SEE_FUEL);
            for (k, (gaps, start)) in [(raise, start), (fuel, fuel_start)].into_iter().enumerate() {
                if !gaps.is_empty() {
                    let i = start.unwrap_or(0);
                    found[k].0.push(format!("{} ({})", f.name, gaps.join(", ")));
                    found[k].1.push(evidence(f, &(i..i + 1), &["rpm", "load_actual"], &[]));
                }
            }
        }
        let raise = [RAISE.as_slice(), &[Block::TakeFuelOutUnderLoad]].concat();
        let blocks = [raise, vec![Block::TakeFuelOutUnderLoad]];
        for ((logs, seen), blocks) in found.into_iter().zip(blocks) {
            if logs.is_empty() {
                continue;
            }
            let more = logs.len().saturating_sub(5);
            let list = logs[..logs.len() - more].join("; ");
            let more = if more > 0 {
                format!("; and {more} more logs")
            } else {
                String::new()
            };
            self.add(
                CANNOT_SEE,
                Severity::Warn,
                format!("can't see danger in {list}{more}: log these channels, or leave these logs out"),
                seen,
                &blocks,
            );
        }
        if let Some(d) = self.input.car.changed_on.as_ref().filter(|d| data::date(d).is_none()) {
            let what = format!("changed_on in the car profile is {d:?}, not a date like 2020-01-31");
            self.add("bad_change_date", Severity::Stop, what, Vec::new(), &ALL);
        }
    }

    fn cat_warning(&self) -> &'static str {
        if self.input.car.cats == Cats::No {
            ""
        } else {
            "; unburnt fuel can destroy the catalytic converter"
        }
    }

    fn lean(&mut self) {
        let mut seen = Vec::new();
        let mut gear_known = true;
        for f in self.frames {
            let (Some(load), Some(pedal), Some(rpm)) = (f.get("load_actual"), f.get("accel_ped_pos"), f.get("rpm"))
            else {
                continue;
            };
            let targets = self.lambda_tables(f);
            let ratio = |i: usize| {
                let leanest = f.afr_raw.iter().flatten().map(|b| b[i]).fold(f64::NAN, f64::max);
                // the richest target of the maps it may have been
                let target = targets.iter().map(|t| tables::lookup(t, load[i], rpm[i]));
                leanest / 14.7 / target.fold(f64::NAN, f64::min)
            };
            let lean = |i: usize| load[i] >= 140.0 && ratio(i) > 1.08 && f.held(pedal, i, 80.0) && !f.gear_change(i);
            for r in f.runs(lean).iter().filter(|r| r.len() >= 3) {
                gear_known &= r.clone().all(|i| f.gear_known(i));
                let worst = r.clone().map(ratio).fold(0.0, f64::max);
                seen.push(evidence(
                    f,
                    r,
                    &["rpm", "load_actual", "lambda_b1", "lambda_b2", "rail_pressure"],
                    &[("lambda_over_target_max", worst)],
                ));
            }
        }
        if !seen.is_empty() {
            let what = format!(
                "a bank ran more than 8 % leaner than its target under load {} times{}{}",
                seen.len(),
                self.cat_warning(),
                gear_doubt(gear_known)
            );
            self.add(
                "lean_at_load",
                Severity::Stop,
                what,
                seen,
                &[RAISE.as_slice(), &[Block::TakeFuelOut]].concat(),
            );
        }
    }

    /// The lowest rev limit of the forward gears; of both gearboxes when unknown.
    fn rev_limit(&self, f: &Frame) -> Option<f64> {
        let titles: &[&str] = match self.input.car.gearbox {
            Gearbox::Manual => &["Rev Limit by Gear Ceiling (MT)"],
            Gearbox::Automatic => &["Rev Limit by Gear Ceiling (AT)"],
            Gearbox::Unknown => &["Rev Limit by Gear Ceiling (MT)", "Rev Limit by Gear Ceiling (AT)"],
        };
        titles
            .iter()
            .filter_map(|t| tables::load(self.input.xdf, f.bin, t, (1, 9), tables::Axes::Any).ok())
            .filter_map(|t| {
                t.cells[0]
                    .get(1..7)
                    .map(|g| g.iter().copied().fold(f64::INFINITY, f64::min))
            })
            .reduce(f64::min)
            // a limit that low is no limiter: a cut there stays a cut
            .filter(|r| *r >= 6000.0)
    }

    fn cuts(&mut self) {
        let (mut cut, mut limiter) = (Vec::new(), Vec::new());
        let mut gear_known = true;
        for f in self.frames {
            let (Some(torque), Some(load), Some(pedal), Some(rpm)) = (
                f.get("torque_actual"),
                f.get("load_actual"),
                f.get("accel_ped_pos"),
                f.get("rpm"),
            ) else {
                continue;
            };
            let from = self.rev_limit(f).map_or(f64::INFINITY, |r| r - 250.0);
            for i in 0..f.t.len() {
                let Some(p) = f.before(i).filter(|&p| torque[p] > 0.0) else {
                    continue;
                };
                let fell = torque[i] < 0.75 * torque[p];
                if !(fell && load[i] >= 150.0) || !f.held(pedal, i, 95.0) || f.gear_change(i) {
                    continue;
                }
                let e = evidence(
                    f,
                    &(p..i + 1),
                    &["rpm", "load_actual"],
                    &[("torque_before", torque[p]), ("torque_after", torque[i])],
                );
                if rpm[i] >= from {
                    limiter.push(e);
                } else {
                    gear_known &= f.gear_known(i);
                    cut.push(e);
                }
            }
        }
        if !cut.is_empty() {
            self.add(
                "cylinder_cut",
                Severity::Stop,
                format!(
                    "torque fell by more than a quarter from one row to the next at full throttle {} times{}",
                    cut.len(),
                    gear_doubt(gear_known)
                ),
                cut,
                &[RAISE.as_slice(), &[Block::TakeFuelOut]].concat(),
            );
        }
        if !limiter.is_empty() {
            self.add(
                "rev_limiter",
                Severity::Info,
                format!("the rev limiter cut in {} times", limiter.len()),
                limiter,
                &[],
            );
        }
    }

    fn knock(&mut self, slot: usize) {
        let table = |s: usize| tables::timing(self.input.xdf, self.input.bin, s).ok();
        let Some(table) = table(slot).or_else(|| (0..4).find_map(table)) else {
            self.add(
                CANNOT_SEE,
                Severity::Warn,
                "can't see danger: no timing table of this bin can be read, so knock has no cells".into(),
                Vec::new(),
                &RAISE,
            );
            return;
        };
        // knock from before a change of parts or timing counts until 3 pulls after it can speak for the car
        let old: Vec<bool> = self.frames.iter().map(|f| timing::outdated(self.input, f)).collect();
        let dated = |f: &Frame| timing::after_change(self.input.car, f);
        let since = self.frames.iter().zip(&old).filter(|(f, old)| !**old && dated(f));
        let enough = since.map(|(f, _)| f.pulls().len()).sum::<usize>() >= 3;
        let counting = self.frames.iter().zip(&old).filter(|(_, old)| !**old || !enough);
        let cells = timing::knock(counting.map(|(f, _)| f), &table);
        let waiting = !enough && old.contains(&true);
        let (mut repeats, mut single) = (Vec::new(), Vec::new());
        let mut severe = false;
        for (&(row, col), k) in &cells {
            let (rpm, load) = (table.y.values[row], table.x.values[col]);
            let show = |o: &timing::Onset| Evidence {
                source: o.source,
                log: o.log.clone(),
                t_start: o.t,
                t_end: o.t,
                values: BTreeMap::from([
                    ("rpm_cell".to_string(), rpm),
                    ("load_cell".to_string(), load),
                    ("correction".to_string(), o.worst),
                    ("mean_correction".to_string(), k.mean()),
                    ("onsets".to_string(), k.onsets.len() as f64),
                    ("rows".to_string(), k.rows as f64),
                ]),
            };
            if let Some(mean) = k.repeats_somewhere() {
                severe |= load >= 151.0 && mean <= -3.0;
                repeats.extend(k.onsets.first().map(show));
            } else {
                single.extend(k.onsets.iter().filter(|o| o.worst <= -4.0).map(show));
            }
        }
        if !repeats.is_empty() {
            let severity = if severe { Severity::Stop } else { Severity::Warn };
            let until = if waiting {
                " (logs from before the last change of parts or timing count until there are 3 pulls after it)"
            } else {
                ""
            };
            let what = format!("knock repeats in {} cells of the timing table{until}", repeats.len());
            self.add("knock_repeats", severity, what, repeats, &RAISE);
        }
        if !single.is_empty() {
            let what = format!("{} knock events of 4 deg or more that did not repeat", single.len());
            self.add("knock_single", Severity::Info, what, single, &[]);
        }
    }

    fn boost(&mut self) {
        let (mut over, mut overshoot) = (Vec::new(), Vec::new());
        let mut too_high = false;
        // per log, the worst counts: a good drive does not cancel a bad one
        let (mut short, mut swing, mut swings) = (0.0f64, 0.0f64, 0);
        for f in self.frames {
            short = short.min(median(pull_errors(self.input.car, f, 4500.0)).unwrap_or(0.0));
            let sd = hunting(f);
            swings += sd.len();
            swing = swing.max(median(sd).unwrap_or(0.0));
            if let (Some(b), Some(t)) = (f.get("boost"), f.get("boost_target")) {
                for r in f.runs(|i| b[i] - t[i] > 1.5 && t[i] > 8.0) {
                    if f.seconds(&r) >= 0.48 {
                        let peak = largest(b, &r);
                        too_high |= peak > 24.0;
                        over.push(evidence(
                            f,
                            &r,
                            &["rpm", "load_actual", "boost_target"],
                            &[("boost_max", peak)],
                        ));
                    }
                }
            }
            if let (Some(l), Some(q)) = (f.get("load_actual"), f.get("load_req")) {
                for r in f.pulls() {
                    let most = r.clone().map(|i| l[i] - q[i]).fold(f64::NEG_INFINITY, f64::max);
                    if most > 3.0 {
                        overshoot.push(evidence(
                            f,
                            &r,
                            &["rpm", "load_req"],
                            &[("overshoot", most), ("load_max", largest(l, &r))],
                        ));
                    }
                }
            }
        }
        if !over.is_empty() {
            let severity = if too_high { Severity::Stop } else { Severity::Warn };
            let what = format!("boost stayed more than 1.5 psi over its target {} times", over.len());
            self.add(
                "over_boost",
                severity,
                what,
                over,
                &[Block::RaiseWgdc, Block::RaiseLoad],
            );
        }
        if short < -1.5 {
            let what = format!("above 4500 rpm boost is {:.1} psi short of its target", -short);
            self.add("under_boost", Severity::Info, what, Vec::new(), &[Block::RaiseLoad]);
        }
        if !overshoot.is_empty() {
            let what = format!(
                "load went more than 3 points over the request in {} pulls",
                overshoot.len()
            );
            self.add(
                "load_overshoot",
                Severity::Warn,
                what,
                overshoot,
                &[Block::RaiseLoad, Block::RaiseWgdc],
            );
        }
        if swings >= 3 && swing >= HUNTING {
            let what = format!("the wastegate duty swings by {swing:.1} points (sd) in the pulls");
            self.add("wgdc_hunting", Severity::Warn, what, Vec::new(), &[Block::Wgdc]);
        }
    }

    fn fuel_side(&mut self) {
        let mut low = Vec::new();
        let mut apart: Option<f64> = None;
        for f in self.frames {
            let Some(load) = f.get("load_actual") else { continue };
            if let Some(p) = f.get("fuel_low_pressure") {
                low.extend(events(f, |i| p[i] < 50.0 && load[i] >= 140.0).iter().map(|r| {
                    evidence(
                        f,
                        r,
                        &["rpm", "load_actual"],
                        &[("fuel_low_pressure_min", smallest(p, r))],
                    )
                }));
            }
            if let (Some(a), Some(b)) = (f.get("stft_b1"), f.get("stft_b2")) {
                let off: Vec<f64> = (0..f.t.len())
                    .filter(|&i| load[i] >= 100.0 && !(a[i] == 0.0 && b[i] == 0.0))
                    .map(|i| a[i] - b[i])
                    .filter(|d| !d.is_nan())
                    .collect();
                if off.len() >= 10 {
                    apart = apart
                        .into_iter()
                        .chain(median(off))
                        .max_by(|x, y| x.abs().total_cmp(&y.abs()));
                }
            }
        }
        if !low.is_empty() {
            let severity = if self.input.car.lpfp == Part::Upgraded {
                Severity::Warn
            } else {
                Severity::Stop
            };
            let what = format!("the low-pressure side fell below 50 psi under load {} times", low.len());
            self.add("low_side_pressure", severity, what, low, &[Block::Fuel]);
        }
        if let Some(m) = apart.filter(|m| m.abs() > 6.0) {
            let what = format!("bank 1 is trimmed {m:+.1} % against bank 2: look for a leak, an injector or a sensor");
            self.add("banks_differ", Severity::Warn, what, Vec::new(), &[Block::Fuel]);
        }
    }

    fn misfires(&mut self) {
        let mut seen = Vec::new();
        for f in self.frames {
            let Some(m) = f.get("misfires") else { continue };
            let rises = |i: usize| f.before(i).is_some_and(|p| m[i] > m[p]);
            seen.extend(
                events(f, rises)
                    .iter()
                    .map(|r| evidence(f, r, &["rpm", "load_actual"], &[("misfires", largest(m, r))])),
            );
        }
        if !seen.is_empty() {
            let what = format!("the ECU counted misfires {} times{}", seen.len(), self.cat_warning());
            self.add("misfires", Severity::Warn, what, seen, &RAISE);
        }
    }
}
