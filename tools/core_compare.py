#!/usr/bin/env python3
"""Write what the Python program (TunerPro4Linux, the reference) says about the real XDFs and bins, as JSON,
for crates/tune-core/tests/reference.rs to compare against. Reads only; writes only into the folder given.

Takes about 15 s (eight processes). Run through the test, with the variables set (or in .cargo/config.toml, which cargo reads):

    TP4L_DIR=... N54_TUNING_DIR=... [N54_XDF=...] cargo test -p tune-core --release --test reference -- --ignored --nocapture

or alone, with the reference's Python:

    TP4L_DIR=... N54_TUNING_DIR=... [N54_XDF=...] $TP4L_DIR/.venv/bin/python -B tools/core_compare.py EMPTY_FOLDER

It takes every XDF and bin in N54_TUNING_DIR and its direct subfolders; N54_XDF (else the first XDF) is the one edited.
Exit code 3: a variable is not set, or the reference or the real files are not there (the test then skips).
"""
import json
import multiprocessing
import os
import random
import sys
from fractions import Fraction
from pathlib import Path

sys.dont_write_bytecode = True  # never write into the reference project
from real_files import leave, need

REFERENCE, DATA = need("TP4L_DIR", 3, folder=True), need("N54_TUNING_DIR", 3, folder=True)
FIRST_XDF = [need("N54_XDF", 3)] if os.environ.get("N54_XDF") else []
if not (REFERENCE / "src/tp4l").is_dir():
    leave(f"TP4L_DIR: no src/tp4l in {REFERENCE}", 3)
sys.path.insert(0, str(REFERENCE / "src"))

from tp4l.definition import XdfDefinition
from tp4l.diff import diff_bins, differing_positions
from tp4l.edit import Edit, EditRefused, codec_for, run_edits, to_fraction
from tp4l.table import BinError, Unsupported, axis_raws, decode_table, format_cell, raw_cells
from tp4l.xdf import XdfError, load_xdf

SEED, EDIT_CASES, WORKERS = 54, 6000, 8
REFUSALS = (EditRefused, Unsupported, XdfError, BinError)



def found(ending):
    return sorted(p for pattern in (f"*{ending}", f"*/*{ending}") for p in DATA.glob(pattern) if p.is_file())


XDFS = FIRST_XDF + [p for p in found(".xdf") if not any(p.samefile(x) for x in FIRST_XDF)]
BINS = found(".bin")
if not XDFS or len(BINS) < 2:
    leave(f"N54_TUNING_DIR: {len(XDFS)} XDFs and {len(BINS)} bins in {DATA} and its subfolders; one XDF and two bins are needed", 3)
DATA_BINS = [b.read_bytes() for b in BINS]
out = Path(sys.argv[1])


def save(name, value):
    (out / name).write_text(json.dumps(value, allow_nan=False))


def axis(values, ax):
    nums = [v if isinstance(v, (int, float)) else None for v in values.values]
    return {"values": None if values.source == "labels" else nums,
            "text": [format_cell(v, ax) for v in values.values]}


def view(defn, item, data):
    try:
        t = defn.table(item)
        d = decode_table(t, data, defn.doc.defaults.bits)
    except REFUSALS as e:
        return {"id": item.id, "title": item.title, "error": str(e)}
    return {"id": item.id, "title": item.title, "rows": t.rows, "cols": t.cols, "units": t.z.units,
            "x": axis(d.x, t.x), "y": axis(d.y, t.y), "cells": d.values,
            "text": [[format_cell(v, t.z) for v in row] for row in d.values]}


def candidates(codec, z, rng):
    """(kind, value) pairs worth typing into a cell of this table."""
    a, b = codec.a, codec.b
    lo, hi = codec.raw_range
    at = lambda raw: a * raw + b
    half = Fraction(1, 2)
    raws = rng.randint(lo, hi)
    small = rng.randint(max(lo, -200), min(hi, 2000))
    low, high = codec.value_range
    out = [("tie", at(raws + half)), ("tie", at(small + half)), ("near", at(small + half + Fraction(1, 10**6))),
           ("end", low), ("end", high), ("end", at(lo - half)), ("end", at(hi + half)), ("end", at(lo - 1)),
           ("end", at(hi + 1)), ("raw", at(raws)),
           ("random", Fraction(round(rng.uniform(float(low), float(high)), rng.randint(0, 4))).limit_denominator(10**6)),
           ("small", Fraction(rng.randint(-500, 5000), rng.choice((1, 10, 100, 1000)))),
           ("far", (high + 1) * rng.choice((2, 100)))]
    for limit in (z.limit_low, z.limit_high):
        if limit is not None:
            slack = codec.slack(limit)
            out += [("limit", limit + s) for s in (0, slack, -slack, slack + Fraction(1, 10**5),
                                                   -slack - Fraction(1, 10**5))]
    return out


def edit_inputs(defn):
    """The seeded edits, all drawn before any is run, so that running them side by side changes nothing."""
    rng = random.Random(SEED)
    tables, unwritable = [], []
    for item in defn.items:
        if not defn.is_table(item):
            continue
        try:
            t = defn.table(item)
            tables.append((item, t, codec_for(t.z, item.id)))
        except REFUSALS:
            unwritable.append(item)
    cases = []
    while len(cases) < EDIT_CASES:
        bin_index = rng.randrange(len(DATA_BINS))
        cells = []
        if unwritable and len(cases) % 200 == 0:
            item = rng.choice(unwritable)
            cells.append((item.id, 0, 0, 1.0, "unwritable"))
        else:
            item, t, codec = rng.choice(tables)
            for _ in range(rng.choice((1, 1, 1, 2, 5))):
                kind, value = rng.choice(candidates(codec, t.z, rng))
                cells.append((item.id, rng.randrange(t.rows), rng.randrange(t.cols), float(value), kind))
        cases.append((bin_index, cells))
    return cases


def run_case(defn, bin_index, cells):
    data = DATA_BINS[bin_index]
    edits = [Edit(i, "value", to_fraction(v), rows=r, cols=c) for i, r, c, v, _ in cells]
    case = {"bin": bin_index, "kinds": [c[4] for c in cells],
            "edits": [{"table": i, "row": r, "col": c, "value": v} for i, r, c, v, _ in cells]}
    try:
        run = run_edits(defn, data, edits)
    except REFUSALS as e:
        case["refused"] = str(e)
        return case
    case["bytes"] = [[i, run.result[i]] for i in differing_positions(data, bytes(run.result))]
    last = {}
    for res in run.results:
        for ch in res.cells:
            key = (res.table.item.id, ch.row, ch.col)
            last[key] = [*key, last[key][3] if key in last else ch.old_raw, ch.new_raw]
    case["cells"] = list(last.values())
    return case


def diff_pair(defn, i, j):
    a, b = DATA_BINS[i], DATA_BINS[j]
    d = diff_bins(defn, a, b)
    tables = []
    for ch in d.changes:
        t = defn.table(ch.item)
        ra, rb = raw_cells(t, a), raw_cells(t, b)
        tables.append({"id": ch.item.id, "axes": list(ch.axes_changed),
                       "cells": [[r, c, ra[r][c], rb[r][c]] for r in range(t.rows) for c in range(t.cols)
                                 if ra[r][c] != rb[r][c]]})
    return {"a": i, "b": j, "tables": tables, "not_compared": [i.id for i, _ in d.not_compared],
            "differing": d.bytes_differing, "outside": d.outside_positions}


def job(task):
    """One independent piece of work; the definitions and bins are inherited from the parent (fork)."""
    kind, n, *rest = task
    if kind == "tables":
        defn = DEFNS[n]
        save(f"tables-{n}-{rest[0]}.json",
             [view(defn, i, DATA_BINS[rest[0]]) for i in defn.items if defn.is_table(i)])
        return None
    if kind == "diff":
        return diff_pair(DEFNS[n], *rest)
    return run_case(DEFNS[n], *rest)


manifest = {"bins": [str(b) for b in BINS], "xdfs": [str(x) for x in XDFS]}
save("manifest.json", manifest)
DEFNS = [XdfDefinition(load_xdf(p)) for p in XDFS]
PAIRS = [(i, j) for i in range(len(BINS)) for j in range(i + 1, len(BINS)) if len(DATA_BINS[i]) == len(DATA_BINS[j])]
edits = [("edit", 0, *case) for case in edit_inputs(DEFNS[0])]  # on the first XDF
with multiprocessing.get_context("fork").Pool(WORKERS) as pool:
    results = {"tables": pool.map_async(job, [("tables", n, m) for n in range(len(DEFNS)) for m in range(len(BINS))], 1),
               "edits": pool.map_async(job, edits, 50),
               **{n: pool.map_async(job, [("diff", n, *p) for p in PAIRS], 1) for n in range(len(DEFNS))}}
    results["tables"].get()
    save("edits.json", results["edits"].get())
    for n in range(len(DEFNS)):
        save(f"diffs-{n}.json", results[n].get())
