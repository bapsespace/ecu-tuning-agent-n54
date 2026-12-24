//! Every finding on made-up logs: fires where it must, stays quiet just short of it, and blocks what it should.

mod common;

use common::*;
use tune_logs::Log;
use tune_rules::*;

fn review_as(car: &CarProfile, logs: &[Log]) -> Review {
    let (xdf, bin) = car_files();
    let sources: Vec<_> = logs.iter().map(|l| source(l, &bin)).collect();
    review(&input(&xdf, &bin, &sources, car))
}

fn review_of(rows: Vec<Row>) -> Review {
    review_as(&car(), &[log("a", &rows)])
}

/// Three pulls; `change` alters rows of pull 1.
fn one_pull(change: impl Fn(usize, &mut Row)) -> Review {
    review_of(pulls(3, |p, i, r| {
        if p == 1 {
            change(i, r)
        }
    }))
}

fn find<'r>(r: &'r Review, id: &str) -> Option<&'r Finding> {
    r.findings.iter().find(|f| f.id == id)
}

#[track_caller]
fn finding<'r>(r: &'r Review, id: &str) -> &'r Finding {
    find(r, id).unwrap_or_else(|| panic!("no {id} in {:#?}", r.findings))
}

#[track_caller]
fn blocks(f: &Finding, blocked: &[Block], free: &[Block]) {
    for b in blocked {
        assert!(f.blocks.contains(b), "{} should block {b:?}", f.id);
    }
    for b in free {
        assert!(!f.blocks.contains(b), "{} should not block {b:?}", f.id);
    }
}

#[test]
fn healthy_pulls_have_no_findings() {
    let r = review_as(&car(), &[healthy("a")]);
    assert!(r.findings.is_empty(), "{:#?}", r.findings);
    assert_eq!((r.pulls, r.slot, r.logs[0].slot), (3, Some(2), Some(2)));
    assert!(r.notes.iter().any(|n| n.contains("10 Hz")));
}

#[test]
fn logs_that_do_not_count() {
    let (xdf, bin) = car_files();
    let (good, mut other, mut nameless) = (healthy("good"), healthy("other"), healthy("nameless"));
    other.ecu = Some("I8A0S".into());
    nameless.ecu = None;
    let sources = [
        source(&good, &bin),
        source(&other, &bin),
        source(&nameless, &bin),
        LogSource { log: &good, bin: None },
    ];
    let car = car();
    let r = review(&input(&xdf, &bin, &sources, &car));
    let used: Vec<bool> = r.logs.iter().map(|l| l.used).collect();
    assert_eq!(used, [true, false, false, false]);
    for id in ["wrong_ecu", "unknown_bin"] {
        let f = finding(&r, id);
        assert_eq!(f.severity, Severity::Stop);
        blocks(f, &[Block::Timing, Block::Fuel, Block::Wgdc, Block::RaiseLoad], &[]);
    }
    for rule in ["timing", "fuel", "wgdc"] {
        let o = run(rule, &input(&xdf, &bin, &sources, &car)).unwrap();
        assert_eq!((o.status, o.edits.len()), (Status::Refused, 0), "{rule}");
        assert!(o.summary.contains("unknown_bin"), "{}", o.summary);
    }
    assert!(run("nothing", &input(&xdf, &bin, &sources, &car)).is_err());
}

#[test]
fn a_missing_channel_is_named_and_blocks_its_rule() {
    let mut l = healthy("a");
    l.channels
        .retain(|c| c.name != "stft_b2" && c.name != "cyl4_timing_cor");
    let r = review_as(&car(), &[l]);
    let of: Vec<_> = r.findings.iter().filter(|f| f.id == "missing_channel").collect();
    assert_eq!(of.len(), 2);
    assert!(of[0].what.contains("cyl4_timing_cor") && of[0].blocks == [Block::Timing]);
    assert!(of[1].what.contains("stft_b2") && of[1].blocks == [Block::Fuel]);
    // a channel in a unit nobody expects is as good as missing
    let mut l = healthy("a");
    l.channels
        .iter_mut()
        .filter(|c| c.name == "boost")
        .for_each(|c| c.unit = "furlong".into());
    let r = review_as(&car(), &[l]);
    assert!(r
        .findings
        .iter()
        .any(|f| f.id == "missing_channel" && f.what.contains("boost")));
}

#[test]
fn too_few_pulls() {
    let r = review_of(pulls(2, |_, _, _| {}));
    blocks(
        finding(&r, "too_little_data"),
        &[Block::Wgdc, Block::RaiseLoad],
        &[Block::Timing],
    );
    // a pull cut by a time gap is two short ones
    let mut l = log("a", &pulls(1, |_, _, _| {}));
    for t in &mut l.time[35..] {
        *t += 0.3;
    }
    assert_eq!(review_as(&car(), &[l]).pulls, 2); // 15 rows and 15 rows: only just
    let mut l = log("a", &pulls(1, |_, _, _| {}));
    for (k, t) in l.time.iter_mut().enumerate() {
        *t += 0.3 * (k / 10) as f64;
    }
    assert_eq!(review_as(&car(), &[l]).pulls, 0);
}

#[test]
fn rail_collapse_and_low() {
    let dip = |psi: f64, pedal: f64, load: f64| {
        one_pull(move |i, r| {
            if i == 10 {
                (r.rail, r.pedal, r.load) = (psi, pedal, load);
            }
        })
    };
    let r = dip(999.0, 60.0, 150.0);
    let f = finding(&r, "rail_collapse");
    assert_eq!((f.severity, f.events), (Severity::Warn, 1));
    blocks(
        f,
        &[
            Block::RaiseLoad,
            Block::RaiseWgdc,
            Block::AddTiming,
            Block::FuelUnderLoad,
        ],
        &[Block::Timing, Block::Fuel, Block::Wgdc],
    );
    assert_eq!(f.evidence[0].values["rail_pressure_min"], 999.0);
    assert!(find(&r, "rail_low").is_none());
    let r = dip(1000.0, 99.0, 189.0);
    assert!(find(&r, "rail_collapse").is_none());
    blocks(finding(&r, "rail_low"), &[Block::RaiseLoad], &[Block::RaiseWgdc]);
    assert!(find(&dip(1500.0, 99.0, 189.0), "rail_low").is_none());
    assert!(find(&dip(500.0, 49.0, 189.0), "rail_collapse").is_none());
    assert!(find(&dip(500.0, 99.0, 139.0), "rail_collapse").is_none());
    // two rows 0.5 s apart are one event, 1.5 s apart two: then it is a stop
    let twice = |gap: usize| {
        one_pull(move |i, r| {
            if i == 5 || i == 5 + gap {
                r.rail = 700.0;
            }
        })
    };
    assert_eq!(finding(&twice(5), "rail_collapse").events, 1);
    let r = twice(15);
    let f = finding(&r, "rail_collapse");
    assert_eq!((f.events, f.severity), (2, Severity::Stop));
    assert!(r.stop());
}

#[test]
fn lean_at_load() {
    // the target is 0.8 there: 1.08 x is AFR 12.70
    let lean = |rows: usize, afr: f64, bank: usize| {
        one_pull(move |i, r| {
            if (10..10 + rows).contains(&i) {
                r.afr[bank] = afr;
            }
        })
    };
    for bank in [0, 1] {
        let r = lean(3, 12.8, bank);
        let f = finding(&r, "lean_at_load");
        assert_eq!(f.severity, Severity::Stop);
        blocks(
            f,
            &[Block::RaiseLoad, Block::RaiseWgdc, Block::TakeFuelOut],
            &[Block::Fuel, Block::Timing],
        );
    }
    assert!(find(&lean(3, 12.6, 0), "lean_at_load").is_none());
    assert!(find(&lean(2, 14.0, 0), "lean_at_load").is_none());
    // a reading beyond the valid range (a bank that does not burn) is NaN for the rules but not missed here
    let mut l = log("a", &pulls(3, |_, _, _| {}));
    let c = l.channels.iter_mut().find(|c| c.name == "lambda_b1").unwrap();
    let mut raw = c.values.clone();
    for i in 30..34 {
        raw[i] = 235.0;
        c.values[i] = f64::NAN;
    }
    c.raw = Some(raw);
    finding(&review_as(&car(), &[l]), "lean_at_load");
    // a gear change explains it
    let r = one_pull(|i, r| {
        r.gear = if i < 9 { 3.0 } else { 4.0 };
        if (10..13).contains(&i) {
            r.afr[0] = 14.0;
        }
    });
    assert!(find(&r, "lean_at_load").is_none());
    // cats: the text warns
    let mut c = car();
    c.cats = Cats::Unknown;
    let rows = pulls(3, |_, i, r| {
        if i > 10 {
            r.afr[0] = 14.0
        }
    });
    let r = review_as(&c, &[log("a", &rows)]);
    assert!(finding(&r, "lean_at_load").what.contains("catalytic"));
}

#[test]
fn cylinder_cut_or_rev_limiter() {
    let cut = |torque: f64, rpm: f64| {
        one_pull(move |i, r| {
            if i == 20 {
                (r.torque, r.rpm) = (torque, rpm);
            }
        })
    };
    let r = cut(370.0, 5600.0);
    let f = finding(&r, "cylinder_cut");
    assert_eq!(f.severity, Severity::Stop);
    blocks(
        f,
        &[Block::RaiseLoad, Block::RaiseWgdc, Block::TakeFuelOut],
        &[Block::Timing],
    );
    assert!(find(&cut(376.0, 5600.0), "cylinder_cut").is_none());
    // the limit is 6900, so from 6650 it is the limiter
    let r = cut(100.0, 6650.0);
    assert!(find(&r, "cylinder_cut").is_none());
    assert!(finding(&r, "rev_limiter").blocks.is_empty());
    finding(&cut(100.0, 6649.0), "cylinder_cut");
}

#[test]
fn over_and_under_boost() {
    let over = |rows: usize, by: f64, target: f64| {
        one_pull(move |i, r| {
            r.target = target;
            r.boost = target;
            if (10..10 + rows).contains(&i) {
                r.boost += by;
            }
        })
    };
    let r = over(5, 1.6, 18.0);
    let f = finding(&r, "over_boost");
    assert_eq!(f.severity, Severity::Warn);
    blocks(f, &[Block::RaiseLoad, Block::RaiseWgdc], &[Block::Wgdc]);
    assert!(find(&over(4, 1.6, 18.0), "over_boost").is_none());
    assert!(find(&over(5, 1.4, 18.0), "over_boost").is_none());
    assert!(find(&over(5, 1.6, 7.9), "over_boost").is_none());
    assert_eq!(finding(&over(5, 1.6, 22.5), "over_boost").severity, Severity::Stop);

    let short = |by: f64| review_of(pulls(3, move |_, _, r| r.boost = r.target - by));
    blocks(
        finding(&short(1.6), "under_boost"),
        &[Block::RaiseLoad],
        &[Block::RaiseWgdc],
    );
    assert!(find(&short(1.4), "under_boost").is_none());
}

#[test]
fn load_overshoot() {
    let over = |by: f64| {
        one_pull(move |i, r| {
            if i == 3 {
                r.load = r.load_req + by;
            }
        })
    };
    blocks(
        finding(&over(3.1), "load_overshoot"),
        &[Block::RaiseLoad, Block::RaiseWgdc],
        &[Block::Wgdc, Block::AddTiming],
    );
    assert!(find(&over(2.9), "load_overshoot").is_none());
}

#[test]
fn wastegate_hunting() {
    let swing = |by: f64| {
        review_of(pulls(3, move |_, i, r| {
            r.duty += if i % 4 < 2 { by } else { -by };
        }))
    };
    blocks(finding(&swing(6.0), "wgdc_hunting"), &[Block::Wgdc], &[Block::Fuel]);
    assert!(find(&swing(4.0), "wgdc_hunting").is_none());
}

#[test]
fn fuel_side() {
    let low = |psi: f64, load: f64| {
        one_pull(move |i, r| {
            if i == 10 {
                (r.low, r.load) = (psi, load);
            }
        })
    };
    let r = low(49.0, 160.0);
    assert_eq!(finding(&r, "low_side_pressure").severity, Severity::Warn);
    blocks(finding(&r, "low_side_pressure"), &[Block::Fuel], &[Block::Timing]);
    assert!(find(&low(50.0, 160.0), "low_side_pressure").is_none());
    assert!(find(&low(40.0, 139.0), "low_side_pressure").is_none());
    // an unknown low-pressure pump counts as the weak stock one
    let mut c = car();
    c.lpfp = Part::Unknown;
    let l = log("a", &pulls(3, |_, i, r| r.low = if i == 10 { 45.0 } else { 70.0 }));
    assert_eq!(
        finding(&review_as(&c, &[l]), "low_side_pressure").severity,
        Severity::Stop
    );

    let apart = |by: f64| review_of(pulls(3, move |_, _, r| r.stft = [by, 0.0]));
    blocks(finding(&apart(6.1), "banks_differ"), &[Block::Fuel], &[Block::Wgdc]);
    blocks(finding(&apart(-6.1), "banks_differ"), &[Block::Fuel], &[]);
    assert!(find(&apart(6.0), "banks_differ").is_none());
}

#[test]
fn misfires() {
    let mut l = healthy("a");
    let n = l.time.len();
    let count = |from: usize| (0..n).map(|i| if i >= from { 3.0 } else { 2.0 }).collect();
    l.channels
        .push(tune_logs::Channel::new("misfires_since_engine_start", "", count(40)));
    let r = review_as(&car(), &[l]);
    let f = finding(&r, "misfires");
    assert_eq!(f.events, 1);
    blocks(
        f,
        &[Block::RaiseLoad, Block::RaiseWgdc, Block::AddTiming],
        &[Block::Fuel],
    );
    let mut l = healthy("a");
    l.channels
        .push(tune_logs::Channel::new("misfires_since_engine_start", "", count(0)));
    assert!(find(&review_as(&car(), &[l]), "misfires").is_none());
}

#[test]
fn knock_findings() {
    // -2 deg at 5000 rpm / load 189 in every pull, held for 1 s
    let knocking = |name: &str, deg: f64| {
        log(
            name,
            &pulls(3, move |_, i, r| {
                (r.rpm, r.load) = (5000.0, 189.0);
                if (10..20).contains(&i) {
                    r.cyl[4] = deg;
                }
            }),
        )
    };
    let r = review_as(&car(), &[knocking("a", -2.0), knocking("b", -2.0)]);
    let f = finding(&r, "knock_repeats");
    assert_eq!(f.severity, Severity::Warn); // mean -0.67
    blocks(
        f,
        &[Block::RaiseLoad, Block::RaiseWgdc, Block::AddTiming],
        &[Block::Timing],
    );
    let r = review_as(&car(), &[knocking("a", -9.5), knocking("b", -9.5)]);
    assert_eq!(finding(&r, "knock_repeats").severity, Severity::Stop);
    // one log only: it does not repeat
    let r = review_as(&car(), &[knocking("a", -5.0)]);
    assert!(find(&r, "knock_repeats").is_none());
    blocks(finding(&r, "knock_single"), &[], &[Block::RaiseLoad]);
    assert!(find(&review_as(&car(), &[knocking("a", -3.9)]), "knock_single").is_none());
}

#[test]
fn the_limits_enforce_what_a_finding_blocks() {
    let (xdf, bin) = car_files();
    let car = car();
    let check = |rows: Vec<Row>, table_: &str, row: usize, col: usize, by: f64| -> Vec<String> {
        let l = log("a", &rows);
        let sources = [source(&l, &bin)];
        let v = table(&xdf, &bin, table_).cells[row][col];
        check_limits(&input(&xdf, &bin, &sources, &car), &[edit(table_, row, col, v + by)])
            .into_iter()
            .map(|v| format!("{}: {}", v.limit, v.what))
            .collect()
    };
    let collapse = || {
        pulls(3, |_, i, r| {
            if i == 10 {
                r.rail = 500.0
            }
        })
    };
    let one = |v: Vec<String>, id: &str| {
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].starts_with("blocked") && v[0].contains(id), "{v:?}");
    };
    one(check(collapse(), "WGDC (Base)", 5, 5, 0.5), "rail_collapse");
    assert!(check(collapse(), "WGDC (Base)", 5, 5, -0.5).is_empty());
    one(check(collapse(), "Fuel Scalar", 5, 12, 0.01), "rail_collapse"); // load 170
    assert!(check(collapse(), "Fuel Scalar", 5, 5, 0.01).is_empty()); // load 75
    let lean = || {
        pulls(3, |_, i, r| {
            if (10..15).contains(&i) {
                r.afr[0] = 14.0
            }
        })
    };
    one(check(lean(), "Fuel Scalar", 5, 5, -0.01), "lean_at_load");
    assert!(check(lean(), "Fuel Scalar", 5, 5, 0.01).is_empty());
    assert!(check(lean(), "Timing (Main)", 9, 9, -1.0).is_empty());
}

#[test]
fn odd_logs_do_not_break_anything() {
    let (xdf, bin) = car_files();
    let car = car();
    let mut backwards = healthy("backwards");
    backwards.time[50] = 0.0;
    let mut nan = healthy("nan");
    for (k, c) in nan.channels.iter_mut().enumerate() {
        for v in c.values.iter_mut().skip(k).step_by(7) {
            *v = f64::NAN;
        }
        c.values[60] = f64::INFINITY;
    }
    nan.time[70] = f64::NAN;
    let mut short = healthy("short");
    short.channels[0].values.truncate(3);
    let empty = log("empty", &[]);
    let one = log("one", &[Row::default()]);
    for l in [&backwards, &nan, &short, &empty, &one] {
        let sources = [source(l, &bin), source(l, &bin)];
        let mut i = input(&xdf, &bin, &sources, &car);
        i.wish = Some(Wish {
            slot: 2,
            peak_load: Some(191.0),
            boost_psi: None,
        });
        serde_json::to_string(&review(&i)).unwrap();
        for r in rules() {
            let o = run(r.id, &i).unwrap();
            assert!(check_limits(&i, &o.edits).is_empty());
        }
        judge(&i, &i);
    }
}
