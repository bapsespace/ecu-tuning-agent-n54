#!/usr/bin/env python3
"""Compare the Rust crate `tune-logs` with the Python reader on real logs (read only; writes nothing
outside a temporary folder). Run with the venv of the author's earlier Python program (TP4L_DIR, not published):

    N54_LOGS_DIR=... N54_XDF=... N54_BIN=... $TP4L_DIR/.venv/bin/python -B tools/logs_compare.py [LOG_FOLDER]

LOG_FOLDER replaces N54_LOGS_DIR. The variables are explained in tools/real_files.py.

Checks every channel name/header/unit and every value, the three preset masks, the pulls, and cell
statistics on t314 and t418. Exit 0: no difference; 1: differences; 2: something is missing (skipped).
"""
import json
import math
import os
import subprocess
import sys
import tempfile
from pathlib import Path

sys.dont_write_bytecode = True  # never write into the Python program
from real_files import leave, need  # noqa: E402

REPO = Path(__file__).resolve().parent.parent
FOLDER = Path(sys.argv[1]) if len(sys.argv) > 1 else need("N54_LOGS_DIR", 2, folder=True)
XDF, BIN = need("N54_XDF", 2), need("N54_BIN", 2)
TOL = 1e-9
PRESETS = {"wot": "wot", "steady_boost": "steady-boost", "valid_lambda": "valid-lambda"}

files = sorted(FOLDER.glob("*.csv")) if FOLDER.is_dir() else []
if not files:
    leave(f"no CSV logs in {FOLDER} (LOG_FOLDER or N54_LOGS_DIR)", 2)

os.environ["TP4L_CONFIG_DIR"] = tempfile.mkdtemp(prefix="logs_compare_")  # not the user's settings
os.environ["TP4L_PACK"] = "bmw-n54"
try:
    import tp4l  # noqa: E402, F401
except ImportError:
    leave("the Python program `tp4l` is not installed here: run this with $TP4L_DIR/.venv/bin/python", 2)
from tp4l.logs import find, hits, open_log, presets  # noqa: E402
from tp4l.logs.hitrun import HitRequest, Run  # noqa: E402
from tp4l.logs.run import Report, Plan, kept_rows  # noqa: E402

differences = []
counts = {"files": 0, "rows": 0, "values": 0, "mask_rows": {k: 0 for k in PRESETS}, "pulls": 0, "cells": 0, "cell_numbers": 0}


def differ(what):
    differences.append(what)


def same(a, b):
    """a: from Rust (None for a non-finite number); b: from Python."""
    if a is None or b is None:
        return (a is None) == (b is None or not math.isfinite(b))
    return abs(a - b) <= TOL


def column(where, rust, python):
    if len(rust) != len(python):
        return differ(f"{where}: {len(rust)} values, Python {len(python)}")
    bad = [i for i, (a, b) in enumerate(zip(rust, python)) if not same(a, b)]
    counts["values"] += len(rust)
    if bad:
        differ(f"{where}: {len(bad)} values differ, first at row {bad[0]}: {rust[bad[0]]} / {python[bad[0]]}")


# ---- the runs on the two tables ----
def request(item, **kw):
    req = HitRequest(xdf=XDF, bin=BIN, item=item, paths=list(files), **kw)
    req.finish_defaults()
    return req


RUNS = []
for item, value, preset, outside in [
    ("t314", "wgdc_after_pid", None, "clamp"), ("t314", "wgdc_after_pid", "steady-boost", "clamp"), ("t314", "boost", "wot", "drop"),
    ("t418", "lambda_b1", None, "clamp"), ("t418", "rpm", None, "drop"), ("t418", "lambda_b2", "valid-lambda", "clamp"), ("t418", "load_actual", "wot", "clamp"),
]:
    run = Run(request(item, value=value, preset=preset, outside=outside))
    RUNS.append((item, value, preset, outside, run))

spec = {"files": [str(f) for f in files], "runs": [
    {"grid": {"x": run.grid.x_values, "y": run.grid.y_values}, "x": run.bx.expr, "y": run.by.expr, "z": value,
     "preset": preset.replace("-", "_") if preset else None, "outside": outside}
    for item, value, preset, outside, run in RUNS]}

subprocess.run(["cargo", "build", "-q", "--release", "-p", "tune-logs", "--example", "logs_dump"], cwd=REPO, check=True,
               env={**os.environ, "PATH": f"{Path.home()}/.cargo/bin:{os.environ['PATH']}"})
exe = Path(os.environ.get("CARGO_TARGET_DIR", REPO / "target")) / "release/examples/logs_dump"
rust = json.loads(subprocess.run([exe], input=json.dumps(spec), stdout=subprocess.PIPE, text=True, check=True).stdout)

# ---- every log ----
for path, got in zip(files, rust["logs"]):
    py, log, name = open_log(path), got["log"], path.name
    counts["files"] += 1
    counts["rows"] += py.rows
    if (log["ecu"] or "") != py.meta.get("ecu_id", "") or (log["bin_name"] or "") != py.meta.get("bin_name", ""):
        differ(f"{name}: stamp {log['ecu']} {log['bin_name']} / {py.meta.get('ecu_id')} {py.meta.get('bin_name')}")
    if got["label"] != py.name:
        differ(f"{name}: label {got['label']} / {py.name}")
    mine = [(c["name"], c["header"], c["unit"]) for c in log["channels"]]
    theirs = [(c.slug, c.raw_name, c.unit) for c in py.channels.values()]
    if mine != theirs:
        differ(f"{name}: channels differ: {[p for p in zip(mine, theirs) if p[0] != p[1]][:3]} ({len(mine)} / {len(theirs)})")
        continue
    column(f"{name} time", log["time"], py.time)
    for c in log["channels"]:
        ch = py.channels[c["name"]]
        column(f"{name} {c['name']}", c["values"], ch.values)
        if (c["name"] in got["raw"]) != (ch.raw_values is not None):
            differ(f"{name} {c['name']}: raw values kept on one side only")
        elif ch.raw_values is not None:
            column(f"{name} {c['name']} raw", got["raw"][c["name"]], ch.raw_values)
    for key, preset_name in PRESETS.items():
        preset = presets.FILTER_PRESETS[preset_name]
        where, filters = presets.apply(preset, None, [])
        plan = Plan(filters=filters)
        plan.spec.where = where
        try:
            rows = kept_rows(py, plan, Report())
        except Exception as e:  # a channel is missing
            rows = None
            if type(e).__name__ != "NoSuchChannel":
                raise
        if got["masks"].get(key) != rows:
            differ(f"{name} mask {key}: {len(got['masks'].get(key) or [])} rows / {len(rows or [])} (missing: {key not in got['masks']} / {rows is None})")
        counts["mask_rows"][key] += len(rows or [])

# ---- pulls ----
found = find.find([str(f) for f in files], preset="pulls", top=1_000_000,
                  channels="rpm,boost,boost_target,knock_worst,lambda_b1,lambda_b2,rail_pressure")["runs"]
theirs = {(r["file"], r["row_first"], r["row_last"] + 1): r for r in found}
mine = {(str(files[p["log"]]), p["start"], p["end"]): p for p in rust["pulls"]}
counts["pulls"] = len(mine)
if mine.keys() != theirs.keys():
    differ(f"pulls: {len(mine)} / {len(theirs)}; only Rust {sorted(mine.keys() - theirs.keys())[:3]}; only Python {sorted(theirs.keys() - mine.keys())[:3]}")
for key in mine.keys() & theirs.keys():
    p, r = mine[key], theirs[key]["channels"]
    knock = [k for k in p["knock"] if k is not None]
    for label, a, b in [("boost peak", p["boost_peak"], r["boost"]["max"]), ("target peak", p["boost_target_peak"], r["boost_target"]["max"]),
                        ("rail min", p["rail_min"], r["rail_pressure"]["min"]), ("knock", min(knock) if knock else None, r["knock_worst"]["min"]),
                        ("lambda min", p["lambda_min"], min((v for v in (r["lambda_b1"]["min"], r["lambda_b2"]["min"]) if v is not None), default=None))]:
        if not same(a, b):
            differ(f"pull {Path(key[0]).name} {key[1]}: {label} {a} / {b}")

# ---- cells ----
NEAREST = ("n", "dwell_s", "visits", "logs", "mean", "median", "min", "max", "std", "p05", "p95", "sum", "wmean")
BILINEAR = ("n", "dwell_s", "samples", "mean", "sum")
for (item, value, preset, outside, run), got in zip(RUNS, rust["runs"]):
    what = f"{item} {value} {preset or ''} {outside}"
    if (got["samples"], got["logs"]) != (len(run.obs), run.report.logs_used):
        differ(f"{what}: {got['samples']} samples of {got['logs']} logs / {len(run.obs)} of {run.report.logs_used}")
    for mode, keys in (("nearest", NEAREST), ("bilinear", BILINEAR)):
        theirs = {run.grid.rc(c): r for c, r in hits.cell_stats(run.obs, mode).items()}
        mine = {(c["row"], c["col"]): c[mode] for c in got["cells"] if c[mode]}
        if mine.keys() != theirs.keys():
            differ(f"{what} {mode}: {len(mine)} cells / {len(theirs)}")
        for cell in mine.keys() & theirs.keys():
            counts["cells"] += 1
            for k in keys:
                counts["cell_numbers"] += 1
                if not same(mine[cell][k], theirs[cell][k]):
                    differ(f"{what} {mode} {cell} {k}: {mine[cell][k]} / {theirs[cell][k]}")
    print(f"{what}: x={run.bx.expr} y={run.by.expr}, {got['samples']} samples from {got['logs']} logs")

print(json.dumps(counts))
for d in differences[:40]:
    print("DIFF", d)
print(f"{len(differences)} differences")
sys.exit(1 if differences else 0)
