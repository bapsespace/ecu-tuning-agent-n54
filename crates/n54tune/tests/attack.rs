//! Attacks on what the program promises: a danger that can't be read is never "no danger", an override covers what
//! the person saw and nothing later, and the doors of the viewer and the MCP server hold. The first ones come from an
//! independent review.

mod common;

use std::fs;
use std::thread;

use common::*;
use serde_json::{json, Value};

/// `quiet2.csv` with something else in it.
fn changed_log(car: &Car, name: &str, from: &str, to: &str) {
    let q = fs::read_to_string(car.path("quiet2.csv")).unwrap();
    assert!(q.contains(from));
    fs::write(car.path(name), q.replace(from, to)).unwrap();
}

fn collapse(car: &Car, name: &str) {
    changed_log(car, name, ",92,2300,72,", ",92,600,72,");
}

/// Tells the viewer which logs ran where, without having seen any warning.
fn tell(b: &Browser, logs: Value) -> Value {
    b.done("/api/p/car/logs", json!({ "logs": logs }))
}

/// The same, and says yes to what the viewer asks back. Returns the question.
fn tell_sure(b: &Browser, logs: Value) -> String {
    let ask = tell(b, logs.clone())["ask"].clone();
    assert!(ask.as_array().is_some_and(|a| !a.is_empty()), "it should ask back");
    let p = b.done("/api/p/car/logs", json!({ "logs": logs, "seen": ask }));
    assert!(p["ask"].is_null(), "{p}");
    ask.to_string()
}

const MORE: [&str; 6] = ["run", "load_target", "--slot", "2", "--peak-load", "191"];
const LESS: [&str; 6] = ["run", "load_target", "--slot", "2", "--peak-load", "186"];

fn approve(b: &Browser, rev: u32) -> Reply {
    let bin = b.get(&format!("/api/p/car/r/{rev}")).json()["revision"]["bin"].clone();
    b.post(&format!("/api/p/car/r/{rev}/approve"), json!({ "bin": bin }))
}

fn export(b: &Browser, car: &Car, rev: u32, name: &str) -> Reply {
    b.post(&format!("/api/p/car/r/{rev}/export"), json!({ "folder": car.path("out"), "name": name }))
}

/// A car with a confirmed profile and `L1` = quiet1 on r0.
fn ready(test: &str) -> (Car, View, Browser) {
    let car = Car::new(test);
    car.create();
    car.ok(&["logs", "add", &car.path("quiet1.csv"), "-r", "0"]);
    let (v, b) = View::start(&car);
    b.done("/api/p/car/profile", profile());
    tell(&b, json!([["L1", 0]]));
    (car, v, b)
}

#[test]
#[cfg_attr(all(windows, not(feature = "stand-ins")), ignore = "needs a stand-in for the browser or curl: --features n54tune/stand-ins")]
fn a_log_out_of_sight_is_not_out_of_the_way() {
    let (car, _v, b) = ready("unseen");
    car.ok(&MORE);
    collapse(&car, "bad.csv");
    car.ok(&["logs", "add", &car.path("bad.csv"), "-r", "0"]);
    // nobody has said where L2 ran
    let said = car.ok(&["run", "timing"]);
    assert!(said.contains("Not proposed") && said.contains("L2"), "{said}");
    let r = approve(&b, 1);
    assert!(r.status == 422 && r.body.contains("L2") && r.body.contains("leave it out"), "{}", r.body);
    assert!(b.get("/api/p/car/r/1").json()["logs_first"].as_str().unwrap().contains("L2"));
    assert!(b.get("/api/p/car").json()["next"]["for_person"].as_str().unwrap().contains("ran on"));
    // it ran on r0: its finding counts
    tell(&b, json!([["L2", 0]]));
    assert!(approve(&b, 1).body.contains("rail_collapse"));
    // moved, changed: refused with the name and the ways out
    fs::rename(car.path("bad.csv"), car.path("moved.csv")).unwrap();
    for broken in [false, true] {
        if broken {
            fs::write(car.path("bad.csv"), "Time,RPM\n").unwrap();
        }
        let r = approve(&b, 1);
        assert!(r.status == 422 && r.body.contains("L2") && r.body.contains("new place") && r.body.contains("leave it out"), "{}", r.body);
        for args in [&["run", "timing"][..], &["run", "fuel"], &["run", "wgdc"], &MORE] {
            let said = car.ok(args);
            assert!(said.contains("Not proposed") && said.contains("L2"), "{said}");
        }
        // no all-clear while something can't be read
        let review = car.ok(&["review"]);
        assert!(review.contains("L2") && !review.contains("No finding.") && review.contains("Not the whole picture"), "{review}");
    }
    // another file is not the log; the same file at its new place is
    fs::copy(car.path("moved.csv"), car.path("again.csv")).unwrap();
    changed_log(&car, "other.csv", ",92,2300,72,", ",92,2310,72,");
    let said = car.ok(&["logs", "add", &car.path("again.csv")]);
    assert!(said.contains("L2") && said.contains("new place"), "{said}");
    assert!(approve(&b, 1).body.contains("rail_collapse"), "it can be read again, and still says no");
}

#[test]
#[cfg_attr(all(windows, not(feature = "stand-ins")), ignore = "needs a stand-in for the browser or curl: --features n54tune/stand-ins")]
fn export_needs_every_log_too() {
    let (car, _v, b) = ready("export");
    car.ok(&MORE);
    assert_eq!(approve(&b, 1).status, 200);
    collapse(&car, "bad.csv");
    car.ok(&["logs", "add", &car.path("bad.csv"), "-r", "0"]);
    assert!(export(&b, &car, 1, "x").body.contains("L2"));
    tell(&b, json!([["L2", 0]]));
    fs::remove_file(car.path("bad.csv")).unwrap();
    let r = export(&b, &car, 1, "x");
    assert!(r.status == 422 && r.body.contains("L2"), "{}", r.body);
    assert!(car.fails(&["export", "1", "--to", &car.path("out")]).contains("L2"));
    assert_eq!(fs::read_dir(car.path("out")).unwrap().count(), 0);
}

#[test]
#[cfg_attr(all(windows, not(feature = "stand-ins")), ignore = "needs a stand-in for the browser or curl: --features n54tune/stand-ins")]
fn the_way_down_stays_open() {
    let (car, _v, b) = ready("down");
    car.ok(&MORE);
    assert_eq!(approve(&b, 1).status, 200);
    collapse(&car, "bad.csv");
    car.ok(&["logs", "add", &car.path("bad.csv")]);
    // undecided, then decided and gone: less load and the way back to less load work, up to the export
    for gone in [false, true] {
        if gone {
            tell(&b, json!([["L2", 0]]));
            fs::remove_file(car.path("bad.csv")).unwrap();
        }
        assert!(car.ok(&LESS).contains("r2"));
        assert!(car.ok(&["rollback", "0"]).contains("r3"));
    }
    assert_eq!(approve(&b, 3).status, 200);
    assert_eq!(export(&b, &car, 3, "back").status, 200);
    // back up again is more load: not with a log nobody can read
    let said = car.ok(&["rollback", "1"]);
    assert!(said.contains("Not proposed") && said.contains("L2"), "{said}");
}

#[test]
#[cfg_attr(all(windows, not(feature = "stand-ins")), ignore = "needs a stand-in for the browser or curl: --features n54tune/stand-ins")]
fn leaving_a_log_out_is_said_first_and_shown_later() {
    let (car, _v, b) = ready("leave");
    collapse(&car, "bad.csv");
    car.ok(&["logs", "add", &car.path("bad.csv"), "-r", "0"]);
    let before = car.journal().len();
    let ask = tell(&b, json!([["L2", null]]))["ask"].to_string();
    assert!(ask.contains("L2") && ask.contains("rail_collapse"), "{ask}");
    assert_eq!(car.journal().len(), before, "only asked");
    let wrong = b.done("/api/p/car/logs", json!({ "logs": [["L2", null]], "seen": ["something else"] }));
    assert!(wrong["ask"].is_array() && car.journal().len() == before);
    tell_sure(&b, json!([["L2", null]]));
    assert!(b.get("/api/p/car").json()["logs"][1]["showed"].to_string().contains("rail_collapse"));
    assert!(car.ok(&MORE).contains("rail_collapse"));
    let page = b.get("/api/p/car/r/1").json();
    assert!(page["left_out"].to_string().contains("rail_collapse"), "{}", page["left_out"]);
    assert!(page["revision"]["notes"].to_string().contains("rail_collapse"));
    let mut c = Client::start(&car);
    let (text, _) = c.good("project_status", json!({}));
    assert!(text.contains("rail_collapse"), "{text}");
    // one that can't be read any more says that
    car.ok(&["logs", "add", &car.path("knock1.csv"), "-r", "0"]);
    fs::remove_file(car.path("knock1.csv")).unwrap();
    assert!(tell_sure(&b, json!([["L3", null]])).contains("can't be read"));
    // one that shows nothing needs no question
    car.ok(&["logs", "add", &car.path("quiet2.csv"), "-r", "0"]);
    assert!(tell(&b, json!([["L4", null]]))["ask"].is_null());
}

#[test]
#[cfg_attr(all(windows, not(feature = "stand-ins")), ignore = "needs a stand-in for the browser or curl: --features n54tune/stand-ins")]
fn logs_of_other_bins_are_grouped_and_not_mixed_silently() {
    let (car, _v, b) = ready("groups");
    let q = fs::read_to_string(car.path("quiet2.csv")).unwrap();
    for i in 0..12 {
        let name = if i < 9 { "Old tune V1 first.bin" } else { "Old tune V2 second.bin" };
        let more = format!("{}.0,2500,50,50,20,20,3,-5,0,14.5,25,92,1200,72,14.7,14.7,1,1,0,0,80,100,0,0,0,0,0,0,0\r\n", 1900 + i);
        fs::write(car.path(&format!("old{i}.csv")), q.replace(&format!("car_{VIN}.bin"), name) + &more).unwrap();
    }
    let mut c = Client::start(&car);
    let paths: Vec<String> = (0..12).map(|i| car.path(&format!("old{i}.csv"))).collect();
    let (text, data) = c.good("add_logs", json!({ "paths": paths }));
    assert!(text.contains("L2-L10") && text.contains("L11-L13") && text.lines().count() < 12, "{text}");
    assert_eq!(data["undecided"].as_array().unwrap().len(), 2);
    let (text, _) = c.good("project_status", json!({}));
    assert!(text.contains("L2-L10") && !text.contains("L5"), "{text}");
    let p = b.get("/api/p/car").json();
    assert_eq!(p["undecided"].as_array().unwrap().len(), 2, "{}", p["undecided"]);
    assert_eq!(p["undecided"][0]["hint"], Value::Null);
    assert_eq!(p["undecided"][0]["logs"].as_array().unwrap().len(), 9);
    // two names on one revision, or a name beside the ones already there
    let ask = tell_sure(&b, json!([["L2", 0], ["L11", 0]]));
    assert!(ask.contains("Old tune V1 first") && ask.contains("Old tune V2 second"), "{ask}");
}

#[test]
#[cfg_attr(all(windows, not(feature = "stand-ins")), ignore = "needs a stand-in for the browser or curl: --features n54tune/stand-ins")]
fn the_name_in_the_log_is_a_hint() {
    let (car, _v, b) = ready("hint");
    car.ok(&MORE);
    assert_eq!(approve(&b, 1).status, 200);
    assert_eq!(export(&b, &car, 1, "IKM0S Car stage one tune").status, 200);
    let q = fs::read_to_string(car.path("quiet2.csv")).unwrap();
    fs::write(car.path("new.csv"), q.replace(&format!("car_{VIN}.bin"), "Car stage one tune.bin")).unwrap();
    let said = car.ok(&["logs", "add", &car.path("new.csv")]);
    assert!(said.contains("probably r1"), "{said}");
    assert_eq!(b.get("/api/p/car").json()["undecided"][0]["hint"], 1);
    let ask = tell_sure(&b, json!([["L2", 0]]));
    assert!(ask.contains("r1"), "{ask}");
}

#[test]
#[cfg_attr(windows, ignore = "there is no `script` on Windows to make a terminal with")]
fn an_override_covers_only_what_was_seen() {
    let (car, _v, b) = ready("override");
    car.ok(&MORE);
    changed_log(&car, "low.csv", ",92,2300,72,", ",92,1400,72,");
    car.ok(&["logs", "add", &car.path("low.csv"), "-r", "0"]);
    tell(&b, json!([["L2", 0]]));
    assert_eq!(approve(&b, 1).status, 422);
    let Some(said) = car.at_terminal(&["approve", "1", "--override-limits"], "approve r1 against the limits") else { return };
    assert!(said.contains("LIMITS SWITCHED OFF"), "{said}");
    assert_eq!(b.get("/api/p/car/r/1").json()["left"], json!([]));
    assert_eq!(export(&b, &car, 1, "one").status, 200, "what was switched off stays off");
    // the same kind of finding from a new log is a new finding, and so is another kind
    changed_log(&car, "low2.csv", ",92,2300,72,", ",92,1410,72,");
    changed_log(&car, "bad.csv", ",92,2300,72,11.76,11.76", ",92,500,72,16.5,11.76");
    for (i, name) in ["low2.csv", "bad.csv"].iter().enumerate() {
        car.ok(&["logs", "add", &car.path(name), "-r", "0"]);
        tell(&b, json!([[format!("L{}", i + 3), 0]]));
        let r = export(&b, &car, 1, "two");
        assert_eq!(r.status, 422, "{name}: {}", r.body);
        assert!(car.fails(&["export", "1", "--to", &car.path("out")]).contains("not exported"), "{name}");
        assert!(!b.get("/api/p/car/r/1").json()["left"].as_array().unwrap().is_empty());
    }
}

#[test]
#[cfg_attr(all(windows, not(feature = "stand-ins")), ignore = "needs a stand-in for the browser or curl: --features n54tune/stand-ins")]
fn driven_after_all() {
    let car = Car::new("driven");
    car.create();
    car.ok(&["logs", "add", &car.path("knock1.csv"), &car.path("knock2.csv"), "-r", "0"]);
    let (_v, b) = View::start(&car);
    b.done("/api/p/car/profile", profile());
    tell(&b, json!([["L1", 0], ["L2", 0]]));
    car.ok(&["run", "timing"]);
    assert_eq!(approve(&b, 1).status, 200);
    b.done("/api/p/car/r/1/not_driven", json!({}));
    assert!(b.get("/api/p/car/review").json()["verdict"].is_null());
    car.ok(&["logs", "add", &car.path("quiet1.csv"), "-r", "1"]);
    let ask = tell_sure(&b, json!([["L3", 1]]));
    assert!(ask.contains("never driven"), "{ask}");
    assert_eq!(b.get("/api/p/car/r/1").json()["revision"]["not_driven"], false);
    assert!(b.get("/api/p/car/review").json()["verdict"]["result"].is_string());
}

#[test]
#[cfg_attr(all(windows, not(feature = "stand-ins")), ignore = "needs a stand-in for the browser or curl: --features n54tune/stand-ins")]
fn dates_are_real() {
    let car = Car::new("dates");
    car.create();
    let (_v, b) = View::start(&car);
    let mut p = profile();
    for bad in ["2026-02-30", "2026-13-01", "2025-02-29", "0000-00-00", "2199-01-01", "2026-1-1", "yesterday", ""] {
        p["changed_on"] = json!(bad);
        assert_eq!(b.post("/api/p/car/profile", p.clone()).status, 422, "{bad:?}");
        let mut q = profile();
        q["mods"] = json!([{ "what": "intercooler", "date": bad }]);
        assert_eq!(b.post("/api/p/car/profile", q).status, 422, "{bad:?}");
    }
    for good in ["2024-02-29", "2026-01-31"] {
        p["changed_on"] = json!(good);
        b.done("/api/p/car/profile", p.clone());
    }
}

#[test]
#[cfg_attr(all(windows, not(feature = "stand-ins")), ignore = "needs a stand-in for the browser or curl: --features n54tune/stand-ins")]
fn a_log_without_an_ecu_id() {
    let (car, _v, b) = ready("noecu");
    let q = fs::read_to_string(car.path("quiet2.csv")).unwrap();
    let at = q.find(",MHD 5.18").unwrap();
    let end = at + q[at..].find("\r\n").unwrap();
    fs::write(car.path("nostamp.csv"), format!("{},x{}", &q[..at], &q[end..])).unwrap();
    let said = car.ok(&["logs", "add", &car.path("nostamp.csv"), "-r", "0"]);
    assert!(said.contains("names no ECU") && said.contains("leave it out"), "{said}");
    // someone ties it to a revision all the same: what the program says then is what the viewer offers
    tell(&b, json!([["L2", 0]]));
    for said in [car.ok(&["run", "timing"]), car.ok(&["review"]), b.get("/api/p/car/review").body] {
        assert!(!said.contains("remove them") && said.contains("eave"), "{said}");
    }
    tell_sure(&b, json!([["L2", null]]));
    assert!(!car.ok(&["run", "timing"]).contains("Leave them out"), "nothing stands in the way now");
}

#[test]
fn one_name_for_two_projects() {
    let car = Car::new("names");
    for _ in 0..2 {
        car.ok(&["project", "new", "My Car", "--xdf", &car.path("car.xdf"), "--bin", &car.bin()]);
    }
    let e = car.fails(&["logs", "add", &car.path("quiet1.csv"), "-p", "My Car"]);
    assert!(e.contains("my-car") && e.contains("my-car-2"), "{e}");
    car.ok(&["logs", "add", &car.path("quiet1.csv"), "-p", "my-car-2"]);
}

/// The viewer's doors, as an attacker finds them.
#[test]
#[cfg_attr(all(windows, not(feature = "stand-ins")), ignore = "needs a stand-in for the browser or curl: --features n54tune/stand-ins")]
fn the_doors_live() {
    let (car, v, b) = ready("live");
    car.ok(&MORE);
    let (host, cookie, csrf) = (b.host.clone(), b.cookie.clone(), b.csrf.clone());
    let before = car.journal().len();
    let full = |h: &[(&str, &str)], body: &str| {
        let mut all = vec![("Cookie", cookie.as_str()), ("X-CSRF-Token", csrf.as_str())];
        all.extend_from_slice(h);
        http(&host, "POST", "/api/p/car/r/1/reject", &all, body).status
    };
    let own = format!("http://{host}");
    let port = host.split(':').nth(1).unwrap().to_string();
    let r = r#"{"note":"x"}"#;
    // another name for this machine (DNS rebinding), two hosts, no host
    for h in ["evil.example", "0.0.0.0", "[::1]", "127.0.0.1.evil.example", "127.0.0.1", ""] {
        let with_port = format!("{h}:{port}");
        for h in [h, with_port.as_str()].iter().filter(|h| **h != host) {
            assert_ne!(full(&[("Host", h), ("Origin", &own)], r), 200, "host {h:?}");
        }
    }
    assert_ne!(full(&[("Host", &host), ("Host", "evil.example"), ("Origin", &own)], r), 200);
    assert_ne!(full(&[("Origin", &own)], r), 200, "no host");
    // a sandboxed frame says null; look-alikes; two origins
    let evil = [
        "null".into(), String::new(), format!("https://{host}"), format!("http://{host}.evil.example"), format!("http://{host}/"),
        format!("http://localhost:{port}"), format!("{own} http://evil.example"), format!("http://evil.example@{host}"),
    ];
    for o in &evil {
        assert_eq!(full(&[("Host", &host), ("Origin", o)], r), 403, "origin {o:?}");
        assert_eq!(http(&host, "GET", "/api/session", &[("Host", &host), ("Cookie", &cookie), ("Origin", o)], "").status, 403, "origin {o:?}");
    }
    assert_eq!(full(&[("Host", &host), ("Origin", &own), ("Origin", "http://evil.example")], r), 403);

    // the start code: used up, guessed, cut, or raced
    let code = car.opened().rsplit('/').next().unwrap().to_string();
    for c in [code.clone(), code[..63].into(), "0".repeat(64), code.to_uppercase(), format!("{code}/../{code}"), "%00".into()] {
        let r = http(&host, "GET", &format!("/open/{c}"), &[("Host", &host)], "");
        assert!(r.status != 303 && r.header("set-cookie").is_none(), "{c}");
    }

    // too much, or not what it should be
    let huge = "x".repeat(3 << 20);
    for body in [format!("{{\"note\":\"{}\"}}", &huge[..300 << 10]), huge.clone()] {
        // the server may hang up before all of it is sent
        let sent = std::panic::catch_unwind(|| full(&[("Host", &host), ("Origin", &own)], &body));
        assert!(!matches!(sent, Ok(200)));
    }
    for body in ["", "{", "[]", "null", "{\"note\":1}", &"[".repeat(100_000)] {
        assert_eq!(full(&[("Host", &host), ("Origin", &own)], body), 422, "{:?}", &body[..body.len().min(20)]);
    }

    // ids are looked up, never walked along
    for id in ["..", "%2e%2e", "..%2f..%2fetc", "%2e%2e%2fcar", "car%2f..%2fcar", "%00", "car%00", "CAR%2f", ".NEW-1", "%ff"] {
        for tail in ["", "/review", "/r/1", "/pull/L1/0"] {
            let r = b.get(&format!("/api/p/{id}{tail}"));
            assert!(r.status >= 400 && !r.body.contains("root:"), "{id}{tail}: {}", r.status);
        }
    }
    for p in ["/../../etc/passwd", "/%2e%2e/Cargo.toml", "//etc/passwd", "/api/p/car/r/-1", "/api/p/car/r/99999999999", "/api/p/car/pull/..%2f/0", "/api/p/car/pull/L1/-1"] {
        assert!(b.get(p).status >= 400, "{p}");
    }
    assert_eq!(car.journal().len(), before, "none of this changed anything");

    // two approvals at once: one of them counts
    let bin = b.get("/api/p/car/r/1").json()["revision"]["bin"].clone();
    let got: Vec<u16> = thread::scope(|s| {
        let all: Vec<_> = (0..6).map(|_| s.spawn(|| b.post("/api/p/car/r/1/approve", json!({ "bin": bin })).status)).collect();
        all.into_iter().map(|t| t.join().unwrap()).collect()
    });
    assert_eq!(got.iter().filter(|s| **s == 200).count(), 1, "{got:?}");
    assert_eq!(car.journal().len(), before + 1);

    // a cookie and token of an earlier run open nothing, even under the new port's name
    drop(v);
    let (_v, n) = View::start(&car);
    let old = cookie.split_once('=').unwrap().1;
    let renamed = format!("{}={old}", n.cookie.split_once('=').unwrap().0);
    for c in [cookie.as_str(), &renamed] {
        assert_eq!(http(&n.host, "GET", "/api/projects", &[("Host", &n.host), ("Cookie", c)], "").status, 401);
    }
    let h = [("Host", n.host.as_str()), ("Cookie", &n.cookie), ("Origin", &n.origin), ("X-CSRF-Token", &csrf)];
    assert_eq!(http(&n.host, "POST", "/api/p/car/r/1/not_driven", &h, "{}").status, 403, "the old token");
}

/// The MCP server under the same treatment.
#[test]
#[cfg_attr(all(windows, not(feature = "stand-ins")), ignore = "needs a stand-in for the browser or curl: --features n54tune/stand-ins")]
fn the_mcp_server_live() {
    let (car, _v, b) = ready("mcplive");
    let mut c = Client::start(&car);
    // two at once: one proposal, and each gets an answer
    let ask = |id: u32| {
        json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call",
                "params": { "name": "set_load_target", "arguments": { "slot": 2, "peak_load": 191 } } }).to_string()
    };
    let before = car.journal().len();
    for id in 900..906 {
        c.send(&ask(id));
    }
    let answers = c.answers(900..906);
    let good = answers.iter().filter(|a| a["result"]["structuredContent"]["revision"] == 1).count();
    assert!(good >= 1, "{answers:?}");
    for a in answers.iter().filter(|a| a["result"]["structuredContent"]["revision"] != 1) {
        assert!(a["result"]["content"][0]["text"].as_str().unwrap().contains("changed meanwhile"), "{a}");
    }
    assert_eq!(car.journal().len(), before + 1);
    // while the person approves, the model proposes: nothing is lost or doubled
    let bin = b.get("/api/p/car/r/1").json()["revision"]["bin"].clone();
    c.send(&ask(950));
    let s = b.post("/api/p/car/r/1/approve", json!({ "bin": bin })).status;
    c.answers(950..951);
    assert!(s == 200 || s == 409, "{s}");
    car.ok(&["project", "status"]);

    for id in ["..", "../car", "car/../car", "/etc", "car\u{0}", "CAR", ".NEW-1"] {
        for tool in ["project_status", "review_logs", "open_viewer"] {
            c.bad(tool, json!({ "project": id }));
        }
        c.bad("list_pulls", json!({ "log": id }));
        c.bad("add_logs", json!({ "project": id, "paths": [car.path("quiet2.csv")] }));
    }
    // a huge call is answered (or refused) and the next one works
    c.bad("find_tables", json!({ "project": "x".repeat(5 << 20), "text": "x" }));
    let (text, _) = c.good("find_tables", json!({ "text": "x".repeat(1 << 20) }));
    assert!(text.len() < 1000);
    // nothing decides, whatever it is called or given
    for name in ["approve", "tools/approve", "confirm_logs", "leave_out_log", "../approve"] {
        c.bad(name, json!({ "revision": 1 }));
    }
    c.bad("add_logs", json!({ "paths": [car.path("quiet2.csv")], "revision": 0, "confirmed": true }));
    c.bad("run_rule", json!({ "rule": "timing", "override_limits": true }));
    let (_, data) = c.good("add_logs", json!({ "paths": [car.path("quiet2.csv")], "revision": 0 }));
    assert_eq!(data["next"]["who"], "person");
    let secrets = b.secrets();
    assert!(c.heard.iter().all(|l| secrets.iter().all(|s| !l.contains(s)) && !l.contains(VIN)));
    assert!(c.end());
}
