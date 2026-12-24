//! The tables the rules read and write, found by exact title and checked before use.

use tune_core::{read_table, Bin, TableView, Xdf};

pub(crate) const TIMING: [&str; 4] = ["Timing (Main)", "Timing (Map 2)", "Timing (Map 3)", "Timing (Map 4)"];
pub(crate) const SCALAR: [&str; 4] = [
    "Fuel Scalar",
    "Fuel Scalar (Map 2)",
    "Fuel Scalar (Map 3)",
    "Fuel Scalar (Map 4)",
];
pub(crate) const LAMBDA: [&str; 4] = ["Fuel (Main)", "Fuel (Map 2)", "Fuel (Map 3)", "Fuel (Map 4)"];
pub(crate) const LOAD: [&str; 4] = [
    "Load Target per Gear",
    "Load Target per Gear (Map 2)",
    "Load Target per Gear (Map 3)",
    "Load Target per Gear (Map 4)",
];
pub(crate) const WGDC: &str = "WGDC (Base)";
pub(crate) const PSI_PER_MPA: f64 = 145.0377;

/// What the axes of a table must look like (some maps are shown with swapped axes in some XDFs).
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Axes {
    /// Columns load, rows rpm.
    LoadRpm,
    /// Columns rpm, rows load.
    RpmLoad,
    /// Columns rpm, rows gear.
    RpmGear,
    /// Columns airflow g/s, rows pressure ratio.
    AirRatio,
    /// Only strictly rising, no meaning checked.
    Any,
}

fn rising(v: &[f64]) -> bool {
    v.iter().all(|a| a.is_finite()) && v.windows(2).all(|w| w[1] > w[0])
}

fn plausible(v: &[f64], low: f64, high: f64, last_at_least: f64) -> bool {
    v.iter().all(|a| (low..=high).contains(a)) && v.last().is_some_and(|a| *a >= last_at_least)
}

/// Reads a table by exact title; refuses another shape, unusable axes and cells that are not numbers.
pub(crate) fn load(xdf: &Xdf, bin: &Bin, title: &str, shape: (usize, usize), axes: Axes) -> Result<TableView, String> {
    let mut hits = xdf.tables().iter().filter(|t| t.title == title);
    let def = hits.next().ok_or_else(|| format!("the XDF has no table \"{title}\""))?;
    if hits.next().is_some() {
        return Err(format!("the XDF has more than one table \"{title}\""));
    }
    if (def.rows, def.cols) != shape {
        return Err(format!(
            "\"{title}\" is {} x {} here, not {} x {}",
            def.rows, def.cols, shape.0, shape.1
        ));
    }
    let view = read_table(def, bin).map_err(|e| e.to_string())?;
    if view.cells.iter().flatten().any(|v| !v.is_finite()) {
        return Err(format!("\"{title}\" holds cells that are not numbers"));
    }
    let (x, y) = (&view.x.values, &view.y.values);
    if (shape.1 > 1 && !rising(x)) || (shape.0 > 1 && !rising(y)) {
        return Err(format!(
            "the axes of \"{title}\" do not rise strictly in this bin (a stock bin needs a base tune first)"
        ));
    }
    let load = |v: &[f64]| plausible(v, 0.0, 400.0, 30.0);
    let rpm = |v: &[f64]| plausible(v, 0.0, 10_000.0, 3000.0);
    let fits = match axes {
        Axes::Any => true,
        Axes::LoadRpm => load(x) && rpm(y),
        Axes::RpmLoad => rpm(x) && load(y),
        Axes::RpmGear => rpm(x),
        Axes::AirRatio => plausible(x, 0.0, 1000.0, 100.0) && plausible(y, 0.5, 5.0, 1.5),
    };
    if !fits {
        return Err(format!(
            "the axes of \"{title}\" are not what they should be (swapped?)"
        ));
    }
    Ok(view)
}

pub(crate) fn slot_index(slot: u8) -> Option<usize> {
    (1..=4).contains(&slot).then(|| usize::from(slot) - 1)
}

pub(crate) fn timing(xdf: &Xdf, bin: &Bin, i: usize) -> Result<TableView, String> {
    load(xdf, bin, TIMING[i], (20, 16), Axes::LoadRpm)
}

pub(crate) fn scalar(xdf: &Xdf, bin: &Bin, i: usize) -> Result<TableView, String> {
    load(xdf, bin, SCALAR[i], (16, 16), Axes::LoadRpm)
}

pub(crate) fn lambda(xdf: &Xdf, bin: &Bin, i: usize) -> Result<TableView, String> {
    load(xdf, bin, LAMBDA[i], (18, 17), Axes::LoadRpm)
}

pub(crate) fn load_target(xdf: &Xdf, bin: &Bin, i: usize) -> Result<TableView, String> {
    load(xdf, bin, LOAD[i], (6, 16), Axes::RpmGear)
}

pub(crate) fn wgdc(xdf: &Xdf, bin: &Bin) -> Result<TableView, String> {
    load(xdf, bin, WGDC, (20, 16), Axes::AirRatio)
}

/// The rail pressure the ECU asks for, psi. Its axis labels are swapped in the XDF; the values are not.
pub(crate) fn rail_target(xdf: &Xdf, bin: &Bin) -> Result<TableView, String> {
    let title = "Fuel Pressure Target (Homo)";
    let mut t = load(xdf, bin, title, (8, 8), Axes::RpmLoad)?;
    if !t.units.contains("MPa") {
        return Err(format!("\"{title}\" is not in MPa here"));
    }
    t.cells.iter_mut().flatten().for_each(|v| *v *= PSI_PER_MPA);
    Ok(t)
}

/// Same axes and every cell within `tolerance` (0 = the same stored values).
pub(crate) fn same(a: &TableView, b: &TableView, tolerance: f64) -> bool {
    a.x.values == b.x.values
        && a.y.values == b.y.values
        && a.cells.len() == b.cells.len()
        && a.cells
            .iter()
            .flatten()
            .zip(b.cells.iter().flatten())
            .all(|(p, q)| (p - q).abs() <= tolerance)
}

/// The four (row, column, weight) of a bilinear lookup, clamped at the edges, lower breakpoints first.
/// Axes must rise strictly ([`load`] checks it).
pub(crate) fn corners(t: &TableView, x: f64, y: f64) -> [(usize, usize, f64); 4] {
    let (i0, i1, fx) = place(&t.x.values, x);
    let (j0, j1, fy) = place(&t.y.values, y);
    [
        (j0, i0, (1.0 - fx) * (1.0 - fy)),
        (j0, i1, fx * (1.0 - fy)),
        (j1, i0, (1.0 - fx) * fy),
        (j1, i1, fx * fy),
    ]
}

fn place(axis: &[f64], v: f64) -> (usize, usize, f64) {
    let last = axis.len().saturating_sub(1);
    if last == 0 {
        return (0, 0, 0.0);
    }
    let v = v.clamp(axis[0], axis[last]);
    let i = (axis.partition_point(|b| *b <= v).max(1) - 1).min(last - 1);
    (i, i + 1, (v - axis[i]) / (axis[i + 1] - axis[i]))
}

/// The table's own value at a point; NaN for a NaN point.
pub(crate) fn lookup(t: &TableView, x: f64, y: f64) -> f64 {
    if x.is_nan() || y.is_nan() {
        return f64::NAN;
    }
    corners(t, x, y).iter().map(|(r, c, w)| t.cells[*r][*c] * w).sum()
}

/// The nearest breakpoint; halfway belongs to the smaller one.
pub(crate) fn nearest(axis: &[f64], v: f64) -> usize {
    axis.windows(2).take_while(|w| (w[0] + w[1]) / 2.0 < v).count()
}
