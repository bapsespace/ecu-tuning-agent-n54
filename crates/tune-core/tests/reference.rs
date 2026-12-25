//! The same numbers as the Python program on the real XDFs and bins (read only). Ignored by default:
//! `cargo test -p tune-core --release --test reference -- --ignored --nocapture`
//! Needs `TP4L_DIR` (the author's earlier Python program, not published) and `N54_TUNING_DIR` (bins and XDFs);
//! `N54_XDF` names the XDF that is edited. Skips, saying so, when the reference or the files are absent.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;
use tune_core::*;

fn json(dir: &Path, name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(dir.join(name)).unwrap()).unwrap()
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn text(v: &Value) -> Vec<&str> {
    list(v).iter().map(|s| s.as_str().unwrap()).collect()
}

/// null stands for "no number" (NaN here).
fn same(expected: &Value, got: &[f64]) -> bool {
    list(expected).len() == got.len()
        && list(expected)
            .iter()
            .zip(got)
            .all(|(e, g)| e.as_f64().map_or(g.is_nan(), |e| e == *g))
}

fn table_difference(expected: &Value, got: Result<TableView>) -> Option<String> {
    let got = match (got, expected.get("error")) {
        (Err(_), Some(_)) => return None,
        (Err(e), None) => return Some(format!("Rust fails: {e}")),
        (Ok(_), Some(e)) => return Some(format!("only Python fails: {e}")),
        (Ok(g), None) => g,
    };
    for (name, axis) in [("x", &got.x), ("y", &got.y)] {
        let e = &expected[name];
        if text(&e["text"]) != axis.text || (!e["values"].is_null() && !same(&e["values"], &axis.values)) {
            return Some(format!("{name} axis: {} / {:?} {:?}", e, axis.values, axis.text));
        }
    }
    if list(&expected["cells"]).len() != got.cells.len() {
        return Some("row count".into());
    }
    for (r, (values, shown)) in got.cells.iter().zip(&got.text).enumerate() {
        if !same(&expected["cells"][r], values) || text(&expected["text"][r]) != *shown {
            return Some(format!(
                "row {r}: {} {} / {values:?} {shown:?}",
                expected["cells"][r], expected["text"][r]
            ));
        }
    }
    (expected["title"] != got.title.as_str() || expected["units"] != got.units.as_str()).then(|| "title/units".into())
}

#[test]
#[ignore = "needs the Python program and the real files"]
fn same_as_the_python_program() {
    let Some(reference) = std::env::var_os("TP4L_DIR").filter(|v| !v.is_empty()) else {
        eprintln!("SKIPPED: TP4L_DIR is not set");
        return;
    };
    let python = PathBuf::from(reference).join(".venv/bin/python");
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/core_compare.py");
    if !python.exists() {
        eprintln!("SKIPPED: TP4L_DIR: {} not found", python.display());
        return;
    }
    let dir = std::env::temp_dir().join(format!("tune-core-reference-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let status = Command::new(&python).arg("-B").arg(&script).arg(&dir).status().unwrap();
    if status.code() == Some(3) {
        eprintln!("SKIPPED: the reference program or the real files are not there (the line above says which)");
        return;
    }
    assert!(status.success(), "the reference script failed");

    let manifest = json(&dir, "manifest.json");
    let bins: Vec<Bin> = text(&manifest["bins"]).iter().map(|p| Bin::load(p).unwrap()).collect();
    let mut failures = Vec::new();
    for (n, path) in text(&manifest["xdfs"]).iter().enumerate() {
        let xdf = Xdf::load(path).unwrap();
        let (mut compared, mut errors) = (0, 0);
        for (m, bin) in bins.iter().enumerate() {
            let expected = json(&dir, &format!("tables-{n}-{m}.json"));
            assert_eq!(list(&expected).len(), xdf.tables().len(), "{path}: table count");
            for (e, def) in list(&expected).iter().zip(xdf.tables()) {
                assert_eq!(e["id"], def.id.as_str());
                compared += 1;
                errors += usize::from(e.get("error").is_some());
                if let Some(why) = table_difference(e, read_table(def, bin)) {
                    failures.push(format!("{path} bin {m} {} \"{}\": {why}", def.id, def.title));
                }
            }
        }
        let mut diffs = 0;
        let mut changed = (0, 0, 0);
        for e in list(&json(&dir, &format!("diffs-{n}.json"))) {
            let (a, b) = (e["a"].as_u64().unwrap() as usize, e["b"].as_u64().unwrap() as usize);
            let d = diff(&xdf, &bins[a], &bins[b]);
            let tables: Vec<Value> = d
                .tables
                .iter()
                .map(|t| {
                    let cells: Vec<_> = t.cells.iter().map(|c| (c.row, c.col, c.raw_old, c.raw_new)).collect();
                    serde_json::json!({"id": t.id, "axes": t.axes_changed, "cells": cells})
                })
                .collect();
            let skipped: Vec<&str> = d.not_compared.iter().map(|t| t.id.as_str()).collect();
            changed.0 += d.tables.len();
            changed.1 += d.tables.iter().map(|t| t.cells.len()).sum::<usize>();
            changed.2 += d.outside.len();
            diffs += 1;
            if e["tables"] != Value::Array(tables)
                || text(&e["not_compared"]) != skipped
                || e["differing"] != d.bytes_differing
                || e["outside"] != serde_json::json!(d.outside)
            {
                failures.push(format!("{path}: diff of bins {a} and {b} differs"));
            }
        }
        println!(
            "{path}: {} tables x {} bins = {compared} reads ({errors} refused by both); {diffs} diffs \
             ({} changed tables, {} cells, {} uncovered bytes)",
            xdf.tables().len(),
            bins.len(),
            changed.0,
            changed.1,
            changed.2
        );
    }

    let xdf = Xdf::load(text(&manifest["xdfs"])[0]).unwrap();
    let cases = json(&dir, "edits.json");
    let (mut accepted, mut refused) = (0, 0);
    let mut kinds: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for (i, case) in list(&cases).iter().enumerate() {
        let bin = &bins[case["bin"].as_u64().unwrap() as usize];
        let edits: Vec<CellEdit> = serde_json::from_value(case["edits"].clone()).unwrap();
        let ours = apply(&xdf, bin, &edits);
        for k in text(&case["kinds"]) {
            let count = kinds.entry(k.into()).or_default();
            count.0 += 1;
            count.1 += usize::from(case.get("refused").is_some());
        }
        match (ours, case.get("refused")) {
            (Err(_), Some(_)) => refused += 1,
            (Ok(done), None) => {
                accepted += 1;
                let bytes: Vec<(usize, u8)> = (0..bin.bytes().len())
                    .filter(|&at| done.bin.bytes()[at] != bin.bytes()[at])
                    .map(|at| (at, done.bin.bytes()[at]))
                    .collect();
                let mut cells: Vec<_> = done
                    .changes
                    .iter()
                    .map(|c| (&c.table, c.row, c.col, c.raw_old, c.raw_new))
                    .collect();
                cells.sort();
                let mut theirs = list(&case["cells"]).to_vec();
                theirs.sort_by_key(|c| (c[0].to_string(), c[1].as_u64(), c[2].as_u64()));
                if serde_json::json!(bytes) != case["bytes"] || serde_json::json!(cells) != Value::Array(theirs) {
                    failures.push(format!("edit case {i} {edits:?}: bytes {bytes:?} / {}", case["bytes"]));
                }
            }
            (Err(e), None) => failures.push(format!("edit case {i} {edits:?}: only Rust refuses: {e}")),
            (Ok(_), Some(why)) => failures.push(format!("edit case {i} {edits:?}: only Python refuses: {why}")),
        }
    }
    println!(
        "edits: {} cases, {accepted} written identically, {refused} refused by both",
        list(&cases).len()
    );
    println!("edit values by kind (typed, of which in a refused case): {kinds:?}");
    println!("{} differences", failures.len());
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(failures.is_empty(), "{:#?}", &failures[..failures.len().min(12)]);
}

/// Every full bin below `N54_BINS_DIR` (or `N54_TUNING_DIR`): its checksums can be corrected, and then stay right.
/// The factory bins (`*_original.bin`) are right from the start, which is what shows that the method is the real one.
#[test]
#[ignore = "needs real bins"]
fn checksums_of_real_bins() {
    let Some(root) = std::env::var_os("N54_BINS_DIR").or_else(|| std::env::var_os("N54_TUNING_DIR")) else {
        return eprintln!("skipped: N54_BINS_DIR is not set");
    };
    let (mut folders, mut seen, mut factory) = (vec![PathBuf::from(root)], 0, 0);
    while let Some(folder) = folders.pop() {
        for path in std::fs::read_dir(folder).unwrap().map(|e| e.unwrap().path()) {
            if path.is_dir() && !path.is_symlink() {
                folders.push(path);
            } else if path.extension().is_some_and(|e| e == "bin") && path.metadata().is_ok_and(|m| m.len() == 0x20_0000) {
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                let done = match fix_checksums(&Bin::load(&path).unwrap()) {
                    Ok(done) => done,
                    Err(e) if name.ends_with("_original.bin") => panic!("{name}: {e}"),
                    Err(e) => {
                        eprintln!("not known: {name}: {e}");
                        continue;
                    }
                };
                assert!(fix_checksums(&done.bin).unwrap().corrected.is_empty(), "{name}");
                if name.ends_with("_original.bin") {
                    assert!(done.corrected.is_empty(), "{name}: {:?}", done.corrected);
                    factory += 1;
                }
                seen += 1;
            }
        }
    }
    eprintln!("{seen} bins, {factory} of them from the factory");
    assert!(seen > 0);
}
