//! Prints what this crate reads and computes as JSON, for `tools/logs_compare.py`.
//! stdin: {"files": [...], "runs": [{"grid": {..}, "x": "..", "y": "..", "z": "..",
//! "preset": null|"wot"|"steady_boost"|"valid_lambda", "outside": "clamp"|"drop"}]}

use serde_json::{json, Value};
use std::error::Error;
use tune_logs::{cell_stats, find_pulls, samples, Grid, Log, Mask, Outside, Preset};

const PRESETS: [(&str, Preset); 3] = [
    ("wot", Preset::Wot),
    ("steady_boost", Preset::SteadyBoost),
    ("valid_lambda", Preset::ValidLambda),
];

fn main() -> Result<(), Box<dyn Error>> {
    let spec: Value = serde_json::from_reader(std::io::stdin())?;
    let mut logs = Vec::new();
    for f in spec["files"].as_array().ok_or("files")? {
        logs.push(Log::load(f.as_str().ok_or("file")?)?);
    }
    let mut out_logs = Vec::new();
    for log in &logs {
        let mut masks = serde_json::Map::new();
        for (name, preset) in PRESETS {
            if let Ok(m) = Mask::preset(log, preset) {
                let rows: Vec<usize> = (0..m.0.len()).filter(|&i| m.0[i]).collect();
                masks.insert(name.into(), json!(rows));
            }
        }
        let raw: serde_json::Map<String, Value> = log
            .channels
            .iter()
            .filter_map(|c| c.raw.as_ref().map(|r| (c.name.clone(), json!(r))))
            .collect();
        out_logs.push(json!({ "log": log, "raw": raw, "masks": masks, "label": log.label() }));
    }
    let mut runs = Vec::new();
    for run in spec["runs"].as_array().ok_or("runs")? {
        let grid: Grid = serde_json::from_value(run["grid"].clone())?;
        let outside: Outside = serde_json::from_value(run["outside"].clone())?;
        let preset = PRESETS.iter().find(|p| Some(p.0) == run["preset"].as_str());
        let mut all = Vec::new();
        let mut used = 0;
        for log in &logs {
            let mask = match preset {
                Some(p) => match Mask::preset(log, p.1) {
                    Ok(m) => Some(m),
                    Err(_) => continue,
                },
                None => None,
            };
            let got = samples(
                used,
                log,
                &grid,
                run["x"].as_str(),
                run["y"].as_str(),
                run["z"].as_str(),
                mask.as_ref(),
                outside,
            );
            if let Ok(s) = got {
                all.extend(s);
                used += 1;
            }
        }
        runs.push(json!({ "logs": used, "samples": all.len(), "cells": cell_stats(&grid, &all) }));
    }
    let pulls = find_pulls(&logs);
    serde_json::to_writer(
        std::io::stdout().lock(),
        &json!({ "logs": out_logs, "runs": runs, "pulls": pulls }),
    )?;
    Ok(())
}
