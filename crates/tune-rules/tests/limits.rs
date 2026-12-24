//! Every hard limit, both sides.

mod common;

use common::*;
use tune_core::CellEdit;
use tune_rules::*;

/// Checks edits on the made-up car with three healthy pulls behind it.
fn check_as(car: &CarProfile, edits: &[CellEdit]) -> Vec<Violation> {
    let (xdf, bin) = car_files();
    let log = healthy("a");
    check_limits(&input(&xdf, &bin, &[source(&log, &bin)], car), edits)
}

fn limits_of(edits: &[CellEdit]) -> Vec<String> {
    check_as(&car(), edits).into_iter().map(|v| v.limit).collect()
}

/// `value` is allowed, `bad` breaks exactly `limit`.
fn edge(table: &str, row: usize, col: usize, ok: f64, bad: f64, limit: &str) {
    let all = limits_of(&[edit(table, row, col, ok)]);
    assert!(all.is_empty(), "{table} {row},{col} = {ok}: {all:?}");
    let all = limits_of(&[edit(table, row, col, bad)]);
    assert!(all.iter().any(|l| l == limit), "{table} {row},{col} = {bad}: {all:?}");
}

fn old(table_: &str, row: usize, col: usize) -> f64 {
    let (xdf, bin) = car_files();
    table(&xdf, &bin, table_).cells[row][col]
}

#[test]
fn only_the_listed_tables() {
    for t in [
        "Fuel (Main)",
        "Fuel Scalar (E85)",
        "WGDC to WGDC Position",
        "Boost Ceiling",
        "Rev Limit by Gear Ceiling (MT)",
    ] {
        assert_eq!(limits_of(&[edit(t, 0, 0, 1.0)]), ["not_allowed_table"], "{t}");
    }
    assert_eq!(limits_of(&[edit("no such", 0, 0, 1.0)]), ["unknown_table"]);
    assert_eq!(limits_of(&[edit("Fuel Scalar", 16, 0, 1.0)]), ["no_such_cell"]);
    assert_eq!(limits_of(&[edit("Fuel Scalar", 0, 0, f64::NAN)]), ["not_a_number"]);
    assert_eq!(limits_of(&[edit("Fuel Scalar", 0, 0, 9.0)]), ["cannot_store"]);
    assert!(limits_of(&[]).is_empty());
    // one bad edit is not hidden among good ones
    let good = edit("Timing (Main)", 9, 5, old("Timing (Main)", 9, 5) - 1.0);
    assert_eq!(
        limits_of(&[good, edit("Boost Ceiling", 0, 0, 1.0)]),
        ["not_allowed_table"]
    );
}

#[test]
fn fuel_scalar() {
    let t = "Fuel Scalar (Map 2)";
    let v = old(t, 3, 3);
    edge(t, 3, 3, v * 1.0499, v * 1.0505, "step");
    edge(t, 3, 3, v * 0.9501, v * 0.9495, "step");
    let v = old(t, 3, 10); // load 145
    edge(t, 3, 10, v * 0.9701, v * 0.9695, "step");
    edge(t, 3, 10, v * 1.0499, v * 1.0505, "step");
    let v = old(t, 3, 9); // load 133
    edge(t, 3, 9, v * 0.9501, v * 0.9495, "step");
}

/// Moves a table far away first, as if an earlier revision had, then checks steps from there.
#[test]
fn absolute_ranges() {
    let (xdf, bin) = car_files();
    let log = healthy("a");
    let car = car();
    let from = |t: &str, r: usize, c: usize, start: f64, new: f64| -> Vec<String> {
        let bin = changed(&xdf, &bin, &[edit(t, r, c, start)]);
        let sources = [source(&log, &bin)];
        check_limits(&input(&xdf, &bin, &sources, &car), &[edit(t, r, c, new)])
            .into_iter()
            .map(|v| v.limit)
            .collect()
    };
    let none: [&str; 0] = [];
    assert_eq!(from("Fuel Scalar", 1, 1, 0.87, 0.8505), none);
    assert_eq!(from("Fuel Scalar", 1, 1, 0.87, 0.849), ["absolute"]);
    assert_eq!(from("Fuel Scalar", 1, 1, 1.48, 1.4999), none);
    assert_eq!(from("Fuel Scalar", 1, 1, 1.48, 1.501), ["absolute"]);
    // already outside: only back toward the range
    assert_eq!(from("Fuel Scalar", 1, 1, 1.60, 1.55), none);
    assert_eq!(from("Fuel Scalar", 1, 1, 1.60, 1.61), ["absolute"]);
    // timing: 0 under load, free elsewhere
    assert_eq!(from("Timing (Main)", 9, 12, 1.0, 0.0), none);
    assert_eq!(from("Timing (Main)", 9, 12, 1.0, -0.5), ["absolute"]);
    assert_eq!(from("Timing (Main)", 8, 12, 1.0, -0.5), none); // 2500 rpm
    assert_eq!(from("Timing (Main)", 9, 11, 1.0, -0.5), none); // load 130
}

#[test]
fn timing_only_goes_down() {
    let t = "Timing (Main)";
    let v = old(t, 13, 12); // load 151
    edge(t, 13, 12, v - 2.0, v - 2.5, "step");
    edge(t, 13, 12, v - 0.5, v + 0.5, "never_up");
    let v = old(t, 19, 13); // load 174
    edge(t, 19, 13, v - 1.5, v - 2.0, "step");
}

#[test]
fn timing_total_over_the_revisions() {
    let (xdf, bin) = car_files();
    let log = healthy("a");
    let (car, sources) = (car(), [source(&log, &bin)]);
    let id = xdf.find("Timing (Main)").unwrap().id.clone();
    let v = old("Timing (Main)", 5, 6);
    // by id and by title, two entries for one cell; another cell's total does not count
    let taken = [
        edit(&id, 5, 6, 1.5),
        edit("Timing (Main)", 5, 6, 1.0),
        edit(&id, 5, 7, 4.0),
    ];
    let mut i = input(&xdf, &bin, &sources, &car);
    i.timing_taken = &taken;
    assert!(check_limits(&i, &[edit("Timing (Main)", 5, 6, v - 1.5)]).is_empty());
    assert_eq!(
        names(&check_limits(&i, &[edit("Timing (Main)", 5, 6, v - 2.0)])),
        ["total"]
    );
    assert_eq!(
        names(&check_limits(&i, &[edit(&id, 5, 7, old(&id, 5, 7) - 0.5)])),
        ["total"]
    );
}

#[test]
fn wastegate_duty() {
    let t = "WGDC (Base)";
    // a whole block moves, so the shape stays legal: every cell from (10, 8) on
    let block = |by: f64| -> Vec<CellEdit> {
        (10..20)
            .flat_map(|r| (8..16).map(move |c| (r, c)))
            .map(|(r, c)| edit(t, r, c, old(t, r, c) + by))
            .collect()
    };
    assert!(limits_of(&block(2.99)).is_empty());
    assert!(limits_of(&block(3.05)).iter().any(|l| l == "step"));
    assert!(limits_of(&block(-0.9)).is_empty());
    // rises by 1 per column and 1.5 per row
    edge(t, 5, 5, old(t, 5, 5) - 0.99, old(t, 5, 5) - 1.1, "monotony");
    edge(t, 5, 5, old(t, 5, 5) + 0.99, old(t, 5, 5) + 1.1, "monotony");
    // top right corner: 48.5, only neighbours below it
    edge(t, 19, 15, 51.4, 51.6, "step");
}

#[test]
fn wastegate_steps_and_top() {
    let (xdf, bin) = car_files();
    let log = healthy("a");
    let car = car();
    let t = "WGDC (Base)";
    let bin = changed(&xdf, &bin, &[edit(t, 19, 15, 52.0)]);
    let sources = [source(&log, &bin)];
    let i = input(&xdf, &bin, &sources, &car);
    let check = |v: f64| check_limits(&i, &[edit(t, 19, 15, v)]);
    // from the cell above (47.0): 6 points is 53.0
    assert!(check(52.95).is_empty(), "{:?}", check(52.95));
    assert_eq!(names(&check(53.1)), ["neighbour_step"]);
    let all = check(54.1);
    assert!(names(&all).contains(&"absolute"), "{all:?}");
}

#[test]
fn unknown_turbos_get_no_more_duty() {
    let mut unknown = car();
    let v = old("WGDC (Base)", 5, 5);
    for turbo in [Turbo::Unknown, Turbo::Stock, Turbo::Other] {
        unknown.turbo = turbo;
        assert_eq!(
            names(&check_as(&unknown, &[edit("WGDC (Base)", 5, 5, v + 0.5)])),
            ["profile"]
        );
        assert!(check_as(&unknown, &[edit("WGDC (Base)", 5, 5, v - 0.5)]).is_empty());
    }
}

/// All 96 cells of a map at one value.
fn flat(t: &str, v: f64) -> Vec<CellEdit> {
    (0..6)
        .flat_map(|r| (0..16).map(move |c| (r, c)))
        .map(|(r, c)| edit(t, r, c, v))
        .collect()
}

#[test]
fn load_target() {
    let m2 = "Load Target per Gear (Map 2)"; // 190
    assert!(limits_of(&flat(m2, 192.0)).is_empty());
    assert!(limits_of(&flat(m2, 192.1)).iter().all(|l| l == "step"));
    assert!(limits_of(&flat(m2, 120.0)).is_empty());
    assert!(limits_of(&flat(m2, 99.9)).iter().all(|l| l == "absolute"));
    let m3 = "Load Target per Gear (Map 3)"; // 200, above the limit: only down
    assert!(limits_of(&flat(m3, 198.0)).is_empty());
    assert!(limits_of(&flat(m3, 200.5)).iter().any(|l| l == "absolute"));
    let m4 = "Load Target per Gear (Map 4)"; // 100
    assert!(limits_of(&flat(m4, 99.0)).iter().any(|l| l == "absolute"));
    // gears alike, and no dent in one column
    let one_gear: Vec<_> = flat(m2, 185.0).into_iter().filter(|e| e.row == 2).collect();
    assert!(limits_of(&one_gear).iter().any(|l| l == "gears_alike"));
    let one_column: Vec<_> = flat(m2, 185.0).into_iter().filter(|e| e.col == 5).collect();
    let all = limits_of(&one_column);
    assert!(!all.is_empty() && all.iter().all(|l| l == "neighbour_step"), "{all:?}");
    // a curve scaled as a whole keeps its shape
    let m1 = "Load Target per Gear";
    let up: Vec<_> = (0..6)
        .flat_map(|r| (0..16).map(move |c| (r, c)))
        .map(|(r, c)| edit(m1, r, c, old(m1, r, c) * 157.9 / 156.0))
        .collect();
    assert!(limits_of(&up).is_empty(), "{:?}", limits_of(&up));
}

#[test]
fn load_target_reaches_195_and_not_more() {
    let (xdf, bin) = car_files();
    let log = healthy("a");
    let car = car();
    let m2 = "Load Target per Gear (Map 2)";
    let bin = changed(&xdf, &bin, &flat(m2, 194.0));
    let sources = [source(&log, &bin)];
    let i = input(&xdf, &bin, &sources, &car);
    assert!(check_limits(&i, &flat(m2, 195.0)).is_empty());
    let over = check_limits(&i, &flat(m2, 195.1));
    assert!(
        names(&over).iter().all(|l| *l == "absolute") && !over.is_empty(),
        "{over:?}"
    );
}

#[test]
fn the_least_known_field_sets_the_load_limit() {
    let up = |t: &str, by: f64| -> Vec<CellEdit> {
        flat(t, 0.0)
            .into_iter()
            .map(|e| edit(t, e.row, e.col, old(t, e.row, e.col) + by))
            .collect()
    };
    let m1 = "Load Target per Gear"; // peak 156
    let mut c = car();
    c.bottom_end = BottomEnd::Unknown;
    assert!(check_as(&c, &up(m1, 2.0)).is_empty());
    assert!(names(&check_as(&c, &up("Load Target per Gear (Map 2)", 1.0))).contains(&"absolute"));
    let mut c = car();
    c.turbo = Turbo::Stock;
    assert!(names(&check_as(&c, &up("Load Target per Gear (Map 2)", 1.0))).contains(&"absolute"));
    let mut c = car();
    c.map_sensor = MapSensor::Unknown;
    assert_eq!(names(&check_as(&c, &up(m1, 1.0))), ["profile"]);
    assert!(check_as(&c, &up(m1, -1.0)).is_empty());
    // the default profile: nothing goes up, load may go down
    let c = CarProfile::default();
    assert!(!check_as(&c, &up(m1, 1.0)).is_empty());
    assert!(check_as(&c, &up(m1, -1.0)).is_empty());
}

#[test]
fn other_fuel_or_injectors() {
    let e = [edit("Fuel Scalar", 3, 3, old("Fuel Scalar", 3, 3) * 1.02)];
    let mut c = car();
    c.injectors = Injectors::Other;
    assert_eq!(names(&check_as(&c, &e)), ["profile"]);
    let mut c = car();
    c.fuel = Fuel::EthanolBlend;
    assert_eq!(names(&check_as(&c, &e)), ["profile"]);
    let t = [edit("Timing (Main)", 9, 9, old("Timing (Main)", 9, 9) - 1.0)];
    assert_eq!(names(&check_as(&c, &t)), ["profile"]);
}

#[test]
fn one_kind_of_change() {
    let e = [
        edit("Fuel Scalar", 3, 3, old("Fuel Scalar", 3, 3) * 1.02),
        edit("Timing (Main)", 9, 9, old("Timing (Main)", 9, 9) - 1.0),
    ];
    assert_eq!(limits_of(&e), ["one_rule"]);
}

#[test]
fn raising_needs_a_log() {
    let (xdf, bin) = car_files();
    let car = car();
    let i = input(&xdf, &bin, &[], &car);
    let m2 = "Load Target per Gear (Map 2)";
    assert!(names(&check_limits(&i, &flat(m2, 191.0))).contains(&"no_evidence"));
    assert!(check_limits(&i, &flat(m2, 180.0)).is_empty());
}

#[test]
fn compared_with_the_last_approved_revision() {
    let (xdf, approved) = car_files();
    let log = healthy("a");
    let car = car();
    let t = "Fuel Scalar";
    let v = old(t, 3, 3);
    // the working bin already moved 4 % since the approved one
    let bin = changed(&xdf, &approved, &[edit(t, 3, 3, v * 1.04)]);
    let sources = [source(&log, &bin)];
    let mut i = input(&xdf, &bin, &sources, &car);
    let next = [edit(t, 3, 3, v * 1.08)];
    assert!(check_limits(&i, &next).is_empty());
    i.approved = Some(&approved);
    assert_eq!(names(&check_limits(&i, &next)), ["step"]);
    // a step hidden in the working bin is found even when another cell is edited
    let far = changed(&xdf, &approved, &[edit(t, 3, 3, v * 1.2)]);
    let mut i = input(&xdf, &far, &sources, &car);
    i.approved = Some(&approved);
    assert_eq!(
        names(&check_limits(&i, &[edit(t, 9, 9, old(t, 9, 9) * 1.01)])),
        ["step"]
    );
    // and so is a change of a table no rule may write
    let other = changed(&xdf, &approved, &[edit("Boost Ceiling", 0, 0, 30.0)]);
    let mut i = input(&xdf, &other, &sources, &car);
    i.approved = Some(&approved);
    assert_eq!(
        names(&check_limits(&i, &[edit(t, 9, 9, old(t, 9, 9) * 1.01)])),
        ["other_changes"]
    );
}
