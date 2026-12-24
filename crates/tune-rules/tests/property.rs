//! Whatever comes in: no rule and no revert ever breaks a hard limit, and the same input gives the same bytes.

mod common;

use common::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use tune_core::{Bin, CellEdit, Xdf};
use tune_logs::Log;
use tune_rules::*;

/// xorshift; the seed is all the chance there is.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        ((self.next() >> 20) % n as u64) as usize
    }
    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
    fn between(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn pick<T: Copy>(&mut self, v: &[T]) -> T {
        v[self.below(v.len())]
    }
}

const TABLES: [(&str, usize); 13] = [
    ("Timing (Main)", 20),
    ("Timing (Map 2)", 20),
    ("Timing (Map 3)", 20),
    ("Timing (Map 4)", 20),
    ("Fuel Scalar", 16),
    ("Fuel Scalar (Map 2)", 16),
    ("Fuel Scalar (Map 3)", 16),
    ("Fuel Scalar (Map 4)", 16),
    ("WGDC (Base)", 20),
    ("Load Target per Gear", 6),
    ("Load Target per Gear (Map 2)", 6),
    ("Load Target per Gear (Map 3)", 6),
    ("Load Target per Gear (Map 4)", 6),
];

/// A bin that is no longer tidy: cells near and beyond the limits, steep duty tables, other load targets.
fn some_bin(d: &mut Dice, xdf: &Xdf, bin: &Bin) -> Bin {
    let mut edits: Vec<CellEdit> = Vec::new();
    for _ in 0..d.below(40) {
        let (title, rows) = d.pick(&TABLES[..8]);
        let (row, col) = (d.below(rows), d.below(16));
        let value = if title.starts_with("Timing") {
            (d.between(-6.0, 20.0) * 2.0).round() / 2.0
        } else {
            d.between(0.8, 1.6)
        };
        edits.push(edit(title, row, col, value));
    }
    if d.chance(40) {
        // whole scalar tables close to an end of their range
        let base = d.pick(&[0.86, 0.9, 1.44, 1.48]);
        for (title, _) in &TABLES[4..7] {
            edits.extend((0..256).map(|k| edit(title, k / 16, k % 16, base + 0.001 * (k % 13) as f64)));
        }
    }
    if d.chance(70) {
        // still rising both ways, from flat to steep, with a cliff where the samples are
        let steep = d.pick(&[1.5, 4.0]);
        let (r1, c1, start) = (d.between(0.0, steep), d.between(0.0, steep), d.between(0.0, 8.0));
        let (at, cliff) = (13 + d.below(6), d.between(0.0, 8.0));
        let shift = d.pick(&[0.0, 0.0, 1.0]) * (d.between(48.0, 56.0) - 16.0 * r1 - 11.0 * c1);
        edits.extend((0..320).map(|k| {
            let (r, c) = (k / 16, k % 16);
            let v = start + shift + r1 * r as f64 + c1 * c as f64 + if r >= at { cliff } else { 0.0 };
            edit("WGDC (Base)", r, c, v.clamp(0.0, 95.0))
        }));
    }
    if d.chance(60) {
        let title = d.pick(&[TABLES[10].0, TABLES[10].0, TABLES[9].0, TABLES[11].0, TABLES[12].0]);
        let any = d.between(95.0, 205.0);
        let peak = d.pick(&[any, 193.5, 194.5, 157.0]);
        let slope = d.pick(&[0.0, 0.0, 2.5]);
        edits.extend((0..96).map(|k| edit(title, k / 16, k % 16, peak - slope * (k % 16) as f64)));
    }
    changed(xdf, bin, &edits)
}

fn some_car(d: &mut Dice) -> CarProfile {
    if d.chance(10) {
        return CarProfile::default();
    }
    let mut c = car();
    c.slot = d.pick(&[Some(2), Some(2), Some(2), None, Some(1), Some(3)]);
    if d.chance(20) {
        c.turbo = d.pick(&[Turbo::Unknown, Turbo::Stock, Turbo::T17]);
        c.bottom_end = d.pick(&[BottomEnd::Unknown, BottomEnd::Built]);
        c.map_sensor = d.pick(&[MapSensor::Unknown, MapSensor::Bar35]);
        c.fuel = d.pick(&[Fuel::Unknown, Fuel::EthanolBlend, Fuel::Ron98]);
        c.injectors = d.pick(&[Injectors::Unknown, Injectors::Other]);
    }
    c
}

/// Pulls near one airflow and setpoint, stays at a few points with trims and knock, and sometimes a fault.
fn some_log(d: &mut Dice, name: &str, xdf: &Xdf, bin: &Bin, places: &[(f64, f64, f64, f64)]) -> Log {
    let peak = table(xdf, bin, "Load Target per Gear (Map 2)").cells[2][8];
    let duty_table = table(xdf, bin, "WGDC (Base)");
    let (row, col) = (13 + d.below(6), 8 + d.below(7));
    let now = duty_table.cells[row][col];
    let (more, error, wobble) = (d.between(-8.0, 8.0), d.between(-1.6, 1.0), d.between(0.0, 1.0));
    let fault = d.below(12);
    let count = 2 + d.below(6);
    let mut rows = pulls(count, |p, i, r| {
        r.load_req = peak;
        r.load = peak - 1.0;
        r.maf_req = duty_table.x.values[col];
        r.base = 1.1 * now;
        r.duty = 1.1 * (now + more) + if i % 2 == 0 { wobble } else { -wobble };
        r.boost = r.target + error;
        if p == 1 && (10..14).contains(&i) {
            match fault {
                0 => r.rail = 700.0,
                1 => r.afr[0] = 14.5,
                2 => r.load = peak + 4.0,
                3 => r.low = 40.0,
                4 => r.torque = if i == 11 { 100.0 } else { 500.0 },
                _ => {}
            }
        }
    });
    rows.iter_mut().for_each(|r| r.stft = [0.0, 0.0]);
    for &(rpm, load, trim, deg) in places {
        let retard = 5 + d.below(20);
        for i in 0..60 {
            let mut r = Row {
                rpm: rpm + d.between(-60.0, 60.0),
                load: load + d.between(-2.0, 2.0),
                pedal: 60.0,
                throttle: 60.0,
                rail: 2300.0,
                stft: [trim + 0.5, trim - 0.5],
                ..cruise()
            };
            r.load_req = r.load;
            r.afr = if r.load < 115.0 { [14.7; 2] } else { [11.76; 2] };
            if i % 30 >= 30 - retard {
                r.cyl[d.below(6)] = deg;
                r.cyl[1] = deg;
            }
            rows.push(r);
        }
    }
    let mut l = log(name, &rows);
    if d.chance(10) {
        let k = d.below(l.channels.len());
        l.channels.remove(k);
    }
    if d.chance(15) {
        for _ in 0..30 {
            let (k, i) = (d.below(l.channels.len()), d.below(rows.len()));
            l.channels[k].values[i] = d.pick(&[f64::NAN, 1e9, -1e9, 0.0]);
        }
    }
    l
}

fn one(seed: u64, proposals: &[AtomicUsize; 5]) {
    let mut d = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let (xdf, plain) = car_files();
    let bin = some_bin(&mut d, &xdf, &plain);
    let car = some_car(&mut d);
    let places: Vec<_> = (0..4)
        .map(|_| {
            (
                d.between(1200.0, 6800.0),
                d.between(30.0, 210.0),
                d.between(-12.0, 12.0),
                d.between(-9.0, 0.0),
            )
        })
        .collect();
    let logs: Vec<Log> = (0..1 + d.below(3))
        .map(|k| some_log(&mut d, &format!("2026-11-0{} log", k + 1), &xdf, &bin, &places))
        .collect();
    let sources: Vec<_> = logs.iter().map(|l| source(l, &bin)).collect();
    let taken: Vec<CellEdit> = (0..d.below(200))
        .map(|_| edit(d.pick(&TABLES[..4]).0, d.below(20), d.below(16), d.between(0.0, 4.0)))
        .collect();
    let mut i = input(&xdf, &bin, &sources, &car);
    i.timing_taken = &taken;
    i.wish = Some(Wish {
        slot: d.pick(&[2, 2, 2, 1, 3, 4]),
        peak_load: Some(if d.chance(50) {
            d.between(194.0, 197.0)
        } else {
            d.between(90.0, 205.0)
        }),
        boost_psi: None,
    });
    let text = |o: &Outcome| serde_json::to_string(o).unwrap();
    for (n, rule) in rules().iter().enumerate() {
        let o = run(rule.id, &i).unwrap();
        let bad = check_limits(&i, &o.edits);
        assert!(bad.is_empty(), "seed {seed}, {}: {bad:#?}", rule.id);
        assert_eq!(text(&o), text(&run(rule.id, &i).unwrap()), "seed {seed}, {}", rule.id);
        // a reason per edit, with the stored value
        assert_eq!(o.edits.len(), o.reasons.iter().filter(|r| r.new != r.old).count());
        if o.status != Status::Proposal {
            assert!(o.edits.is_empty() && !o.summary.is_empty());
            continue;
        }
        proposals[n].fetch_add(1, Ordering::Relaxed);
        // the next drive on the changed bin, judged; a revert is a proposal like any other
        let next = changed(&xdf, &bin, &o.edits);
        let log = some_log(&mut d, "2026-11-09 next", &xdf, &next, &places);
        let after_sources = [source(&log, &next)];
        let after = input(&xdf, &next, &after_sources, &car);
        let v = judge(&i, &after);
        assert_eq!(
            serde_json::to_string(&v).unwrap(),
            serde_json::to_string(&judge(&i, &after)).unwrap()
        );
        let bad = check_limits(&after, &v.revert);
        assert!(bad.is_empty(), "seed {seed}, revert of {}: {bad:#?}", rule.id);
        proposals[4].fetch_add(usize::from(!v.revert.is_empty()), Ordering::Relaxed);
    }
}

#[test]
fn no_outcome_ever_breaks_a_limit() {
    let seeds: u64 = std::env::var("RULES_SEEDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(400);
    let proposals: [AtomicUsize; 5] = Default::default();
    std::thread::scope(|s| {
        for t in 0..8 {
            let proposals = &proposals;
            s.spawn(move || (0..seeds).filter(|n| n % 8 == t).for_each(|n| one(n + 1, proposals)));
        }
    });
    let n: Vec<usize> = proposals.iter().map(|p| p.load(Ordering::Relaxed)).collect();
    println!("{seeds} seeds; proposals timing, fuel, wgdc, load_target, reverts: {n:?}");
    // otherwise the test proves nothing
    assert!(n.iter().all(|n| *n as u64 >= seeds / 100), "{n:?}");
}

/// What stands against more load, more duty and less fuel under load. `all`: also a lack of evidence, which
/// more logs may cure.
fn against(i: &Input, all: bool) -> [bool; 3] {
    let r = review(i);
    [Block::RaiseLoad, Block::RaiseWgdc, Block::TakeFuelOutUnderLoad].map(|b| {
        // the general blocks of the same tables count too
        let also = match b {
            Block::RaiseLoad => vec![b],
            Block::RaiseWgdc => vec![b, Block::Wgdc],
            _ => vec![b, Block::TakeFuelOut, Block::FuelUnderLoad, Block::Fuel],
        };
        also.iter()
            .flat_map(|b| r.blocking(*b))
            .any(|f| all || !["too_little_data", "missing_channel"].contains(&f.id.as_str()))
    })
}

/// The three raises made by hand, as the server would check them: true = refused.
fn by_hand(i: &Input) -> [bool; 3] {
    let load = table(i.xdf, i.bin, "Load Target per Gear (Map 2)");
    let duty = table(i.xdf, i.bin, "WGDC (Base)");
    let fuel = table(i.xdf, i.bin, "Fuel Scalar (Map 2)");
    [
        edit(&load.title, 2, 8, load.cells[2][8] + 1.0),
        edit(&duty.title, 15, 10, duty.cells[15][10] + 0.5),
        edit(&fuel.title, 8, 12, fuel.cells[8][12] * 0.99),
    ]
    .map(|e| names(&check_limits(i, &[e])).contains(&"blocked"))
}

fn raises(i: &Input, rule: &str) -> bool {
    let o = run(rule, i).unwrap();
    o.reasons.iter().any(|r| match rule {
        "fuel" => r.new < r.old && r.x >= 145.0,
        _ => r.new > r.old,
    })
}

fn less_is_never_more(seed: u64, seen: &[AtomicUsize; 3]) {
    let mut d = Dice(seed.wrapping_mul(0xD134_2543_DE82_EF95) | 1);
    let (xdf, bin) = car_files();
    let mut car = car();
    car.changed_on = d
        .pick(&[None, None, Some("2026-11-02"), Some("2026-13-01")])
        .map(String::from);
    let places: Vec<_> = (0..3)
        .map(|_| {
            (
                d.between(1200.0, 6800.0),
                d.between(30.0, 210.0),
                d.between(-6.0, 6.0),
                d.pick(&[0.0, 0.0, -2.0, -6.0]),
            )
        })
        .collect();
    let stamp = |k: usize| ["2026-11-01 a", "2026-11-03 b", "undated", "2026-11-04 c"][k];
    let count = 1 + d.below(3);
    let mut logs: Vec<Log> = (0..=count)
        .map(|k| some_log(&mut d, stamp(k), &xdf, &bin, &places))
        .collect();
    let extra = logs.pop().unwrap();
    let see = |logs: &[Log], all: bool| {
        let s: Vec<_> = logs.iter().map(|l| source(l, &bin)).collect();
        let mut i = input(&xdf, &bin, &s, &car);
        i.wish = Some(Wish {
            slot: 2,
            peak_load: Some(192.0),
            boost_psi: None,
        });
        let runs = ["load_target", "wgdc", "fuel"].map(|r| raises(&i, r));
        (against(&i, all), by_hand(&i), runs)
    };
    let check = |before: &[Log], after: &[Log], all: bool, what: &str| {
        let (a, hand_a, run_a) = see(before, all);
        let (b, hand_b, run_b) = see(after, all);
        for k in 0..3 {
            if a[k] {
                seen[k].fetch_add(1, Ordering::Relaxed);
                assert!(b[k] && hand_a[k] && hand_b[k], "seed {seed}: {what} frees raise {k}");
                assert!(!run_a[k] && !run_b[k], "seed {seed}: {what} makes rule {k} raise");
            }
        }
        assert!(
            !all || run_a[0] || !run_b[0],
            "seed {seed}: {what} makes a load raise possible"
        );
    };
    for _ in 0..4 {
        let mut less = logs.clone();
        let l = d.below(less.len());
        let c = d.below(less[l].channels.len());
        let name = less[l].channels[c].name.clone();
        less[l].channels[c].values.fill(f64::NAN);
        less[l].channels[c].raw = None;
        check(&logs, &less, true, &format!("blanking {name}"));
        less[l].channels.remove(c);
        check(&logs, &less, true, &format!("removing {name}"));
    }
    let mut more = logs.clone();
    more.push(extra);
    check(&logs, &more, false, "adding a log");
}

#[test]
fn less_data_never_frees_a_raise_and_another_log_never_hides_a_danger() {
    let seeds: u64 = std::env::var("RULES_SEEDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(100);
    let seen: [AtomicUsize; 3] = Default::default();
    std::thread::scope(|s| {
        for t in 0..8 {
            let seen = &seen;
            s.spawn(move || {
                (0..seeds)
                    .filter(|n| n % 8 == t)
                    .for_each(|n| less_is_never_more(n + 1, seen))
            });
        }
    });
    let n: Vec<usize> = seen.iter().map(|p| p.load(Ordering::Relaxed)).collect();
    println!("{seeds} seeds; refusals checked: load, duty, less fuel {n:?}");
    assert!(n.iter().all(|n| *n as u64 >= seeds), "{n:?}");
}
