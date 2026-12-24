//! The worked examples of docs/RULES.md on the author's real files. The numbers come from those files, so they are not here
//! but in the untracked file `N54_EXPECTED` names. Skipped, saying so, when it or the files are absent.

mod common;

use common::real::{numbers, Real};
use common::*;
use serde_json::{json, Value};
use tune_rules::*;

fn events(r: &Review, id: &str) -> usize {
    r.findings.iter().filter(|f| f.id == id).map(|f| f.events).sum()
}

fn cell(o: &Outcome, rpm: f64, load: f64) -> &CellReason {
    o.reasons
        .iter()
        .find(|r| r.y == rpm && r.x == load && !r.mirrored)
        .unwrap_or_else(|| panic!("no reason for {rpm}/{load}"))
}

fn run_on(real: &Real, rule: &str, revision: &Value, logs: &[u32]) -> Outcome {
    let (sources, car) = (real.sources(logs), car());
    let i = input(&real.xdf, real.bin(int(revision) as u32), &sources, &car);
    let o = run(rule, &i).unwrap();
    assert!(check_limits(&i, &o.edits).is_empty());
    o
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("a number, not {v}"))
}

fn int(v: &Value) -> usize {
    v.as_u64().unwrap_or_else(|| panic!("a whole number, not {v}")) as usize
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_else(|| panic!("a text, not {v}"))
}

/// Not empty: an expected list that is missing must not pass.
fn list(v: &Value) -> &[Value] {
    let all = v.as_array().unwrap_or_else(|| panic!("a list, not {v}"));
    assert!(!all.is_empty());
    all
}

fn says(said: &str, parts: &Value) -> bool {
    list(parts).iter().all(|p| said.contains(text(p)))
}

#[test]
fn section_1_review() {
    let Some(real) = common::real::load("review") else {
        return;
    };
    let (e, car) = (&real.expected, car());
    let all: Vec<(u32, Review)> = numbers(&e["logs"])
        .into_iter()
        .map(|v| {
            let sources = real.sources(&[v]);
            (v, review(&input(&real.xdf, real.bin(v), &sources, &car)))
        })
        .collect();
    let of = |v: &Value| &all.iter().find(|(r, _)| *r as usize == int(v)).unwrap().1;
    for id in ["rail_collapse", "lean_at_load"] {
        for row in list(&e[id]) {
            assert_eq!(events(of(&row[0]), id), int(&row[1]), "{id} {}", row[0]);
        }
    }
    let hunting = numbers(&e["hunting"]);
    for (v, r) in &all {
        assert_eq!(events(r, "over_boost"), int(&e["over_boost"]));
        let hunts = r.findings.iter().any(|f| f.id == "wgdc_hunting");
        assert_eq!(hunts, hunting.contains(v), "revision {v}");
        assert!(r.logs.iter().all(|l| l.used));
    }
    // a collapse under full load
    let (e, r) = (&e["stop"], of(&e["stop"]["revision"]));
    let f = r.findings.iter().find(|f| f.id == "rail_collapse").unwrap();
    assert_eq!(f.severity, Severity::Stop);
    let seen = f
        .evidence
        .iter()
        .find(|s| (s.t_start - num(&e["t_start"])).abs() < 0.1)
        .unwrap();
    assert!(seen.log.contains(text(&e["log"])));
    assert_eq!(
        (seen.values["rpm"], seen.values["load_actual"]),
        (num(&e["rpm"]), num(&e["load_actual"]))
    );
    assert_eq!(seen.values["rail_pressure_min"].round(), num(&e["rail_pressure_min"]));
    let f = r.findings.iter().find(|f| f.id == "load_overshoot").unwrap();
    let over = num(&e["overshoot"]);
    assert!(f.evidence.iter().any(|s| (s.values["overshoot"] - over).abs() < 0.01));
    // one collapse, at part throttle
    let (e, r) = (&real.expected["warn"], of(&real.expected["warn"]["revision"]));
    let f = r.findings.iter().find(|f| f.id == "rail_collapse").unwrap();
    assert_eq!((f.severity, json!(r.slot)), (Severity::Warn, e["slot"].clone()));
    assert_eq!(f.evidence[0].values["accel_ped_pos"], num(&e["accel_ped_pos"]));
}

#[test]
fn section_2_fuel() {
    let Some(real) = common::real::load("fuel") else {
        return;
    };
    let newest = &real.expected["newest"];
    // one of the two logs does not show its map (the scalars of the maps differ): one log is not enough
    let e = &real.expected["one"];
    let o = run_on(&real, "fuel", newest, &numbers(&e["logs"]));
    assert_eq!((o.status, o.reasons.len()), (Status::Refused, int(&e["reasons"])));
    // the data's wish is shown, but dips of the low-pressure side block the rule
    assert!(o.summary.contains(text(&e["summary"])));
    let percent = |r: &CellReason| ((r.wish / r.old - 1.0) * 10_000.0).round() / 100.0;
    let e = &real.expected["all"];
    let o = run_on(&real, "fuel", newest, &numbers(&e["logs"]));
    assert_eq!((o.status, o.reasons.len()), (Status::Refused, int(&e["reasons"])));
    assert!(o.notes.iter().any(|n| n == text(&e["note"])));
    let left_out = |why: &str| o.notes.iter().filter(|n| n.contains(why)).count();
    assert_eq!(
        (left_out("does not show which map"), left_out("(map 3)")),
        (int(&e["unknown_map"]), int(&e["map_3"]))
    );
    for row in list(&e["cells"]) {
        let r = cell(&o, num(&row[0]), num(&row[1]));
        assert_eq!((percent(r), r.logs), (num(&row[2]), int(&row[3])), "{row}");
    }
}

#[test]
fn section_3_wgdc() {
    let Some(real) = common::real::load("wgdc") else {
        return;
    };
    let on = |v: &Value| run_on(&real, "wgdc", v, &[int(v) as u32]);
    let e = &real.expected["refused"];
    let o = on(&e["revision"]);
    assert_eq!(o.status, Status::Refused);
    assert!(says(&o.summary, &e["summary"]), "{}", o.summary);
    let e = &real.expected["blocked"];
    let o = on(&e["revision"]);
    assert_eq!(o.status, Status::NoChange);
    assert!(o.notes.iter().any(|n| says(n, &e["note"])));
    let x = num(&e["x_from"])..num(&e["x_to"]);
    let wish: Vec<(f64, f64, f64)> = o
        .reasons
        .iter()
        .filter(|r| r.y < num(&e["y_below"]) && x.contains(&r.x))
        .map(|r| {
            assert!(r
                .limited_by
                .as_ref()
                .is_some_and(|l| l.contains(text(&e["limited_by"]))));
            let two = |v: f64| (v * 100.0).round() / 100.0;
            (two(r.old), two(r.wish), (r.samples * 10.0).round() / 10.0)
        })
        .collect();
    assert_eq!(json!(wish), e["wish"]);
}

#[test]
fn section_4_timing() {
    let Some(real) = common::real::load("timing") else {
        return;
    };
    let newest = &real.expected["newest"];
    let e = &real.expected["one"];
    let o = run_on(&real, "timing", newest, &numbers(&e["logs"]));
    assert_eq!((o.status, o.reasons.len()), (Status::NoChange, int(&e["reasons"])));
    let e = &real.expected["all"];
    let revisions = numbers(&e["logs"]);
    let o = run_on(&real, "timing", newest, &revisions);
    assert_eq!(o.status, Status::Proposal);
    let own: Vec<_> = o.reasons.iter().filter(|r| !r.mirrored).collect();
    assert_eq!(own.len(), int(&e["own"]));
    let got: Vec<_> = own
        .iter()
        .filter(|r| r.new != r.old)
        .map(|r| (r.y, r.x, r.samples, r.events, r.logs, r.old, r.new))
        .collect();
    assert_eq!(json!(got), e["changed"]);
    // the four slots hold the same timing, so each change is made four times
    assert_eq!((o.edits.len(), 4 * got.len()), (int(&e["edits"]), int(&e["edits"])));
    // a change of hardware after all these logs: none of them counts any more
    let (sources, mut car) = (real.sources(&revisions), car());
    car.changed_on = Some(text(&real.expected["changed_on"]).into());
    let bin = real.bin(int(newest) as u32);
    let o = run("timing", &input(&real.xdf, bin, &sources, &car)).unwrap();
    assert_eq!((o.status, o.edits.len()), (Status::Refused, 0));
}

#[test]
fn section_5_load_target() {
    let Some(real) = common::real::load("load_target") else {
        return;
    };
    let e = &real.expected;
    let (sources, car) = (real.sources(&numbers(&e["logs"])), car());
    let ask = |e: &Value| {
        let mut i = input(
            &real.xdf,
            real.bin(int(&real.expected["newest"]) as u32),
            &sources,
            &car,
        );
        i.wish = Some(Wish {
            slot: int(&e["slot"]) as u8,
            peak_load: Some(num(&e["load"])),
            boost_psi: None,
        });
        let o = run("load_target", &i).unwrap();
        assert!(check_limits(&i, &o.edits).is_empty());
        o
    };
    let o = ask(&e["refused"]);
    assert_eq!(o.status, Status::Refused);
    assert!(says(&o.summary, &e["refused"]["summary"]), "{}", o.summary);
    let down = &e["down"];
    let o = ask(down);
    assert_eq!((o.status, o.edits.len()), (Status::Proposal, int(&down["edits"])));
    let step = (num(&down["old"]), num(&down["load"]));
    assert!(o.reasons.iter().all(|r| (r.old, r.new) == step));
    // a curve comes down with its shape, as far as the floor
    let curve = &e["curve"];
    let o = ask(curve);
    assert_eq!(o.edits.len(), int(&curve["edits"]));
    let range = num(&curve["lowest"])..=num(&curve["load"]);
    assert!(o.edits.iter().all(|e| range.contains(&e.value)));
}

#[test]
fn section_7_judging() {
    let Some(real) = common::real::load("judging") else {
        return;
    };
    let car = car();
    for row in list(&real.expected["compare"]) {
        let (a, b) = (int(&row[0]) as u32, int(&row[1]) as u32);
        let (sa, sb) = (real.sources(&[a]), real.sources(&[b]));
        let v = judge(
            &input(&real.xdf, real.bin(a), &sa, &car),
            &input(&real.xdf, real.bin(b), &sb, &car),
        );
        let hundredth = |v: Option<f64>| v.map(|v| (v * 100.0).round() / 100.0);
        assert_eq!(json!([a, b, v.result, hundredth(v.before), hundredth(v.after)]), *row);
    }
}
