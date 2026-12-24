//! Judging a change by the next logs, on made-up drives.

mod common;

use common::*;
use tune_core::{Bin, CellEdit, Xdf};
use tune_logs::Log;
use tune_rules::*;

fn compare(xdf: &Xdf, a: (&Bin, &Log), b: (&Bin, &Log)) -> Verdict {
    let car = car();
    let (sa, sb) = ([source(a.1, a.0)], [source(b.1, b.0)]);
    let after = input(xdf, b.0, &sb, &car);
    let v = judge(&input(xdf, a.0, &sa, &car), &after);
    assert!(check_limits(&after, &v.revert).is_empty());
    assert!(v.revert.is_empty() || v.result == Judgement::Worse);
    v
}

fn with(change: impl Fn(&mut Row)) -> Log {
    log("x", &pulls(4, |_, _, r| change(r)))
}

/// WGDC (Base) half a point up from row 10, column 8 on.
fn more_duty(xdf: &Xdf, bin: &Bin, by: f64) -> Bin {
    let t = table(xdf, bin, "WGDC (Base)");
    let e: Vec<CellEdit> = (10..20)
        .flat_map(|r| (8..16).map(move |c| (r, c)))
        .map(|(r, c)| edit("WGDC (Base)", r, c, t.cells[r][c] + by))
        .collect();
    changed(xdf, bin, &e)
}

#[test]
fn duty_is_judged_by_the_boost_error() {
    let (xdf, a) = car_files();
    let b = more_duty(&xdf, &a, -0.5);
    let err = |by: f64| with(move |r| r.boost = r.target + by);
    let result = |x: f64, y: f64| compare(&xdf, (&a, &err(x)), (&b, &err(y)));
    let v = result(-1.0, -0.6);
    assert_eq!((v.result, v.rule.as_deref()), (Judgement::Better, Some("wgdc")));
    assert_eq!(result(-1.0, -0.8).result, Judgement::Unchanged);
    assert_eq!(result(-0.5, -0.9).result, Judgement::Unchanged);
    let v = result(-0.4, -1.0);
    assert_eq!(v.result, Judgement::Worse);
    assert_eq!(v.revert.len(), 80); // all the old values, as a proposal
                                    // hunting counts as worse even when the error is smaller
    let swinging = log("x", &pulls(4, |_, i, r| r.duty += if i % 4 < 2 { 7.0 } else { -7.0 }));
    assert_eq!(
        compare(&xdf, (&a, &err(-1.0)), (&b, &swinging)).result,
        Judgement::Worse
    );
}

#[test]
fn a_new_stop_finding_beats_everything() {
    let (xdf, a) = car_files();
    let b = more_duty(&xdf, &a, 0.5);
    let good = with(|r| r.boost = r.target);
    let better = log(
        "x",
        &pulls(4, |_, i, r| {
            if i > 25 {
                r.afr[1] = 14.0
            }
        }),
    );
    let short = with(|r| r.boost = r.target - 1.4);
    let v = compare(&xdf, (&a, &short), (&b, &better));
    assert_eq!((v.result, v.new_stops.len()), (Judgement::Worse, 1));
    assert_eq!(v.new_stops[0].id, "lean_at_load");
    assert_eq!(v.revert.len(), 80); // less duty is not blocked by it
                                    // it was there before: then it is not new
    assert!(compare(&xdf, (&a, &better), (&b, &better)).new_stops.is_empty());
    // the other way round, going back would add duty: that stays blocked
    let v = compare(&xdf, (&b, &good), (&a, &better));
    assert_eq!((v.result, v.revert.len()), (Judgement::Worse, 0));
    assert!(v.notes.iter().any(|n| n.contains("lean_at_load")), "{:?}", v.notes);
}

#[test]
fn different_weather_maps_or_changes_cannot_be_compared() {
    let (xdf, a) = car_files();
    let b = more_duty(&xdf, &a, 0.5);
    let l = with(|_| {});
    let against = |change: fn(&mut Row)| compare(&xdf, (&a, &l), (&b, &with(change))).result;
    assert_eq!(against(|r| r.iat = 35.0), Judgement::Unchanged);
    assert_eq!(against(|r| r.iat = 35.1), Judgement::NotComparable);
    assert_eq!(against(|r| r.ambient = 14.0), Judgement::Unchanged);
    assert_eq!(against(|r| r.ambient = 13.9), Judgement::NotComparable);
    // map 1 instead of map 2: here the profile names no slot
    let mut free = car();
    free.slot = None;
    let one = log(
        "x",
        &pulls(4, |_, _, r| {
            r.load_req = 156.0 - 3.6 * (r.rpm - 900.0) / 410.0;
            r.load = r.load_req;
        }),
    );
    let (sa, sb) = ([source(&l, &a)], [source(&one, &b)]);
    let v = judge(&input(&xdf, &a, &sa, &free), &input(&xdf, &b, &sb, &free));
    assert!(
        v.result == Judgement::NotComparable && v.what.contains("maps"),
        "{}",
        v.what
    );
    // two kinds of change at once
    let t = table(&xdf, &a, "Timing (Main)").cells[5][5];
    let both = changed(&xdf, &b, &[edit("Timing (Main)", 5, 5, t - 1.0)]);
    let v = compare(&xdf, (&a, &l), (&both, &l));
    assert_eq!((v.result, v.rule), (Judgement::NotComparable, None));
    assert_eq!(compare(&xdf, (&a, &l), (&a, &l)).result, Judgement::NotComparable);
}

#[test]
fn too_little_data_gives_no_verdict() {
    let (xdf, a) = car_files();
    let b = more_duty(&xdf, &a, 0.5);
    let (l, few) = (with(|_| {}), log("x", &pulls(2, |_, _, _| {})));
    assert_eq!(compare(&xdf, (&a, &l), (&b, &few)).result, Judgement::TooLittleData);
    // logs of another revision are not this revision's logs
    let car = car();
    let (sa, sb) = ([source(&l, &a)], [source(&l, &a)]);
    let v = judge(&input(&xdf, &a, &sa, &car), &input(&xdf, &b, &sb, &car));
    assert_eq!(v.result, Judgement::TooLittleData);
}

/// Three pulls for the map slot, then 3 s at 3000 rpm / load 75.
fn at_a_cell(change: impl Fn(usize, &mut Row)) -> Log {
    let mut rows = pulls(3, |_, _, r| r.stft = [0.0, 0.0]);
    for i in 0..30 {
        let mut r = Row {
            rpm: 3000.0,
            load: 75.0,
            load_req: 75.0,
            pedal: 40.0,
            rail: 2200.0,
            ..cruise()
        };
        change(i, &mut r);
        rows.push(r);
    }
    log("x", &rows)
}

#[test]
fn timing_and_fuel_are_judged_in_the_changed_cells() {
    let (xdf, a) = car_files();
    let t = table(&xdf, &a, "Timing (Map 2)").cells[9][8];
    let b = changed(&xdf, &a, &[edit("Timing (Map 2)", 9, 8, t - 1.0)]);
    let knock = |deg: f64| at_a_cell(move |_, r| r.cyl[2] = deg);
    let result = |x: f64, y: f64| compare(&xdf, (&a, &knock(x)), (&b, &knock(y)));
    assert_eq!(result(-1.0, -0.6).result, Judgement::Better);
    assert_eq!(result(-1.0, -0.8).result, Judgement::Unchanged);
    let v = result(-0.5, -1.0);
    // timing is never put back by a proposal
    assert_eq!((v.result, v.revert.len()), (Judgement::Worse, 0));
    assert!(v.notes.iter().any(|n| n.contains("never_up")));

    let s = table(&xdf, &a, "Fuel Scalar (Map 2)").cells[5][5];
    let b = changed(&xdf, &a, &[edit("Fuel Scalar (Map 2)", 5, 5, s * 1.03)]);
    let trim = |by: f64| at_a_cell(move |_, r| r.stft = [by, by]);
    let result = |x: f64, y: f64| compare(&xdf, (&a, &trim(x)), (&b, &trim(y)));
    assert_eq!(result(3.0, 0.5).result, Judgement::Better);
    assert_eq!(result(3.0, 2.5).result, Judgement::Unchanged);
    let v = result(1.0, -4.0);
    assert_eq!((v.result, v.revert.len()), (Judgement::Worse, 1));
    // the changed cell was not driven
    let v = compare(&xdf, (&a, &trim(3.0)), (&b, &with(|_| {})));
    assert_eq!(v.result, Judgement::TooLittleData);
}

#[test]
fn load_is_judged_by_the_rail() {
    let (xdf, a) = car_files();
    let flat = |v: f64| -> Vec<CellEdit> {
        (0..96)
            .map(|k| edit("Load Target per Gear (Map 2)", k / 16, k % 16, v))
            .collect()
    };
    let up = changed(&xdf, &a, &flat(191.0));
    let good = with(|_| {});
    let collapses = |n: usize| {
        log(
            "x",
            &pulls(4, move |p, i, r| {
                if p < n && i == 9 {
                    r.rail = 700.0
                }
            }),
        )
    };
    assert_eq!(compare(&xdf, (&a, &good), (&up, &good)).result, Judgement::Better);
    let v = compare(&xdf, (&a, &good), (&up, &collapses(1)));
    assert_eq!((v.result, v.revert.len()), (Judgement::Worse, 96));
    // down: fewer collapses per pull
    assert_eq!(
        compare(&xdf, (&up, &collapses(3)), (&a, &collapses(2))).result,
        Judgement::Better
    );
    assert_eq!(
        compare(&xdf, (&up, &collapses(2)), (&a, &collapses(2))).result,
        Judgement::Unchanged
    );
    let v = compare(&xdf, (&up, &collapses(2)), (&a, &collapses(3)));
    assert_eq!((v.result, v.revert.len()), (Judgement::Worse, 0)); // going back would raise load
}
