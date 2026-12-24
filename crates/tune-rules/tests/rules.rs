//! The four rules on made-up logs: what they propose, what they refuse, and the mirrored maps.

mod common;

use common::*;
use tune_core::{Bin, CellEdit, Xdf};
use tune_logs::Log;
use tune_rules::*;

struct Car {
    xdf: Xdf,
    bin: Bin,
    car: CarProfile,
}

fn made_up() -> Car {
    let (xdf, bin) = car_files();
    Car { xdf, bin, car: car() }
}

impl Car {
    fn run(&self, rule: &str, logs: &[Log]) -> Outcome {
        self.run_with(rule, logs, |_| {})
    }

    /// Runs a rule twice (same bytes) and checks its edits against the limits.
    fn run_with<'a>(&'a self, rule: &str, logs: &'a [Log], change: impl Fn(&mut Input<'a>)) -> Outcome {
        // leaked, so that `change` can borrow from the caller; it is a test
        let sources: Vec<_> = logs.iter().map(|l| source(l, &self.bin)).collect();
        let mut i = input(&self.xdf, &self.bin, sources.leak(), &self.car);
        change(&mut i);
        let o = run(rule, &i).unwrap();
        let bad = check_limits(&i, &o.edits);
        assert!(bad.is_empty(), "{bad:#?}");
        let again = serde_json::to_string(&run(rule, &i).unwrap()).unwrap();
        assert_eq!(serde_json::to_string(&o).unwrap(), again);
        assert_eq!(o.status == Status::Proposal, !o.edits.is_empty());
        o
    }
}

fn old(t: &str, row: usize, col: usize) -> f64 {
    let (xdf, bin) = car_files();
    table(&xdf, &bin, t).cells[row][col]
}

/// (title, row, col, new) of every edit.
fn edits(c: &Car, o: &Outcome) -> Vec<(String, usize, usize, f64)> {
    o.edits
        .iter()
        .map(|e| (c.xdf.find(&e.table).unwrap().title.clone(), e.row, e.col, e.value))
        .collect()
}

// ---- timing ----

/// `events` knocks of `deg` at 4000 rpm / load 108, each held for 1 s of a 4 s stay (3 s apart from the next).
fn knock(name: &str, events: usize, deg: f64) -> Log {
    knock_at(name, events, deg, 4000.0, 108.0)
}

fn knock_at(name: &str, events: usize, deg: f64, rpm: f64, load: f64) -> Log {
    let mut rows = pulls(3, |_, _, _| {});
    for _ in 0..events {
        for i in 0..40 {
            let mut r = Row {
                rpm,
                load,
                load_req: load,
                pedal: 50.0,
                ..cruise()
            };
            if (10..20).contains(&i) {
                r.cyl[i % 2] = deg;
                r.cyl[2] = deg;
            }
            rows.push(r);
        }
    }
    log(name, &rows)
}

const MAIN: &str = "Timing (Main)";

#[test]
fn timing_comes_out_where_knock_repeats_in_every_equal_map() {
    let c = made_up();
    // a quarter of the rows at -3: mean -0.75
    let o = c.run("timing", &[knock("a", 2, -3.0), knock("b", 1, -3.0)]);
    let v = old(MAIN, 11, 10);
    let want: Vec<_> = ["Timing (Map 2)", "Timing (Main)", "Timing (Map 3)"]
        .iter()
        .map(|t| (t.to_string(), 11, 10, v - 1.0))
        .collect();
    assert_eq!(edits(&c, &o), want); // map 4 has its own timing
    let r = &o.reasons[0];
    assert_eq!((r.samples, r.events, r.logs, r.mirrored), (120.0, 3, 2, false));
    assert!(o.reasons[1].mirrored);
}

#[test]
fn timing_needs_three_onsets_in_two_logs() {
    let c = made_up();
    for logs in [
        vec![knock("a", 3, -3.0)],                      // one log
        vec![knock("a", 1, -3.0), knock("b", 1, -3.0)], // two onsets
        vec![knock("a", 3, -2.0), knock("b", 3, -2.0)], // mean -0.5
        vec![
            knock_at("a", 3, -3.0, 4000.0, 34.0),
            knock_at("b", 3, -3.0, 4000.0, 34.0),
        ], // light load
        vec![
            knock_at("a", 3, -3.0, 990.0, 108.0),
            knock_at("b", 3, -3.0, 990.0, 108.0),
        ],
    ] {
        let o = c.run("timing", &logs);
        assert_eq!(o.status, Status::NoChange, "{o:#?}");
    }
}

#[test]
fn timing_step_floor_and_total() {
    let mut c = made_up();
    let hard = |rpm, load| [knock_at("a", 2, -9.0, rpm, load), knock_at("b", 2, -9.0, rpm, load)]; // mean -2.25
    let pulled = |c: &Car, o: &Outcome| {
        let id = &c.xdf.find("Timing (Map 2)").unwrap().id;
        let r = o
            .reasons
            .iter()
            .find(|r| &r.table == id && r.wish == r.old - 2.0)
            .unwrap();
        (r.old - r.new, r.limited_by.clone())
    };
    let o = c.run("timing", &hard(4000.0, 108.0));
    assert_eq!(pulled(&c, &o), (2.0, None));
    let o = c.run("timing", &hard(4000.0, 174.0));
    assert_eq!(pulled(&c, &o).0, 1.5);
    // 3 deg are out: 1 is left, in the mirrored maps as well, although only one of them lists it
    let taken = [edit("Timing (Main)", 11, 10, 3.0)];
    let o = c.run_with("timing", &hard(4000.0, 108.0), |i| i.timing_taken = &taken);
    assert_eq!(pulled(&c, &o).0, 1.0);
    assert_eq!(o.edits.len(), 3);
    let taken = [edit("Timing (Map 2)", 11, 10, 4.0)];
    let o = c.run_with("timing", &hard(4000.0, 108.0), |i| i.timing_taken = &taken);
    assert_eq!(o.status, Status::NoChange);
    assert!(pulled(&c, &o).1.unwrap().contains("not the cause"));
    // 0.5 deg is left above the floor under load
    let low: Vec<CellEdit> = [MAIN, "Timing (Map 2)", "Timing (Map 3)"]
        .iter()
        .map(|t| edit(t, 11, 12, 0.5))
        .collect();
    c.bin = changed(&c.xdf, &c.bin, &low);
    let o = c.run("timing", &hard(4000.0, 151.0));
    assert_eq!(pulled(&c, &o).0, 0.5);
}

#[test]
fn timing_leaves_out_other_tables_old_hardware_and_lifts() {
    let mut c = made_up();
    let logs = [knock("2020-03-20 a", 2, -3.0), knock("2020-03-24 b", 1, -3.0)];
    assert_eq!(c.run("timing", &logs).status, Status::Proposal);
    c.car.changed_on = Some("2020-03-23".into());
    let o = c.run("timing", &logs);
    assert_eq!(o.status, Status::NoChange);
    assert!(o.notes.iter().any(|n| n.contains("hardware change")));
    c.car.changed_on = Some("last week".into());
    assert_eq!(c.run("timing", &logs).status, Status::Refused);
    c.car.changed_on = None;
    // one log ran on another timing table
    let other = changed(&c.xdf, &c.bin, &[edit("Timing (Map 2)", 0, 0, 5.0)]);
    let sources = [source(&logs[0], &c.bin), source(&logs[1], &other)];
    let o = run("timing", &input(&c.xdf, &c.bin, &sources, &c.car)).unwrap();
    assert_eq!(o.status, Status::NoChange);
    // a change elsewhere in the bin does not matter
    let other = changed(&c.xdf, &c.bin, &[edit("Boost Ceiling", 0, 0, 20.0)]);
    let sources = [source(&logs[0], &c.bin), source(&logs[1], &other)];
    let o = run("timing", &input(&c.xdf, &c.bin, &sources, &c.car)).unwrap();
    assert_eq!(o.status, Status::Proposal);
    // one cylinder has all the onsets: say so
    let mut l = logs.clone();
    for log in &mut l {
        for ch in log
            .channels
            .iter_mut()
            .filter(|c| c.name.starts_with("cyl") && c.name != "cyl3_timing_cor")
        {
            ch.values.iter_mut().for_each(|v| *v = 0.0);
        }
    }
    assert!(c.run("timing", &l).notes.iter().any(|n| n.contains("cylinder 3")));
}

// ---- fuel ----

/// Steady driving: `seconds` at one point with this trim, and three healthy pulls for the map slot.
fn steady(name: &str, seconds: usize, rpm: f64, load: f64, trim: f64) -> Log {
    steady_with(name, seconds, rpm, load, trim, |_| {})
}

fn steady_with(name: &str, seconds: usize, rpm: f64, load: f64, trim: f64, change: impl Fn(&mut Row)) -> Log {
    let mut rows = pulls(3, |_, _, _| {});
    // the same trim everywhere else would count as well; there it is 0
    rows.iter_mut().for_each(|r| r.stft = [0.0, 0.0]);
    let afr = if load < 120.0 { 14.7 } else { 11.76 };
    for _ in 0..seconds * 10 {
        let mut r = Row {
            rpm,
            load,
            load_req: load,
            pedal: 40.0,
            stft: [trim + 1.0, trim - 1.0],
            afr: [afr, afr],
            rail: 2200.0,
            ..cruise()
        };
        change(&mut r);
        rows.push(r);
    }
    log(name, &rows)
}

const SCALAR2: &str = "Fuel Scalar (Map 2)";

#[test]
fn fuel_follows_the_trim_in_every_like_map() {
    let c = made_up();
    // exactly on the breakpoint 3000 / 75
    let o = c.run(
        "fuel",
        &[steady("a", 3, 3000.0, 75.0, 3.0), steady("b", 3, 3000.0, 75.0, 3.0)],
    );
    let e = edits(&c, &o);
    let titles: Vec<&str> = e.iter().map(|e| e.0.as_str()).collect();
    assert_eq!(titles, [SCALAR2, "Fuel Scalar", "Fuel Scalar (Map 3)"]); // map 4 differs by 0.24, E85 is never touched
    for (t, row, col, new) in e {
        assert_eq!((row, col), (5, 5));
        assert!((new / old(&t, 5, 5) - 1.03).abs() < 5e-5, "{t} {new}");
    }
    let o = c.run(
        "fuel",
        &[steady("a", 3, 3000.0, 75.0, -3.0), steady("b", 3, 3000.0, 75.0, -3.0)],
    );
    assert!(o.edits[0].value < old(SCALAR2, 5, 5));
}

#[test]
fn fuel_evidence_dead_band_and_steps() {
    let c = made_up();
    let two = |s: usize, load: f64, trim: f64| [steady("a", s, 3000.0, load, trim), steady("b", s, 3000.0, load, trim)];
    let factor = |logs: &[Log], col: usize| {
        let o = c.run("fuel", logs);
        o.edits.first().map(|e| e.value / old(SCALAR2, 5, col) - 1.0)
    };
    assert_eq!(factor(&two(3, 75.0, 1.9), 5), None);
    assert!(factor(&two(3, 75.0, 2.1), 5).is_some());
    // 1.4 s each: the first second of steadiness does not count, so less than 10 rows together
    assert_eq!(factor(&two(1, 75.0, 4.0), 5), None);
    assert_eq!(factor(&[steady("a", 9, 3000.0, 75.0, 4.0)], 5), None); // one log
    let up = factor(&two(3, 75.0, 12.0), 5).unwrap();
    assert!(up <= 0.05 && up > 0.0499);
    let down = factor(&two(3, 75.0, -12.0), 5).unwrap();
    assert!((-0.05..-0.0499).contains(&down));
    let down = factor(&two(3, 145.0, -12.0), 10).unwrap();
    assert!((-0.03..-0.0299).contains(&down), "{down}");
    let up = factor(&two(3, 145.0, 12.0), 10).unwrap();
    assert!(up > 0.0499);
}

#[test]
fn fuel_ignores_rows_where_the_trim_is_not_the_whole_error() {
    let c = made_up();
    type Spoil = fn(&mut Row);
    let bad: [(&str, Spoil); 8] = [
        ("lambda off target", |r| r.afr = [15.5, 15.5]),
        ("bank out of range", |r| r.afr[1] = f64::NAN),
        ("rail far below its target", |r| r.rail = 500.0),
        ("low side", |r| r.low = 45.0),
        ("cold", |r| r.coolant = 70.0),
        ("banks apart", |r| r.stft = [10.0, -1.0]),
        ("trim off", |r| r.stft = [0.0, 0.0]),
        ("too slow", |r| r.rpm = 1400.0),
    ];
    for (what, spoil) in bad {
        let l = |n| steady_with(n, 3, 3000.0, 75.0, 4.0, spoil);
        assert!(c.run("fuel", &[l("a"), l("b")]).edits.is_empty(), "{what}");
    }
    // load on the move
    let moving = |n| {
        let mut l = steady(n, 3, 3000.0, 75.0, 4.0);
        let ch = l.channels.iter_mut().find(|c| c.name == "load_actual").unwrap();
        ch.values
            .iter_mut()
            .enumerate()
            .for_each(|(i, v)| *v += if i % 10 < 5 { 0.0 } else { 11.0 });
        l
    };
    assert!(c.run("fuel", &[moving("a"), moving("b")]).edits.is_empty());
}

#[test]
fn fuel_under_load_waits_for_the_rail_and_refuses_other_cars() {
    let mut c = made_up();
    let collapsing = |n: &str, load: f64, trim: f64| {
        let mut l = steady(n, 3, 3000.0, load, trim);
        let ch = l.channels.iter_mut().find(|c| c.name == "rail_pressure").unwrap();
        ch.values[30] = 600.0; // in the first pull
        l
    };
    let o = c.run("fuel", &[collapsing("a", 145.0, 4.0), collapsing("b", 145.0, 4.0)]);
    assert_eq!(o.status, Status::NoChange);
    let r = &o.reasons[0];
    assert!(r.new == r.old && r.wish > r.old && r.limited_by.as_ref().unwrap().contains("rail_collapse"));
    let o = c.run("fuel", &[collapsing("a", 75.0, 4.0), collapsing("b", 75.0, 4.0)]);
    assert_eq!(o.status, Status::Proposal);

    let logs = [steady("a", 3, 3000.0, 75.0, 3.0), steady("b", 3, 3000.0, 75.0, 3.0)];
    c.car.injectors = Injectors::Other;
    assert_eq!(c.run("fuel", &logs).status, Status::Refused);
    c.car.injectors = Injectors::Unknown;
    c.car.fuel = Fuel::EthanolBlend;
    assert_eq!(c.run("fuel", &logs).status, Status::Refused);
    c.car.fuel = Fuel::Unknown;
    assert_eq!(c.run("fuel", &logs).status, Status::Proposal);
    // a profile that contradicts the logs
    c.car.slot = Some(3);
    let o = c.run("fuel", &logs);
    assert!(
        o.status == Status::Refused && o.summary.contains("map 3"),
        "{}",
        o.summary
    );
    c.car.slot = Some(9);
    assert_eq!(c.run("fuel", &logs).status, Status::Refused);
    c.car.slot = None;
    assert_eq!(c.run("fuel", &logs).status, Status::Proposal);
}

#[test]
fn a_change_that_is_not_approved_yet_stops_every_rule() {
    let c = made_up();
    let approved = changed(&c.xdf, &c.bin, &[edit("Boost Ceiling", 0, 0, 20.0)]);
    let logs = [knock("a", 2, -3.0), knock("b", 1, -3.0)];
    for r in rules() {
        let o = c.run_with(r.id, &logs, |i| i.approved = Some(&approved));
        assert!(o.status == Status::Refused && o.summary.contains("approve"), "{}", r.id);
    }
    assert_eq!(
        c.run_with("timing", &logs, |i| i.approved = Some(&c.bin)).status,
        Status::Proposal
    );
}

#[test]
fn unusable_axes_are_refused() {
    let mut c = made_up();
    // a stock bin: the load axis of the scalar tables is zeros
    let mut bytes = c.bin.bytes().to_vec();
    let axis: Vec<u8> = SCALAR_LOAD
        .iter()
        .flat_map(|v| ((v * 100.0) as u16).to_le_bytes())
        .collect();
    let mut found = 0;
    for i in 0..bytes.len() - axis.len() {
        if bytes[i..i + axis.len()] == axis[..] {
            bytes[i + 4..i + axis.len()].fill(0);
            found += 1;
        }
    }
    assert_eq!(found, 5);
    c.bin = Bin::from_bytes(bytes);
    let o = c.run(
        "fuel",
        &[steady("a", 3, 3000.0, 75.0, 3.0), steady("b", 3, 3000.0, 75.0, 3.0)],
    );
    assert!(
        o.status == Status::Refused && o.summary.contains("rise"),
        "{}",
        o.summary
    );
    let sources = [];
    let i = input(&c.xdf, &c.bin, &sources, &c.car);
    let v = check_limits(&i, &[edit("Fuel Scalar", 3, 3, 1.1)]);
    assert!(names(&v).contains(&"axis"), "{v:?}");
}

// ---- wastegate ----

/// `n` pulls near setpoint 2.75 whose duty is `short` table points above what the running table gives there.
/// The made-up car's loop: logged = 1.1 x table value.
fn duty(name: &str, n: usize, points: f64, error: f64) -> Log {
    let c = made_up();
    let t = table(&c.xdf, &c.bin, "WGDC (Base)");
    let (sp, maf) = (2.75, 420.0);
    let now = {
        // the table is a plane, so any interpolation gives this
        let row = (sp - t.y.values[0]) / (t.y.values[1] - t.y.values[0]);
        let col = (maf - t.x.values[0]) / (t.x.values[1] - t.x.values[0]);
        5.0 + 1.5 * row + col
    };
    log(
        name,
        &pulls(n, |_, _, r| {
            r.maf_req = maf;
            r.base = 1.1 * now;
            r.duty = 1.1 * (now + points);
            r.boost = r.target + error;
        }),
    )
}

const WGDC: &str = "WGDC (Base)";

#[test]
fn duty_moves_toward_what_held_the_target() {
    let c = made_up();
    for by in [1.5, -1.5] {
        let o = c.run("wgdc", &[duty("a", 6, by, 0.0)]);
        assert_eq!(o.status, Status::Proposal, "{o:#?}");
        for r in &o.reasons {
            assert!((r.new - r.old) * by > 0.0 || r.new == r.old);
            assert!((r.new - r.old).abs() <= (r.wish - r.old).abs() + 0.01);
        }
        let near = o.reasons.iter().find(|r| r.row == 15 && r.col == 11).unwrap();
        assert!((near.wish - near.old - by).abs() < 0.4, "{near:?}");
    }
    // boost 0.4 psi short with the right duty: one point more
    let o = c.run("wgdc", &[duty("a", 6, 0.0, -0.4)]);
    let near = o.reasons.iter().find(|r| r.row == 15 && r.col == 11).unwrap();
    assert!((near.wish - near.old - 1.0).abs() < 0.4, "{near:?}");
    // cells the samples never touched stay
    assert!(o
        .edits
        .iter()
        .all(|e| (14..=16).contains(&e.row) && (10..=11).contains(&e.col)));
}

#[test]
fn duty_needs_samples_and_a_calm_healthy_car() {
    let mut c = made_up();
    let o = c.run("wgdc", &[duty("a", 3, 1.5, 0.0)]);
    assert!(
        o.status == Status::Refused && o.summary.contains("samples"),
        "{}",
        o.summary
    );
    let o = c.run("wgdc", &[duty("a", 6, 0.1, 0.0)]);
    assert_eq!(o.status, Status::NoChange);
    // saturated duty says nothing
    let mut l = duty("a", 6, 1.5, 0.0);
    l.channels
        .iter_mut()
        .filter(|c| c.name == "wgdc_after_pid")
        .for_each(|c| {
            c.values.iter_mut().for_each(|v| *v = 79.5);
        });
    assert_eq!(c.run("wgdc", &[l]).status, Status::Refused);
    // a rail collapse stops more duty, not less
    let collapse = |by: f64| {
        let mut l = duty("a", 6, by, 0.0);
        let ch = l.channels.iter_mut().find(|c| c.name == "rail_pressure").unwrap();
        ch.values[30] = 600.0;
        l
    };
    let o = c.run("wgdc", &[collapse(1.5)]);
    assert_eq!(o.status, Status::NoChange);
    assert!(o
        .reasons
        .iter()
        .all(|r| r.wish < r.old || r.limited_by.as_ref().unwrap().contains("rail_collapse")));
    assert_eq!(c.run("wgdc", &[collapse(-1.5)]).status, Status::Proposal);
    // unknown turbos: only down
    c.car.turbo = Turbo::Unknown;
    assert_eq!(c.run("wgdc", &[duty("a", 6, 1.5, 0.0)]).status, Status::NoChange);
    assert_eq!(c.run("wgdc", &[duty("a", 6, -1.5, 0.0)]).status, Status::Proposal);
}

#[test]
fn duty_on_a_steep_table_keeps_its_steps() {
    let mut c = made_up();
    // a cliff of 7 points between rows 15 and 16 from column 8 on: a step that exists may not grow
    let t = table(&c.xdf, &c.bin, WGDC);
    let cliff: Vec<CellEdit> = (16..20)
        .flat_map(|r| (0..16).map(move |c| (r, c)))
        .map(|(r, col)| edit(WGDC, r, col, t.cells[r][col] + 5.5))
        .collect();
    c.bin = changed(&c.xdf, &c.bin, &cliff);
    // run_with checks the limits, which know the steps on their own
    for by in [2.5, -2.5] {
        c.run("wgdc", &[duty("a", 8, by, 0.0)]);
    }
    // a falling table is not touched at all
    c.bin = changed(&c.xdf, &c.bin, &[edit(WGDC, 5, 5, 0.0)]);
    let o = c.run("wgdc", &[duty("a", 8, 1.0, 0.0)]);
    assert!(o.status == Status::Refused && o.summary.contains("rise"));
}

#[test]
fn duty_stops_at_three_points_and_at_54() {
    // the top right corner, where only the cells before it hold it back
    let mut c = made_up();
    let corner = |now: f64| {
        let mut l = duty("a", 8, 0.0, 0.0);
        for ch in &mut l.channels {
            let v = match ch.name.as_str() {
                "maf_req_wgdc" => 580.0,
                "wgdc_base" => 1.1 * now,
                "wgdc_after_pid" => 1.1 * (now + 10.0),
                _ => continue,
            };
            ch.values.iter_mut().for_each(|x| *x = v);
        }
        l
    };
    let last = |c: &Car, now: f64| {
        let o = c.run("wgdc", &[corner(now)]);
        let r = o.reasons.iter().find(|r| (r.row, r.col) == (19, 15)).unwrap().clone();
        assert!(r.wish > r.old + 5.0);
        (r.new, r.limited_by.unwrap())
    };
    let (new, why) = last(&c, 48.5);
    assert!((new - 51.5).abs() < 0.01 && why.contains("3 points"), "{new} {why}");
    c.bin = changed(
        &c.xdf,
        &c.bin,
        &[
            edit(WGDC, 19, 15, 52.5),
            edit(WGDC, 18, 15, 49.0),
            edit(WGDC, 19, 14, 49.0),
        ],
    );
    let (new, why) = last(&c, 52.5);
    assert!(new <= 54.0 && new > 53.99 && why.contains("54"), "{new} {why}");
}

#[test]
fn logged_setpoints_open_the_settled_samples() {
    let c = made_up();
    // half a minute of steady boost at part throttle, setpoint and airflow logged
    let mut rows = Vec::new();
    for k in 0..3 {
        rows.extend(vec![cruise(); 20]);
        let (sp, maf) = (1.95, 200.0);
        let now = 5.0 + 1.5 * (sp - 0.95) / 0.12 + (maf - 40.0) / 36.0;
        rows.extend(vec![
            Row {
                rpm: 3500.0,
                load: 130.0 + k as f64,
                pedal: 50.0,
                throttle: 80.0,
                boost: 10.0,
                target: 10.0,
                maf_req: maf,
                duty: 1.1 * (now + 1.5),
                base: 1.1 * now,
                ..Row::default()
            };
            100
        ]);
    }
    let mut l = log("a", &[rows, pulls(3, |_, _, _| {})].concat());
    assert_eq!(c.run("wgdc", std::slice::from_ref(&l)).status, Status::Refused);
    let n = l.time.len();
    l.channels
        .push(tune_logs::Channel::new("boost_setpoint", "-", vec![1.95; n]));
    l.channels.push(tune_logs::Channel::new("maf", "g/s", vec![200.0; n]));
    let o = c.run("wgdc", &[l]);
    let near = o.reasons.iter().find(|r| r.row == 8 && r.col == 4).unwrap();
    assert!((near.wish - near.old - 1.5).abs() < 0.4, "{near:?}");
}

// ---- load target ----

const MAP2: &str = "Load Target per Gear (Map 2)"; // 190

fn wish(c: &Car, logs: &[Log], slot: u8, load: f64) -> Outcome {
    c.run_with("load_target", logs, |i| {
        i.wish = Some(Wish {
            slot,
            peak_load: Some(load),
            boost_psi: None,
        })
    })
}

#[test]
fn load_goes_up_two_points_at_a_time() {
    let c = made_up();
    let logs = [healthy("a")];
    let o = wish(&c, &logs, 2, 195.0);
    assert_eq!((o.status, o.edits.len()), (Status::Proposal, 96));
    assert!(o.edits.iter().all(|e| e.value == 192.0));
    assert!(o.notes.iter().any(|n| n.contains("+2")));
    assert!(wish(&c, &logs, 2, 191.0).edits.iter().all(|e| e.value == 191.0));
    assert_eq!(wish(&c, &logs, 2, 190.0).status, Status::NoChange);
    assert_eq!(wish(&c, &logs, 2, 196.0).status, Status::Refused);
    assert_eq!(wish(&c, &logs, 7, 150.0).status, Status::Refused);
    assert_eq!(wish(&c, &logs, 2, f64::NAN).status, Status::Refused);
    assert_eq!(c.run("load_target", &logs).status, Status::Refused); // no wish
}

#[test]
fn load_goes_down_freely_and_not_below_100() {
    let mut c = made_up();
    c.car = CarProfile::default();
    // even without any log, on an unknown car
    let o = wish(&c, &[], 2, 150.0);
    assert!(o.edits.len() == 96 && o.edits.iter().all(|e| e.value == 150.0));
    assert_eq!(wish(&c, &[], 2, 99.9).status, Status::Refused);
    // map 3 (200) is above the limit: it may come down, not up
    assert_eq!(wish(&c, &[], 3, 198.0).edits.len(), 96);
    assert_eq!(wish(&c, &[], 3, 201.0).status, Status::Refused);
    // the curve of map 1 (156 to 102) keeps its shape and stops at 100
    let o = wish(&c, &[], 1, 140.0);
    assert_eq!(o.edits.len(), 96);
    let last = o.reasons.iter().find(|r| r.col == 15).unwrap();
    assert_eq!(last.new, 100.0);
    assert!(last.limited_by.is_some());
}

#[test]
fn load_does_not_go_up_when_anything_is_wrong() {
    let mut c = made_up();
    let refuse = |c: &Car, rows: Vec<Row>, why: &str| {
        let o = wish(c, &[log("a", &rows)], 2, 191.0);
        assert!(
            o.status == Status::Refused && o.summary.contains(why),
            "{why}: {}",
            o.summary
        );
    };
    let bad = |change: fn(&mut Row)| {
        pulls(3, move |_, i, r| {
            if (10..15).contains(&i) {
                change(r)
            }
        })
    };
    refuse(&c, bad(|r| r.rail = 900.0), "rail_collapse");
    refuse(&c, bad(|r| r.rail = 1400.0), "rail_low");
    refuse(&c, bad(|r| r.afr[0] = 14.0), "lean_at_load");
    refuse(&c, bad(|r| r.load = 194.0), "load_overshoot");
    refuse(&c, pulls(3, |_, _, r| r.boost = 16.0), "under_boost");
    refuse(&c, pulls(2, |_, _, _| {}), "too_little_data");
    // the peaks leave no room for 1 more point
    let high = |peak: f64| {
        pulls(3, move |_, i, r| {
            r.load_req = 194.9;
            r.load = if i == 5 { peak } else { 193.0 };
        })
    };
    let all: Vec<CellEdit> = (0..96).map(|k| edit(MAP2, k / 16, k % 16, 194.0)).collect();
    c.bin = changed(&c.xdf, &c.bin, &all);
    let at = |c: &Car, peak: f64| wish(c, &[log("a", &high(peak))], 2, 195.0).status;
    assert_eq!(at(&c, 197.0), Status::Proposal); // 197 + 1 = 198 is just allowed
    assert_eq!(at(&c, 197.1), Status::Refused);
}

#[test]
fn boost_wishes_come_from_the_logs() {
    let c = made_up();
    // the target runs from 16 to 20 psi around 5000 rpm while the request is 10 x the target
    let l = log(
        "a",
        &pulls(8, |p, _, r| {
            r.target = 16.0 + 0.5 * p as f64;
            r.boost = r.target;
            r.load_req = 160.0 + 5.0 * p as f64;
            r.load = r.load_req;
        }),
    );
    let ask = |psi: f64| {
        c.run_with("load_target", std::slice::from_ref(&l), |i| {
            i.wish = Some(Wish {
                slot: 2,
                peak_load: None,
                boost_psi: Some(psi),
            })
        })
    };
    let o = ask(17.0);
    assert!(
        o.edits.iter().all(|e| e.value == 170.0) && o.edits.len() == 96,
        "{o:#?}"
    );
    assert!(o.notes.iter().any(|n| n.contains("ambient")));
    assert_eq!(ask(21.0).status, Status::Refused);
    assert_eq!(ask(f64::NAN).status, Status::Refused);
}
