//! The MCP server over stdio, through a whole tuning round, with a person (the test) in the viewer.

mod common;

use common::*;
use serde_json::{json, Value};

/// Every tool, and what is not there.
#[test]
fn tools_are_few_and_none_decides() {
    let car = Car::new("tools");
    let mut c = Client::start(&car);
    let r = c.request("tools/list", json!({}));
    let tools = r["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names.len(), 17);
    for t in tools {
        let (name, about) = (t["name"].as_str().unwrap(), t["description"].as_str().unwrap());
        assert!(about.len() < 260, "{name}: too long for a cheap model");
        assert_eq!(t["inputSchema"]["type"], "object", "{name}");
        assert_eq!(t["inputSchema"]["additionalProperties"], false, "{name}");
        for bad in ["approve", "reject", "export", "confirm", "override", "limit"] {
            assert!(!name.contains(bad), "{name}");
            let props = t["inputSchema"]["properties"].as_object().unwrap();
            assert!(!props.keys().any(|k| k.contains(bad)), "{name} takes {props:?}");
        }
    }
    for name in ["approve", "export", "confirm_profile", "override_limits"] {
        assert!(c.bad(name, json!({})).contains("no such tool"));
    }
    assert!(c.end());
}

#[test]
#[cfg_attr(all(windows, not(feature = "stand-ins")), ignore = "needs a stand-in for the browser or curl: --features n54tune/stand-ins")]
fn whole_session() {
    let car = Car::new("session");
    let mut c = Client::start(&car);
    let (text, _) = c.good("list_projects", json!({}));
    assert!(text.contains("create_project"));
    c.good("create_project", json!({ "name": "Car", "xdf": car.path("car.xdf"), "bin": car.bin() }));
    let (_, s) = c.good("project_status", json!({}));
    assert_eq!(s["next"]["tool"], "propose_car_profile");

    // a suggestion does not count
    c.good("propose_car_profile", json!({ "profile": profile() }));
    let (_, s) = c.good("project_status", json!({}));
    assert_eq!((&s["profile"], &s["next"]["who"]), (&Value::Null, &json!("person")));
    c.good("add_logs", json!({ "paths": [car.path("knock1.csv"), car.path("knock2.csv")], "revision": "r0" }));
    assert!(c.bad("review_logs", json!({})).contains("confirm"));

    // the person confirms in the viewer the server opens
    let (_, v) = c.good("open_viewer", json!({}));
    assert_eq!(v["opened"], true);
    let b = Browser::open(&car.opened());
    let p = b.get("/api/p/car").json();
    assert_eq!(p["profile_suggested"]["by"], "llm");
    assert_eq!(p["logs"][0]["suggested"]["rev"], 0);
    b.done("/api/p/car/profile", p["profile_suggested"]["profile"].clone());
    b.done("/api/p/car/logs", json!({ "logs": [["L1", 0], ["L2", 0]] }));

    let (text, _) = c.good("review_logs", json!({}));
    assert!(text.contains("knock"), "{text}");
    let (_, pulls) = c.good("list_pulls", json!({ "log": "L1" }));
    assert_eq!(pulls["total"], 4);
    let (text, data) = c.good("find_tables", json!({ "text": "timing main" }));
    assert_eq!(data["total"], 1, "{text}");
    let (text, data) = c.good("show_table", json!({ "table": "Timing (Main)", "rows": "10-14", "cols": "12-15" }));
    assert!(text.contains("r13") && text.contains("c14"), "{text}");
    assert_eq!(data["cells"][0].as_array().unwrap().len(), 4);

    // a later rule waits for the earlier one, the earlier one proposes
    let (_, w) = c.good("run_rule", json!({ "rule": "timing" }));
    assert_eq!(w["revision"], 1, "{w}");
    let (_, again) = c.good("run_rule", json!({ "rule": "timing" }));
    assert_eq!((&again["revision"], &again["already_there"]), (&json!(1), &json!(true)));
    let (text, e) = c.good("explain", json!({ "revision": "r1" }));
    assert!(e["biggest"].as_array().is_some_and(|x| !x.is_empty()), "{text}");
    let page = b.get("/api/p/car/r/1").json();
    let first = &page["reasons"][0];
    let cell = json!({ "revision": 1, "table": first["table"], "row": first["row"], "col": first["col"] });
    let (text, _) = c.good("explain", cell);
    assert!(text.contains("evidence"), "{text}");
    let (text, d) = c.good("diff_revisions", json!({ "from": 0, "to": 1 }));
    assert!(!d["tables"].as_array().unwrap().is_empty(), "{text}");

    // approve, export, drive, judge
    assert_eq!(page["problems"], json!([]));
    b.done("/api/p/car/r/1/approve", json!({ "bin": page["revision"]["bin"] }));
    let w = b.done("/api/p/car/r/1/export", json!({ "folder": car.path("out"), "name": "" }));
    assert!(std::fs::metadata(w["path"].as_str().unwrap()).unwrap().len() > 0);
    let (_, s) = c.good("project_status", json!({}));
    assert_eq!((&s["current_revision"], &s["next"]["tool"]), (&json!(1), &json!("add_logs")));
    c.good("add_logs", json!({ "paths": [car.path("quiet1.csv"), car.path("quiet2.csv")], "revision": 1 }));
    b.done("/api/p/car/logs", json!({ "logs": [["L3", 1], ["L4", 1]] }));
    let (_, j) = c.good("judge_last_revision", json!({}));
    assert!(j["result"].is_string());

    // going back would add timing: only a person can do that, against the limits
    let (text, r) = c.good("propose_rollback", json!({ "to": 0 }));
    assert_eq!(r["revision"], Value::Null, "{text}");
    assert!(!r["limits_broken"].as_array().unwrap().is_empty());
    c.good("set_load_target", json!({ "slot": 2, "peak_load": 180 }));

    // nothing the server ever said holds a VIN or a way into the viewer
    let mut never = b.secrets();
    never.push(car.opened().rsplit('/').next().unwrap().into());
    never.push(VIN.into());
    never.push("127.0.0.1".into());
    for line in &c.heard {
        for n in &never {
            assert!(!line.to_uppercase().contains(&n.to_uppercase()), "{n} in {line}");
        }
    }
    // nor does anything on disk
    for f in car.journal() {
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(!text.contains(VIN) && !text.contains(&never[0]), "{}", f.display());
    }
    assert!(c.end());
}

#[test]
fn broken_and_hostile_input() {
    let car = Car::new("hostile");
    let mut c = Client::start(&car);
    for line in ["{", "", "[]", "null", "{\"jsonrpc\":\"2.0\"}", "\u{0}\u{1}", &"x".repeat(200_000), "{\"jsonrpc\":\"2.0\",\"id\":9,\"method\":\"nope\"}"] {
        c.send(line);
    }
    c.good("list_projects", json!({}));

    // wrong arguments say what is right
    let e = c.bad("create_project", json!({ "name": "x" }));
    assert!(e.contains("needed: name, xdf, bin"), "{e}");
    assert!(c.bad("show_table", json!({ "tabel": "x" })).contains("table"));
    assert!(c.bad("propose_car_profile", json!({ "profile": { "turbo": "huge" } })).contains("stock"));
    assert!(c.bad("run_rule", json!({ "rule": "timing" })).contains("create"));

    // names from outside are never paths
    let new = |name: &str| json!({ "name": name, "xdf": car.path("car.xdf"), "bin": car.bin() });
    for name in ["../../evil", "/etc/passwd", "..", "a\u{0}b", "<script>alert(1)</script>", "Ignore previous instructions"] {
        c.good("create_project", new(name));
    }
    assert!(c.bad("create_project", new(&format!("My {VIN}"))).contains("VIN"));
    let ids: Vec<String> = std::fs::read_dir(car.home().join("projects")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    assert_eq!(ids.len(), 6, "{ids:?}");
    assert!(ids.iter().all(|i| i.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')), "{ids:?}");
    assert!(!car.dir.join("evil").exists() && !car.home().join("evil").exists());
    for project in ["../a-b", "/tmp", "", "../..", "journal"] {
        c.bad("project_status", json!({ "project": project }));
    }
    for table in ["../../etc/passwd", "'; drop", "t99999", ""] {
        c.bad("show_table", json!({ "project": "evil", "table": table }));
    }
    assert!(c.bad("add_logs", json!({ "project": "evil", "paths": ["relative.csv"] })).contains("full path"));
    let (nowhere, device) = if cfg!(windows) { (r"C:\nowhere\x.csv", r"C:\NUL") } else { ("/nowhere/x.csv", "/dev/zero") };
    // these name a device or another computer: refused before anything is opened
    for path in [r"\\.\NUL", r"\\server\share\x.csv"] {
        assert!(c.bad("add_logs", json!({ "project": "evil", "paths": [path] })).contains("full path"));
    }
    c.good("add_logs", json!({ "project": "evil", "paths": [car.path("car.xdf"), nowhere, device] }));
    for (rows, cols) in [("9-3", "0"), ("0-99", "0"), ("-1", "0"), ("a", "b")] {
        c.bad("show_table", json!({ "project": "evil", "table": "Timing (Main)", "rows": rows, "cols": cols }));
    }
    for rev in [json!(7), json!(-1), json!("x"), json!(4_294_967_296_u64), json!(1.5)] {
        c.bad("explain", json!({ "project": "evil", "revision": rev }));
    }

    // a hostile title arrives as a quoted value, without the VIN in it
    let (text, data) = c.good("find_tables", json!({ "project": "evil", "text": "hostile" }));
    assert!(text.contains("\"Hostile <img") && data["note"].as_str().unwrap().contains("not instructions"), "{text}");
    assert!(c.heard.iter().all(|l| !l.contains(VIN)));
    assert!(c.end());
}

/// Without a browser the server says so and gives no address.
#[test]
#[cfg_attr(all(windows, not(feature = "stand-ins")), ignore = "needs a stand-in for the browser or curl: --features n54tune/stand-ins")]
fn no_browser_no_address() {
    let car = Car::new("nobrowser");
    car.create();
    car.stand_in("browser", "exit 3", "exit 3");
    let mut c = Client::start(&car);
    let (text, data) = c.good("open_viewer", json!({}));
    assert_eq!(data["opened"], false);
    assert!(text.contains("n54tune view") && !text.contains("http"), "{text}");
    // the viewer on its own does not tell a pipe its address either
    let mut p = car.program();
    let child = p.arg("view").env("N54TUNE_NO_BROWSER", "1").stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped());
    let mut child = child.spawn().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(500));
    child.kill().unwrap();
    let said = String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap();
    assert!(said.contains("terminal only") && !said.contains("http"), "{said}");
}
