#!/usr/bin/env python3
"""Check the Rust rules against independent Python on the author's real files (read only).

    N54_TUNING_DIR=... N54_LOGS_DIR=... N54_XDF=... N54_EXPECTED=... N54_BIN_<number>=... (one per revision) \\
        "$N54_TUNING_DIR/.venv/bin/python" -B tools/rules_compare.py

(any Python with numpy and pandas will do). The variables are explained in tools/real_files.py.

- timing: rows, onsets and logs of every cell, and the fuel samples and trims, recomputed here with pandas
  from the text of docs/RULES.md;
- wgdc: the samples, recomputed with the author's archived wgdc_base_refit.py (not published; looked for under
  N54_TUNING_DIR), its own functions where they apply, and its
  solver on those samples against the Rust one (needs `cargo` for that test).

Needs `cargo build -p tune-rules --examples`. Exit 0: the same; 1: differences; 2: files missing (skipped).
"""
import contextlib
import io
import json
import os
import re
import subprocess
import sys
import tempfile
import types
from pathlib import Path

sys.dont_write_bytecode = True  # nothing is written into the folders of the real files
from real_files import leave, need  # noqa: E402

REPO = Path(__file__).resolve().parent.parent
TUNING, LOG_FOLDER = need("N54_TUNING_DIR", 2, folder=True), need("N54_LOGS_DIR", 2, folder=True)
XDF = need("N54_XDF", 2)
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", REPO / "target"))
RUST = TARGET / "debug/examples/outcomes"
CASES = json.loads(need("N54_EXPECTED", 2).read_text())["compare"]
ALL, NEWEST = CASES["revisions"], CASES["revisions"][-1]
BINS = {v: need(f"N54_BIN_{v}", 2) for v in ALL}
LOGS = {v: [] for v in BINS}
for f in sorted(LOG_FOLDER.glob("*.csv")):
    m = re.match(r"[^.]*\.(\d\d)", f.name)
    if m and int(m.group(1)) in LOGS:
        LOGS[int(m.group(1))].append(f)
if not all(LOGS.values()):
    leave(f"N54_LOGS_DIR: no log of revision {[v for v in LOGS if not LOGS[v]]} in {LOG_FOLDER}", 2)
if not RUST.exists():
    leave(f"{RUST} is not there: cargo build -p tune-rules --examples", 2)
ARCHIVE = next((p.parent for p in sorted(TUNING.rglob("wgdc_base_refit.py"))), None)
if ARCHIVE is None:
    leave(f"N54_TUNING_DIR: no wgdc_base_refit.py under {TUNING}", 2)

import numpy as np  # noqa: E402
import pandas as pd  # noqa: E402

sys.path[:0] = [str(ARCHIVE), str(TUNING / "tools")]
sys.modules.setdefault("log_indexer", types.SimpleNamespace(connect=None, DEFAULT_DB=None, connect_index=None))
try:
    import wgdc_base_refit as refit  # noqa: E402
except ImportError as e:
    refit, why_not = None, e

bad = []


def check(name, ok, detail=""):
    print(("same  " if ok else "DIFF  ") + name + (f"  {detail}" if detail else ""))
    if not ok:
        bad.append(name)


def table(revision, title):
    x, y, m = load_table(str(XDF), str(BINS[revision]), title)
    return np.array(x, float), np.array(y, float), np.array(m, float)


def load(f):
    lines = f.read_text(encoding="latin1").splitlines()
    head = next(i for i, l in enumerate(lines) if l.startswith("Time"))
    d = pd.read_csv(f, skiprows=head, encoding="latin1", on_bad_lines="skip", low_memory=False)
    d.columns = [c.strip() for c in d.columns]
    d = d.apply(pd.to_numeric, errors="coerce")
    d["file"] = f.name
    d["seg"] = (~d.Time.diff().between(0, 0.25, inclusive="right")).cumsum()
    return d


def rust(rule, revision, revisions):
    pairs = [f"{f}={BINS[v]}" for v in revisions for f in LOGS[v]]
    out = subprocess.run([RUST, rule, XDF, BINS[revision], "2", *pairs], check=True, capture_output=True, text=True)
    return json.loads(out.stdout)


def trailing(d, column, seconds, how):
    """max/min over the rows of the last `seconds` (0.05 s slack for clock jitter), inside the segment."""
    out = np.full(len(d), np.nan)
    t, v, seg = d.Time.to_numpy(), d[column].to_numpy(), d.seg.to_numpy()
    for i in range(len(d)):
        j = i
        while j > 0 and seg[j - 1] == seg[i] and t[j - 1] >= t[i] - seconds - 0.05:
            j -= 1
        out[i] = how(v[j : i + 1])
    return out


def bilinear(t, xv, yv):
    x, y, m = t
    xv, yv = np.clip(xv, x[0], x[-1]), np.clip(yv, y[0], y[-1])
    i = np.clip(np.searchsorted(x, xv, side="right") - 1, 0, len(x) - 2)
    j = np.clip(np.searchsorted(y, yv, side="right") - 1, 0, len(y) - 2)
    fx, fy = (xv - x[i]) / (x[i + 1] - x[i]), (yv - y[j]) / (y[j + 1] - y[j])
    corners = [(j, i, (1 - fx) * (1 - fy)), (j, i + 1, fx * (1 - fy)), (j + 1, i, (1 - fx) * fy), (j + 1, i + 1, fx * fy)]
    return corners, sum(m[a, b] * w for a, b, w in corners)


def maps(revision, d):
    """The maps a log may have been driven in: those whose load target the full-throttle request follows."""
    q = d[(d["Accel Ped. Pos. (%)"] >= 97) & d["Load req."].notna() & d["RPM (RPM)"].notna()]
    hits = []
    for m in range(1, 5) if len(q) >= 10 else ():
        x, _, cells = table(revision, "Load Target per Gear" + (f" (Map {m})" if m > 1 else ""))
        if any(abs(np.median(q["Load req."] - np.interp(q["RPM (RPM)"], x, gear))) <= 3 for gear in cells):
            hits.append(m)
    return hits or [1, 2, 3, 4]


def same_in(revision, m, titles):
    """Map m of a revision holds the same tables as map 2 of the newest."""
    return all(np.array_equal(table(revision, t if m == 1 else f"{base} (Map {m})")[2], table(NEWEST, f"{base} (Map 2)")[2])
               for t, base in titles)


def timing(revisions):
    x, y, _ = table(NEWEST, "Timing (Map 2)")
    edges = lambda a: np.concatenate([[-1e9], (a[1:] + a[:-1]) / 2, [1e9]])
    cyl = [f"Cyl{i} Timing Cor (*)" for i in range(1, 7)]
    parts = []
    for v in revisions:
        for f in LOGS[v]:
            d = load(f)
            if not all(same_in(v, m, [("Timing (Main)", "Timing")]) for m in maps(v, d)):
                continue
            d["lift"] = trailing(d, "Accel Ped. Pos. (%)", 0.5, np.nanmax) - d["Accel Ped. Pos. (%)"]
            d["on"] = (d.groupby("seg")[cyl].diff() <= -1 + 1e-9).any(axis=1)
            d["w"] = d[cyl].min(axis=1).clip(upper=0)
            parts.append(d.dropna(subset=cyl))
    d = pd.concat(parts, ignore_index=True)
    d["r"] = pd.cut(d["RPM (RPM)"], edges(y), labels=False)
    d["c"] = pd.cut(d["Load actual"], edges(x), labels=False)
    d = d[(d["RPM (RPM)"] >= 1000) & (d["Load actual"] >= 35) & (d.lift <= 20)]
    want = {}
    for (r, c), g in d.groupby(["r", "c"]):
        if len(g) < 15 or (g.w <= -1).mean() < 0.15 or g.w.mean() > -0.6:
            continue
        onsets, logs, last = 0, set(), None
        for f, t in zip(g.file[g.on], g.Time[g.on]):
            if last is None or last[0] != f or t - last[1] > 2:
                onsets += 1
                logs.add(f)
            last = (f, t)
        want[int(r), int(c)] = (len(g), onsets, len(logs))
    got = {(a["row"], a["col"]): (int(a["samples"]), a["events"], a["logs"]) for a in rust("timing", NEWEST, revisions)["reasons"] if not a["mirrored"]}
    passing = sum(o >= 3 and l >= 2 for _, o, l in want.values())
    check(f"timing revision {revisions}: {len(want)} cells pass the row rule, {passing} repeat", got == want,
          "" if got == want else str({k: (got.get(k), want.get(k)) for k in got.keys() | want.keys() if got.get(k) != want.get(k)}))


def fuel(revisions):
    scalar, lam, rail = (table(NEWEST, n) for n in ("Fuel Scalar (Map 2)", "Fuel (Map 2)", "Fuel Pressure Target (Homo)"))
    weight, total, logs, rows = np.zeros((16, 16)), np.zeros((16, 16)), {}, 0
    for v in revisions:
        for f in LOGS[v]:
            d = load(f)
            if not all(same_in(v, m, [("Fuel Scalar", "Fuel Scalar"), ("Fuel (Main)", "Fuel")]) for m in maps(v, d)):
                continue
            rpm, ld = d["RPM (RPM)"], d["Load actual"]
            l1, l2, s1, s2 = d["Lambda bank 1 (AFR)"], d["Lambda bank 2 (AFR)"], d["STFT 1 (%)"], d["STFT 2 (%)"]
            moved = lambda c: trailing(d, c, 1.0, np.max) - trailing(d, c, 1.0, np.min)
            old_enough = d.Time - d.groupby("seg").Time.transform("first") >= 0.95
            keep = (rpm.between(1500, 6900) & (ld >= scalar[0][0]) & l1.between(8, 30) & l2.between(8, 30)
                    & ~((s1 == 0) & (s2 == 0)) & ((s1 - s2).abs() <= 6) & old_enough
                    & (d["Rail pressure (PSI)"] >= 0.75 * 145.0377 * bilinear(rail, rpm.fillna(0), ld.fillna(0))[1])
                    & (moved("Load actual") <= 10) & (moved("RPM (RPM)") <= 400)
                    & (((l1 + l2) / 2 / 14.7 / bilinear(lam, ld.fillna(0), rpm.fillna(0))[1] - 1).abs() <= 0.04))
            for c, least in (("Fuel low pressure sensor (PSI)", 50), ("Coolant (*C)", 80)):
                if c in d:
                    keep &= d[c] >= least
            q = d[keep]
            rows += len(q)
            z = ((s1 + s2) / 2)[keep].to_numpy()
            for a, b, w in bilinear(scalar, ld[keep].to_numpy(), rpm[keep].to_numpy())[0]:
                np.add.at(weight, (a, b), w)
                np.add.at(total, (a, b), w * z)
                for r, c in zip(a[w > 0.25], b[w > 0.25]):
                    logs.setdefault((int(r), int(c)), set()).add(f.name)
    want = {}
    for r, c in zip(*np.where(weight >= 10)):
        mean = total[r, c] / weight[r, c]
        if len(logs.get((r, c), ())) >= 2 and abs(mean) >= 2:
            want[int(r), int(c)] = (round(weight[r, c], 6), len(logs[r, c]), round(mean, 6))
    out = rust("fuel", NEWEST, revisions)
    got = {(a["row"], a["col"]): (round(a["samples"], 6), a["logs"], round((a["wish"] / a["old"] - 1) * 100, 6)) for a in out["reasons"] if not a["mirrored"]}
    same = got.keys() == want.keys() and all(np.allclose(got[k], want[k], atol=2e-6) for k in got)
    note = next(n for n in out["notes"] if "steady rows" in n)
    check(f"fuel revision {revisions}: {rows} samples, {len(want)} cells", same and note.startswith(f"{rows} "), note)


def wgdc(revision, cases):
    x, y, prior = table(revision, "WGDC (Base)")
    loop = refit.Loop(str(XDF), str(BINS[revision]))
    limit = table(revision, "WGDC Limit")[2][0, 0]
    samples = []
    for f in LOGS[revision]:
        d = load(f)
        p = {c: d[c].to_numpy(float) for c in ("Accel Ped. Pos. (%)", "Throttle Position", "RPM (RPM)", "Boost target (PSI)", "Boost (PSI)", "WGDC After PID (%)", "WGDC Base Value (%)", "MAF Req (wgdc) (g/s)")}
        ped, thr, rpm, tgt, boost, duty, base, maf = p.values()
        kept, seg = 0, d.seg.to_numpy()
        for i in np.where((ped >= 95) & (thr >= 78) & (rpm > 4000) & (tgt > 8))[0]:
            w = np.array([k for k in range(max(i - 5, 0), min(i + 6, len(d))) if seg[k] == seg[i]])
            if len(w) < 9 or np.ptp(tgt[w]) >= 0.5 or (boost - tgt)[w].mean() <= -5 or max(duty[w].mean(), duty[i]) >= limit - 1:
                continue
            sp = refit.recover_setpoint(x, y, prior, loop, base[w], maf[w]).mean()
            if not np.isfinite([sp, duty[w].mean(), boost[w].mean()]).all():
                continue
            kept += 1
            if (kept - 1) % 3 == 0 and sp >= 2.6:
                samples.append((sp, maf[w].mean(), duty[w].mean(), (boost - tgt)[w].mean()))
    s = pd.DataFrame(samples, columns=["sp", "mafreq", "duty", "err"])
    s["w"], s["T_star"] = 1.0, loop.invert(s.duty.to_numpy(), s.mafreq.to_numpy())
    out = rust("wgdc", revision, [revision])
    text = " ".join([out["summary"], *out["notes"]])
    check(f"wgdc revision {revision}: {len(s)} samples, mean error {s.err.mean():+.2f}", f"{len(s)} samples" in text and f"{s.err.mean():+.2f} psi" in text)
    # the archived solver, stopped before its last loop (which raises cells that have no data)
    keep_step, refit.MAX_STEP = refit.MAX_STEP, 1e9
    raws = []
    blend = refit.blend
    refit.blend = lambda m, *a: raws.append(m) or blend(m, *a)
    refit_round, refit.np.round = np.round, lambda a, n: a
    with contextlib.redirect_stdout(io.StringIO()):
        final, evidence, _ = refit.fit(s, x, y, prior)
    refit.MAX_STEP, refit.blend, refit.np.round = keep_step, blend, refit_round
    corners = refit.bilinear_weights(s.mafreq.to_numpy(), s.sp.to_numpy(), x, y)
    target = s.T_star - refit.K_PSI_TO_DUTY * s.err
    points = [[float(v) for c in cs for v in c] + [float(t)] for cs, t in zip(corners, target)]
    cases.append({"name": f"revision {revision}", "prior": prior.tolist(), "points": points, "evidence": evidence.tolist(), "raw": raws[0], "rising": final.tolist()})
    wish = {(a["row"], a["col"]): a["wish"] for a in out["reasons"]}
    worst = max((abs(final[k] - v) for k, v in wish.items()), default=0.0)
    check(f"wgdc revision {revision}: the wish of {len(wish)} cells", worst < 1e-4, f"largest difference {worst:.1e}")


if refit is None:
    print(f"skipped: the archived solver cannot be imported ({why_not})")
    sys.exit(2)
load_table = refit.load_current_table
for revisions in ([NEWEST], ALL):
    timing(revisions)
    fuel(revisions)
cases = []
for revision in CASES["wgdc"]:
    wgdc(revision, cases)
with tempfile.TemporaryDirectory(prefix="rules_compare_") as tmp:
    path = Path(tmp) / "refit.json"
    path.write_text(json.dumps(cases))
    run = subprocess.run(["cargo", "test", "-q", "-p", "tune-rules", "--lib", "same_as_the_archived", "--", "--nocapture"],
                         cwd=REPO, env={**os.environ, "RULES_REFIT_JSON": str(path)}, capture_output=True, text=True)
    print("\n".join("      " + l for l in run.stdout.splitlines() if "largest" in l))
    check("wgdc solver", run.returncode == 0 and "largest" in run.stdout, "" if run.returncode == 0 else run.stdout[-600:] + run.stderr[-600:])
print("no differences" if not bad else f"{len(bad)} differences")
sys.exit(bool(bad))
