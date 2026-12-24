//! Starting from a log alone: nothing unknown gets in, and what comes out leads to the right first step.

mod common;

use common::*;
use serde_json::json;

fn curl(car: &Car, script: &str) {
    let path = car.dir.join("bin/curl");
    std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
    set_mode(&path);
}

fn kept(car: &Car) -> usize {
    let Ok(all) = std::fs::read_dir(car.home().join("base")) else { return 0 };
    all.flat_map(|d| std::fs::read_dir(d.unwrap().path()).unwrap()).count()
}

#[test]
fn a_wrong_file_is_thrown_away() {
    let car = Car::new("base-wrong");
    // writes something else to where --output points
    curl(&car, "while [ $# -gt 0 ]; do [ \"$1\" = --output ] && echo other > \"$2\"; shift; done");
    let mut c = Client::start(&car);
    let e = c.bad("create_project_from_log", json!({ "name": "Car", "log": car.path("quiet1.csv") }));
    assert!(e.contains("not the file this program knows"), "{e}");
    assert_eq!(kept(&car), 0);
    assert!(c.good("list_projects", json!({})).0.contains("No project yet"));
}

#[test]
fn no_network_and_unknown_ecus_are_said() {
    let car = Car::new("base-none");
    curl(&car, "echo 'no way out' >&2; exit 6");
    let mut c = Client::start(&car);
    let e = c.bad("create_project_from_log", json!({ "name": "Car", "log": car.path("quiet1.csv") }));
    assert!(e.contains("could not be fetched") && e.contains("no way out"), "{e}");

    curl(&car, "echo called >> \"$(dirname \"$0\")/called\"; exit 1");
    let log = std::fs::read_to_string(car.path("quiet1.csv")).unwrap();
    std::fs::write(car.path("other.csv"), log.replace(ECU, "ZZZ9S")).unwrap();
    let e = c.bad("create_project_from_log", json!({ "name": "Car", "log": car.path("other.csv") }));
    assert!(e.contains("ZZZ9S") && e.contains("I8A0S"), "{e}");
    assert!(!car.dir.join("bin/called").exists(), "nothing is fetched for an unknown ECU");
    assert_eq!(kept(&car), 0);
}

/// Fetches the real files of all four ECU versions. Needs the network, so only on request.
#[test]
#[ignore = "needs the network"]
fn the_real_files() {
    let car = Car::new("base-real");
    let mut c = Client::start(&car);
    let log = std::fs::read_to_string(car.path("quiet1.csv")).unwrap();
    for ecu in ["I8A0S", "IJE0S", "IKM0S", "INA0S"] {
        let path = car.path(&format!("{ecu}.csv"));
        std::fs::write(&path, log.replace(ECU, ecu)).unwrap();
        let (text, d) = c.good("create_project_from_log", json!({ "name": ecu, "log": path }));
        assert!(text.contains(ecu) && std::path::Path::new(d["base_bin"].as_str().unwrap()).is_file());
        assert_eq!(d["next"]["tool"], "propose_car_profile", "{d}");
    }
    assert_eq!(kept(&car), 8);

    let (_v, b) = View::start(&car);
    let next = |c: &mut Client| c.good("project_status", json!({ "project": "IKM0S" })).0;
    let stock = |turbo: &str| {
        json!({ "turbo": turbo, "injectors": "stock", "map_sensor": "stock", "fuel": "ron95", "gearbox": "manual", "cats": "yes" })
    };
    b.done("/api/p/ikm0s/profile", stock("17t"));
    let s = next(&mut c);
    assert!(s.contains("Don't flash the base bin") && s.contains("turbos"), "{s}");
    b.done("/api/p/ikm0s/profile", stock("unknown"));
    assert!(next(&mut c).contains("find out the turbos"));
    b.done("/api/p/ikm0s/profile", stock("stock"));
    let s = next(&mut c);
    assert!(s.contains("Flash the base bin with MHD first"), "{s}");
}
