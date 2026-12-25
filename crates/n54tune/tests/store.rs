//! The store survives crashes, notices changed files, and two processes do not get in each other's way.

mod common;

use std::fs;
use std::process::Stdio;

use common::*;
use serde_json::json;
use sha2::{Digest, Sha256};

#[test]
fn a_crash_halfway_leaves_the_last_good_state() {
    let car = Car::new("crash");
    car.create();
    let dir = car.home().join("projects/car");
    // what a crash can leave: half a temporary file, a half-made project
    fs::write(dir.join("journal/000002.abc.json.123.tmp"), "{\"format\":1,\"se").unwrap();
    fs::write(dir.join("files/abc.123.tmp"), "half").unwrap();
    fs::create_dir_all(car.home().join("projects/.NEW-1/journal")).unwrap();
    assert!(car.ok(&["project", "status"]).contains("0 log(s)"));
    car.ok(&["logs", "add", &car.path("quiet1.csv")]);

    // killed at any moment, it opens again and holds whole steps only
    for i in 0..25 {
        let log = car.dir.join(format!("k{i}.csv"));
        let mut text = fs::read_to_string(car.path("quiet1.csv")).unwrap();
        text += &format!("{}.0,2500,50,50,20,20,3,-5,0,14.5,25,92,1200,72,14.7,14.7,1,1,0,0,80,100,0,0,0,0,0,0,0\r\n", 900 + i);
        fs::write(&log, text).unwrap();
        let mut c = car.program().args(["logs", "add"]).arg(&log).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        std::thread::sleep(std::time::Duration::from_micros(i * 700));
        let _ = c.kill();
        c.wait().unwrap();
        car.ok(&["project", "status"]);
    }
    car.ok(&["logs", "add", &car.path("quiet2.csv")]);
}

#[test]
#[cfg_attr(all(windows, not(feature = "stand-ins")), ignore = "needs a stand-in for the browser or curl: --features n54tune/stand-ins")]
fn a_changed_file_is_noticed() {
    let car = Car::new("tamper");
    car.create();
    car.ok(&["logs", "add", &car.path("quiet1.csv")]);
    car.ok(&["logs", "add", &car.path("quiet2.csv")]);
    let all = car.journal();
    assert_eq!(all.len(), 3);
    let good = fs::read(&all[1]).unwrap();
    let text = String::from_utf8(good.clone()).unwrap();
    // an approval written by hand has no valid place either: every entry is hashed and chained
    fs::write(&all[1], text.replace("quiet1", "quiet9")).unwrap();
    assert!(car.fails(&["project", "status"]).contains("was changed"));
    fs::remove_file(&all[1]).unwrap();
    assert!(car.fails(&["project", "status"]).contains("missing"));
    fs::write(&all[1], &good).unwrap();
    fs::write(car.home().join("projects/car/journal/000004.0000.json"), "{}").unwrap();
    assert!(car.fails(&["project", "status"]).contains("was changed"));
    fs::remove_file(car.home().join("projects/car/journal/000004.0000.json")).unwrap();
    car.ok(&["project", "status"]);

    let files = car.home().join("projects/car/files");
    for f in fs::read_dir(&files).unwrap() {
        let f = f.unwrap().path();
        let mut data = fs::read(&f).unwrap();
        data[200] ^= 1;
        let keep = fs::read(&f).unwrap();
        fs::write(&f, &data).unwrap();
        assert!(car.fails(&["show", "Timing (Main)"]).contains("changed from outside"));
        fs::write(&f, keep).unwrap();
    }
    car.ok(&["show", "Timing (Main)"]);

    // a log that changed is left out, with a word about it
    let (_v, b) = View::start(&car);
    b.done("/api/p/car/logs", json!({ "logs": [["L1", 0], ["L2", 0]] }));
    fs::write(car.path("quiet1.csv"), "Time,RPM\n").unwrap();
    let r = b.get("/api/p/car/review").json();
    assert!(r["log_problems"][0].as_str().unwrap().contains("L1"), "{r}");
}

#[test]
fn a_newer_format_is_refused() {
    let car = Car::new("format");
    car.create();
    let one = car.journal().remove(0);
    let text = fs::read_to_string(&one).unwrap().replace("\"format\": 1", "\"format\": 2");
    // a real newer program would write a right hash
    let hash: String = Sha256::digest(&text).iter().map(|b| format!("{b:02x}")).collect();
    fs::remove_file(&one).unwrap();
    fs::write(one.with_file_name(format!("000001.{hash}.json")), text).unwrap();
    assert!(car.fails(&["project", "status"]).contains("newer"));
}

#[test]
fn two_processes() {
    let car = Car::new("two");
    car.create();
    let base = fs::read_to_string(car.path("quiet1.csv")).unwrap();
    for i in 0..12 {
        let row = format!("{}.0,2500,50,50,20,20,3,-5,0,14.5,25,92,1200,72,14.7,14.7,1,1,0,0,80,100,0,0,0,0,0,0,0\r\n", 900 + i);
        fs::write(car.dir.join(format!("p{i}.csv")), format!("{base}{row}")).unwrap();
    }
    // all at once: each adds its log or says that it was too late, and nothing is lost or doubled
    let running: Vec<_> = (0..12)
        .map(|i| car.program().args(["logs", "add"]).arg(car.dir.join(format!("p{i}.csv"))).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap())
        .collect();
    let mut added = 0;
    for c in running {
        let o = c.wait_with_output().unwrap();
        if o.status.success() {
            added += 1;
        } else {
            let e = String::from_utf8(o.stderr).unwrap();
            assert!(e.contains("changed meanwhile"), "{e}");
        }
    }
    assert!(added >= 1);
    assert_eq!(car.journal().len(), added + 1);
    assert!(car.ok(&["project", "status"]).contains(&format!("{added} log(s)")));
}

/// What only a person may do is refused through a pipe.
#[test]
fn a_pipe_is_no_person() {
    let car = Car::new("pipe");
    car.create();
    let said = car.ok(&["run", "load_target", "--slot", "2", "--peak-load", "186"]);
    assert!(said.contains("r1 proposed"), "{said}");
    let before = car.journal().len();
    for args in [&["approve", "1"][..], &["reject", "1"]] {
        assert!(car.fails(args).contains("person at a terminal"), "{args:?}");
    }
    assert_eq!(car.journal().len(), before);
}

/// What only a person may do needs a terminal and the exact words.
#[test]
#[cfg_attr(windows, ignore = "there is no `script` on Windows to make a terminal with")]
fn the_terminal() {
    let car = Car::new("terminal");
    car.create();
    car.ok(&["logs", "add", &car.path("knock1.csv"), &car.path("knock2.csv"), "-r", "0"]);
    {
        let (_v, b) = View::start(&car);
        b.done("/api/p/car/profile", profile());
        b.done("/api/p/car/logs", json!({ "logs": [["L1", 0], ["L2", 0]] }));
    }
    car.ok(&["run", "timing"]);
    let out = car.path("out");
    for args in [&["approve", "1"][..], &["reject", "1"], &["approve", "1", "--override-limits"]] {
        assert!(car.fails(args).contains("person at a terminal"), "{args:?}");
    }
    let Some(said) = car.at_terminal(&["approve", "1"], "yes") else { return };
    assert!(said.contains("not confirmed"), "{said}");
    let said = car.at_terminal(&["approve", "1"], "approve r1").unwrap();
    assert!(said.contains("r1 approved"), "{said}");
    assert!(car.fails(&["export", "1", "--to", &out]).contains("person at a terminal"));
    let said = car.at_terminal(&["export", "1", "--to", &out], "export r1").unwrap();
    assert!(said.contains("Written") && said.contains("checksum"), "{said}");

    // back to the start adds timing: against the limits, only with an override, marked for good
    assert!(car.ok(&["rollback", "0"]).contains("Not proposed"));
    assert!(car.fails(&["rollback", "0", "--override-limits"]).contains("person at a terminal"));
    let said = car.at_terminal(&["rollback", "0", "--override-limits"], "propose r0 against the limits").unwrap();
    assert!(said.contains("r2 proposed"), "{said}");
    let (_v, b) = View::start(&car);
    let page = b.get("/api/p/car/r/2").json();
    assert!(!page["problems"].as_array().unwrap().is_empty());
    let r = b.post("/api/p/car/r/2/approve", json!({ "bin": page["revision"]["bin"] }));
    assert_eq!(r.status, 422, "{}", r.body);
    assert!(car.at_terminal(&["approve", "2"], "approve r2").unwrap().contains("not approved"));
    let said = car.at_terminal(&["approve", "2", "--override-limits"], "approve r2 against the limits").unwrap();
    assert!(said.contains("LIMITS SWITCHED OFF"), "{said}");
    assert!(b.get("/api/p/car/r/2").json()["revision"]["override"]["keys"].as_array().is_some_and(|k| !k.is_empty()));
    let said = car.at_terminal(&["export", "2", "--to", &out], "export r2").unwrap();
    assert!(said.contains("LIMITS WERE SWITCHED OFF") && said.contains("Written"), "{said}");
    let back = fs::read(car.path("out/IKM0S_car_r2.bin")).unwrap();
    assert_eq!(back, fs::read(car.bin()).unwrap(), "byte for byte the first bin");
}
