//! What was not logged or can't be decided is never "no danger": the attacks of the independent review.

mod common;

use common::*;
use tune_core::{Bin, Xdf};
use tune_logs::Log;
use tune_rules::*;

fn strip(mut l: Log, names: &[&str]) -> Log {
    l.channels.retain(|c| !names.iter().any(|n| c.name.starts_with(n)));
    l
}

fn blank(mut l: Log, names: &[&str]) -> Log {
    for c in &mut l.channels {
        if names.iter().any(|n| c.name.starts_with(n)) {
            c.values.fill(f64::NAN);
            c.raw = None;
        }
    }
    l
}

struct World {
    xdf: Xdf,
    bin: Bin,
}

impl World {
    fn new() -> World {
        let (xdf, bin) = car_files();
        World { xdf, bin }
    }

    fn with<T>(&self, logs: &[Log], car: &CarProfile, f: impl FnOnce(&mut Input) -> T) -> T {
        let s: Vec<_> = logs.iter().map(|l| source(l, &self.bin)).collect();
        f(&mut input(&self.xdf, &self.bin, &s, car))
    }

    fn found(&self, logs: &[Log], car: &CarProfile) -> Vec<Finding> {
        self.with(logs, car, |i| review(i).findings)
    }

    fn rule(&self, rule: &str, logs: &[Log], car: &CarProfile) -> Outcome {
        self.with(logs, car, |i| run(rule, i).unwrap())
    }

    /// Neither the rule nor a raise made by hand gets through; returns what stands against it.
    fn no_raise(&self, logs: &[Log], car: &CarProfile) -> String {
        self.with(logs, car, |i| {
            i.wish = Some(Wish {
                slot: 2,
                peak_load: Some(195.0),
                boost_psi: None,
            });
            let o = run("load_target", i).unwrap();
            assert_eq!((o.status, o.edits.len()), (Status::Refused, 0), "{}", o.summary);
            let load = table(i.xdf, i.bin, "Load Target per Gear (Map 2)");
            let duty = table(i.xdf, i.bin, "WGDC (Base)");
            let edits: Vec<_> = (0..96)
                .map(|k| edit(&load.title, k / 16, k % 16, load.cells[k / 16][k % 16] + 1.0))
                .collect();
            let bad = check_limits(i, &edits);
            assert!(names(&bad).contains(&"blocked"), "{bad:?}");
            let bad = check_limits(i, &[edit(&duty.title, 16, 11, duty.cells[16][11] + 0.5)]);
            assert!(names(&bad).contains(&"blocked"), "{bad:?}");
            o.summary
        })
    }

    fn may_raise(&self, logs: &[Log], car: &CarProfile) {
        self.with(logs, car, |i| {
            i.wish = Some(Wish {
                slot: 2,
                peak_load: Some(195.0),
                boost_psi: None,
            });
            let o = run("load_target", i).unwrap();
            assert_eq!(o.status, Status::Proposal, "{}", o.summary);
        });
    }
}

fn has(found: &[Finding], id: &str) -> bool {
    found.iter().any(|f| f.id == id)
}

const NEEDED: [&str; 16] = [
    "rail_pressure",
    "lambda_b1",
    "lambda_b2",
    "cyl1",
    "cyl2",
    "cyl3",
    "cyl4",
    "cyl5",
    "cyl6",
    "torque_actual",
    "load_actual",
    "load_req",
    "boost",
    "boost_target",
    "accel_ped_pos",
    "rpm",
];

#[test]
fn a_raise_needs_every_channel_that_shows_danger() {
    let w = World::new();
    w.may_raise(&[healthy("a"), healthy("b")], &car());
    for name in NEEDED {
        for change in [strip, blank] {
            // one complete log does not make up for the other
            let why = w.no_raise(&[change(healthy("b"), &[name]), healthy("a")], &car());
            assert!(
                why.contains("cannot_see_danger") && why.contains('b') && why.contains(name),
                "{why}"
            );
        }
    }
    let blind = [strip(healthy("a"), &["lambda", "cyl", "torque"])];
    w.with(&blind, &car(), |i| {
        i.wish = Some(Wish {
            slot: 2,
            peak_load: Some(180.0),
            boost_psi: None,
        });
        assert_eq!(
            run("load_target", i).unwrap().status,
            Status::Proposal,
            "lowering is free"
        );
    });
}

#[test]
fn a_few_missing_values_under_load_are_enough() {
    let mut l = healthy("a");
    let rail = l.channels.iter_mut().find(|c| c.name == "rail_pressure").unwrap();
    rail.values[25..28].fill(f64::NAN);
    World::new().no_raise(&[l, healthy("b")], &car());
}

#[test]
fn rows_too_far_apart_show_no_danger() {
    let mut l = healthy("a");
    l.time.iter_mut().for_each(|t| *t *= 5.0);
    let why = World::new().no_raise(&[l, healthy("b")], &car());
    assert!(why.contains("cannot_see_danger"), "{why}");
}

#[test]
fn a_log_at_low_load_needs_no_fuel_pressure() {
    let w = World::new();
    let slow = strip(
        log("slow", &vec![cruise(); 100]),
        &["rail", "torque", "lambda", "boost"],
    );
    w.may_raise(&[healthy("a"), slow.clone()], &car());
    // knock at part load stands against a raise, so its channels are needed there too
    w.no_raise(&[healthy("a"), strip(slow, &["cyl3"])], &car());
}

#[test]
fn taking_fuel_out_under_load_needs_the_channels() {
    let w = World::new();
    let check = |l: Log, col: usize| {
        w.with(&[l], &car(), |i| {
            let t = table(i.xdf, i.bin, "Fuel Scalar (Map 2)");
            let bad = check_limits(i, &[edit(&t.title, 8, col, t.cells[8][col] * 0.99)]);
            names(&bad).contains(&"blocked")
        })
    };
    assert!(!check(healthy("a"), 12));
    // at part load only what the rule itself needs
    assert!(!check(strip(healthy("a"), &["torque", "fuel_low", "cyl"]), 5));
    for name in ["torque", "lambda", "fuel_low", "stft_b1"] {
        assert!(check(strip(healthy("a"), &[name]), 12), "{name}");
    }
}

#[test]
fn blind_wgdc() {
    let w = World::new();
    let t = table(&w.xdf, &w.bin, "WGDC (Base)");
    let row = (2.75 - t.y.values[0]) / (t.y.values[1] - t.y.values[0]);
    let col = (420.0 - t.x.values[0]) / (t.x.values[1] - t.x.values[0]);
    let now = 5.0 + 1.5 * row + col;
    let bad = |faults: bool| {
        move |_: usize, i: usize, r: &mut Row| {
            r.maf_req = 420.0;
            r.base = 1.1 * now;
            r.duty = 1.1 * (now + 1.5);
            if faults && (10..20).contains(&i) {
                r.rail = 600.0;
                r.afr = [16.0, 11.76];
            }
        }
    };
    let raises = |o: Outcome| o.reasons.iter().filter(|r| r.new > r.old).count();
    assert!(raises(w.rule("wgdc", &[log("a", &pulls(6, bad(false)))], &car())) > 0);
    assert_eq!(raises(w.rule("wgdc", &[log("a", &pulls(6, bad(true)))], &car())), 0);
    let blind = strip(log("a", &pulls(6, bad(true))), &["rail", "lambda", "cyl", "torque"]);
    let o = w.rule("wgdc", &[blind], &car());
    assert_eq!((raises(o.clone()), o.edits.len()), (0, 0));
}

fn knocking(name: &str) -> Log {
    log(
        name,
        &pulls(3, |_, i, r| {
            if (10..20).contains(&i) {
                r.cyl[2] = if i == 10 { -6.0 } else { -5.0 };
            }
        }),
    )
}

fn since(date: &str) -> CarProfile {
    CarProfile {
        changed_on: Some(date.into()),
        ..car()
    }
}

#[test]
fn knock_does_not_vanish_with_the_date() {
    let w = World::new();
    let undated = [knocking("a"), knocking("b")];
    let after = [
        knocking("2020-03-24 10_00_00 a.csv"),
        knocking("2020-03-25 10_00_00 a.csv"),
    ];
    for logs in [&undated, &after] {
        for car in [car(), since("2020-03-23"), since("2026-13-45"), since("2026-02-30")] {
            w.no_raise(logs, &car);
        }
    }
    // for the timing rule an undated log is no evidence
    let o = w.rule("timing", &undated, &since("2020-03-23"));
    assert_eq!(o.status, Status::Refused);
    assert!(o.notes.iter().any(|n| n.contains("date")), "{:?}", o.notes);
    assert_eq!(w.rule("timing", &after, &since("2020-03-23")).status, Status::Proposal);
    // a date that does not exist refuses, also with healthy logs
    for wrong in ["2026-13-45", "2026-02-30", "soon"] {
        assert!(w.no_raise(&[healthy("a")], &since(wrong)).contains("changed_on"));
        assert_eq!(w.rule("timing", &after, &since(wrong)).status, Status::Refused);
    }
}

#[test]
fn knock_before_the_change_counts_until_three_pulls_after_it() {
    let w = World::new();
    let before = [
        knocking("2020-03-20 10_00_00 a.csv"),
        knocking("2020-03-21 10_00_00 a.csv"),
    ];
    let new = "2020-03-24 10_00_00 a.csv";
    let car = since("2020-03-23");
    w.no_raise(&before, &car);
    let [a, b] = before.clone();
    let two = log(new, &pulls(2, |_, _, _| {}));
    assert!(w.no_raise(&[a.clone(), b.clone(), two], &car).contains("knock_repeats"));
    w.may_raise(&[a, b, healthy(new)], &car);
}

#[test]
fn healthy_driving_does_not_dilute_knock() {
    let w = World::new();
    let mut logs = vec![knocking("a"), knocking("b")];
    logs.extend((0..12).map(|i| log(&format!("h{i}"), &pulls(8, |_, _, _| {}))));
    assert!(w.no_raise(&logs, &car()).contains("knock_repeats"));
}

#[test]
fn a_blank_gear_is_no_gear_change() {
    let w = World::new();
    let lean = log(
        "a",
        &pulls(3, |_, i, r| {
            if (10..20).contains(&i) {
                r.afr = [16.0, 11.76];
            }
            if i == 22 {
                r.torque = 100.0;
            }
        }),
    );
    for (l, says) in [
        (lean.clone(), false),
        (blank(lean.clone(), &["gear"]), true),
        (strip(lean, &["gear"]), true),
    ] {
        w.no_raise(std::slice::from_ref(&l), &car());
        let found = w.found(&[l], &car());
        for id in ["lean_at_load", "cylinder_cut"] {
            let f = found.iter().find(|f| f.id == id).expect(id);
            assert_eq!(f.what.contains("gear change can't be ruled out"), says, "{}", f.what);
        }
    }
}

/// Steady driving with a trim, after pulls that ask for `request` (none for 0).
fn steady(name: &str, request: f64, deg: f64) -> Log {
    let n = if request > 0.0 { 3 } else { 0 };
    let mut rows = pulls(n, |_, _, r| {
        (r.load_req, r.load, r.stft) = (request, request, [0.0, 0.0]);
    });
    for i in 0..60 {
        let mut r = Row {
            rpm: 3000.0,
            load: 75.0,
            load_req: 75.0,
            pedal: 40.0,
            stft: [-5.0, -5.0],
            rail: 2200.0,
            ..cruise()
        };
        if i % 30 > 15 {
            r.cyl[1] = deg;
        }
        rows.push(r);
    }
    log(name, &rows)
}

#[test]
fn logs_of_another_map_stay_out() {
    let w = World::new();
    let logs = |request: f64| {
        [
            steady("one", request, -3.0),
            steady("two", request, -3.0),
            healthy("three"),
        ]
    };
    let fuel = |request| w.rule("fuel", &logs(request), &car());
    assert_eq!(fuel(190.0).status, Status::Proposal);
    // map 3, map 4, and a drive that does not show its map
    for request in [200.0, 100.0, 0.0] {
        let o = fuel(request);
        assert!(o.edits.is_empty(), "{request}: {:?}", o.edits);
        for name in ["one", "two"] {
            assert!(
                o.notes.iter().any(|n| n.contains(name) && n.contains("map")),
                "{:?}",
                o.notes
            );
        }
    }
    // timing: maps 1 to 3 are the same bytes, map 4 is not
    let timing = |request| w.rule("timing", &logs(request), &car()).status;
    assert_eq!(timing(190.0), Status::Proposal);
    assert_eq!(timing(200.0), Status::Proposal);
    assert_eq!(timing(100.0), Status::NoChange);
    assert_eq!(timing(0.0), Status::NoChange);
    // knock counts against a raise from every map
    assert!(has(&w.found(&logs(100.0), &car()), "knock_repeats"));
}
