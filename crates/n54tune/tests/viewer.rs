//! The viewer's doors, and that its decisions go through the limits.

mod common;

use common::*;
use serde_json::json;

const GETS: [&str; 9] = [
    "/", "/app.js", "/graph.js", "/style.css", "/api/session", "/api/projects", "/api/p/car", "/api/p/car/review", "/api/p/car/r/1",
];
const POSTS: [&str; 6] = [
    "/api/p/car/profile", "/api/p/car/logs", "/api/p/car/r/1/approve", "/api/p/car/r/1/reject", "/api/p/car/r/1/export", "/api/p/car/r/1/not_driven",
];

#[test]
#[cfg_attr(all(windows, not(feature = "stand-ins")), ignore = "needs a stand-in for the browser or curl: --features n54tune/stand-ins")]
fn doors_are_shut() {
    let car = Car::new("doors");
    car.create();
    car.ok(&["logs", "add", &car.path("knock1.csv"), &car.path("knock2.csv"), "-r", "0"]);
    let (_v, b) = View::start(&car);
    b.done("/api/p/car/profile", profile());
    b.done("/api/p/car/logs", json!({ "logs": [["L1", 0], ["L2", 0]] }));
    car.ok(&["run", "timing"]);
    let before = car.journal().len();
    let (host, cookie, origin, csrf) = (b.host.as_str(), b.cookie.as_str(), b.origin.as_str(), b.csrf.as_str());
    let port = host.split(':').nth(1).unwrap();
    let ask = |m: &str, p: &str, h: &[(&str, &str)]| http(host, m, p, h, "{}").status;

    for p in GETS {
        assert_eq!(b.get(p).status, 200, "{p}");
        assert_eq!(ask("GET", p, &[("Host", host)]), 401, "{p} without cookie");
        assert_eq!(ask("GET", p, &[("Host", host), ("Cookie", "n54tune=1")]), 401, "{p} with a wrong cookie");
        assert_eq!(ask("GET", p, &[("Host", host), ("Cookie", &format!("n54tune_{port}={}", "0".repeat(64)))]), 401);
        for bad in ["evil.example", &format!("evil.example:{port}"), &format!("localhost:{port}"), "127.0.0.1"] {
            assert_eq!(ask("GET", p, &[("Host", bad), ("Cookie", cookie)]), 403, "{p} from {bad}");
        }
        assert_eq!(ask("GET", p, &[("Host", host), ("Cookie", cookie), ("Origin", "http://evil.example")]), 403);
    }
    for p in POSTS {
        let good = [("Host", host), ("Cookie", cookie), ("Origin", origin), ("X-CSRF-Token", csrf)];
        for leave in 1..4 {
            let some: Vec<_> = good.iter().enumerate().filter(|(i, _)| *i != leave).map(|(_, h)| *h).collect();
            let s = ask("POST", p, &some);
            assert!(s == 401 || s == 403, "{p} without {}: {s}", good[leave].0);
        }
        for (i, bad) in [(0, "evil.example"), (2, "null"), (2, "http://127.0.0.1:1"), (2, "https://evil.example"), (3, "x"), (3, "")] {
            let mut h = good;
            h[i].1 = bad;
            assert_eq!(ask("POST", p, &h), 403, "{p} with {} {bad}", good[i].0);
        }
        assert_ne!(b.get(p).status, 200, "{p} must not work as GET");
    }
    for m in ["PUT", "DELETE", "OPTIONS", "PATCH"] {
        assert_eq!(ask(m, "/api/projects", &[("Host", host), ("Cookie", cookie)]), 405);
    }
    assert_eq!(car.journal().len(), before, "none of this changed anything");

    // the start address works once
    let address = car.opened();
    let path = address.split_once(host).unwrap().1;
    assert_eq!(ask("GET", path, &[("Host", host)]), 401);
    assert_eq!(ask("GET", "/open/x", &[("Host", host)]), 401);

    let r = b.get("/");
    let csp = r.header("content-security-policy").unwrap();
    assert!(csp.contains("default-src 'none'") && !csp.contains("unsafe") && !csp.contains("http"));
    assert_eq!(r.header("x-content-type-options"), Some("nosniff"));
    assert_eq!(r.header("access-control-allow-origin"), None);
    for p in ["/", "/app.js", "/graph.js", "/style.css"] {
        let t = b.get(p).body.replace("http://www.w3.org/2000/svg", "");
        assert!(!t.contains("http://") && !t.contains("https://") && !t.contains("innerHTML"), "{p} reaches outside or writes HTML");
        assert!(!t.contains(csrf));
    }
}

#[test]
#[cfg_attr(all(windows, not(feature = "stand-ins")), ignore = "needs a stand-in for the browser or curl: --features n54tune/stand-ins")]
fn decisions() {
    let car = Car::new("decisions");
    car.create();
    car.ok(&["logs", "add", &car.path("knock1.csv"), &car.path("knock2.csv")]);
    let (_v, b) = View::start(&car);
    b.done("/api/p/car/profile", profile());
    assert_eq!(b.post("/api/p/car/profile", json!({ "turbo": "rocket" })).status, 422);
    assert_eq!(b.post("/api/p/car/logs", json!({ "logs": [["L1", 5]] })).status, 404);
    b.done("/api/p/car/logs", json!({ "logs": [["L1", 0], ["L2", 0]] }));
    car.ok(&["run", "timing"]);
    let page = b.get("/api/p/car/r/1").json();
    let bin = page["revision"]["bin"].clone();
    let t = &page["tables"][0];
    let (r, c) = (t["changed"][0][0].as_u64().unwrap() as usize, t["changed"][0][1].as_u64().unwrap() as usize);
    assert!(t["after"]["cells"][r][c].as_f64().unwrap() < t["before"]["cells"][r][c].as_f64().unwrap());
    let pull = &page["pulls"][0];
    let chart = b.get(&format!("/api/p/car/pull/{}/{}", pull["log"].as_str().unwrap(), pull["n"])).json();
    let n = chart["time"].as_array().unwrap().len();
    assert!(n > 40 && chart["channels"]["cyl3_timing_cor"]["values"].as_array().unwrap().len() == n);

    // not before it is approved, not something else than what was shown
    assert_eq!(b.post("/api/p/car/r/1/export", json!({ "folder": car.path("out"), "name": "" })).status, 422);
    assert_eq!(b.post("/api/p/car/r/1/approve", json!({ "bin": "0".repeat(64) })).status, 422);
    b.done("/api/p/car/r/1/approve", json!({ "bin": bin }));
    assert_eq!(b.post("/api/p/car/r/1/approve", json!({ "bin": bin })).status, 422);
    assert_eq!(b.post("/api/p/car/r/1/reject", json!({ "note": "" })).status, 422);

    // a new file only, and only a file name
    // and one that works on Windows too: `other:x` would go into the file `other`
    for name in ["../x.bin", "a/b.bin", ".hidden", "a\\b", &format!("{VIN}.bin"), "other:x", "CON", "nul.bin", "a?", "a\"b", "a|b"] {
        assert_eq!(b.post("/api/p/car/r/1/export", json!({ "folder": car.path("out"), "name": name })).status, 422, "{name}");
    }
    assert_eq!(b.post("/api/p/car/r/1/export", json!({ "folder": "out", "name": "" })).status, 422);
    let w = b.done("/api/p/car/r/1/export", json!({ "folder": car.path("out"), "name": "mine" }));
    assert_eq!(w["path"], car.path("out/mine.bin"));
    // the map was edited, so its checksum had to change, and nothing but that differs from what was approved
    assert!(w["checksums"]["ok"] == true && w["checksums"]["text"].as_str().unwrap().contains("corrected (the map)"), "{w}");
    let written = std::fs::read(car.path("out/mine.bin")).unwrap();
    let fixed = tune_core::fix_checksums(&tune_core::Bin::from_bytes(written.clone())).unwrap();
    assert!(fixed.corrected.is_empty());
    let first = std::fs::read(car.bin()).unwrap();
    let base = tune_core::fix_checksums(&tune_core::Bin::from_bytes(first.clone())).unwrap();
    assert!(base.corrected.is_empty() && first[0x4_0304..0x4_0308] != written[0x4_0304..0x4_0308]);
    assert!((0..first.len()).filter(|i| first[*i] != written[*i]).all(|i| (0x4_0304..0x4_0308).contains(&i) || (0x5_0000..0x7_0000).contains(&i)));
    std::fs::write(car.path("out/other.bin"), "keep").unwrap();
    assert_eq!(b.post("/api/p/car/r/1/export", json!({ "folder": car.path("out"), "name": "other" })).status, 422);
    assert_eq!(std::fs::read(car.path("out/other.bin")).unwrap(), b"keep");
    b.done("/api/p/car/r/1/not_driven", json!({}));
    assert!(!b.get("/api/p/car").body.contains(VIN) && !page.to_string().contains(VIN));
}

/// A bin whose checksums this program does not know is still exported, as it was approved, and the person is told.
#[test]
#[cfg_attr(all(windows, not(feature = "stand-ins")), ignore = "needs a stand-in for the browser or curl: --features n54tune/stand-ins")]
fn unknown_checksums_are_said() {
    let car = Car::new("checksums");
    let mut first = std::fs::read(car.bin()).unwrap();
    first[0x8_062B] = b'X';
    std::fs::write(car.bin(), &first).unwrap();
    car.create();
    car.ok(&["logs", "add", &car.path("knock1.csv"), &car.path("knock2.csv")]);
    let (_v, b) = View::start(&car);
    b.done("/api/p/car/profile", profile());
    b.done("/api/p/car/logs", json!({ "logs": [["L1", 0], ["L2", 0]] }));
    car.ok(&["run", "timing"]);
    let page = b.get("/api/p/car/r/1").json();
    assert!(page["checksums"]["ok"] == false, "said before the export too");
    b.done("/api/p/car/r/1/approve", json!({ "bin": page["revision"]["bin"] }));
    let w = b.done("/api/p/car/r/1/export", json!({ "folder": car.path("out"), "name": "x" }));
    assert!(w["checksums"]["ok"] == false && w["checksums"]["text"].as_str().unwrap().contains("NOT corrected"), "{w}");
    let written = std::fs::read(car.path("out/x.bin")).unwrap();
    assert_eq!(first[0x4_0304..0x4_0308], written[0x4_0304..0x4_0308]);
}
