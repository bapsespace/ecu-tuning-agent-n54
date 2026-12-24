//! A table's breakpoints, where a sample belongs on them, and the numbers per cell: the Python
//! program's `grid.py` and `hits.py`.
//!
//! **nearest**: cell edges halfway between neighbouring breakpoints; a sample on an edge belongs to
//! the smaller breakpoint. **bilinear** (how the ECU reads a table): a sample counts for the four
//! surrounding cells with weights, clamped at the table's edges. An axis may be descending or repeat
//! a value (the first occurrence counts).

use crate::series::{dwell, DEFAULT_GAP_S};
use crate::{Log, Mask, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

/// A table's axis values: `x` per column, `y` per row. A single-entry axis takes every sample.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Grid {
    /// Column breakpoints.
    pub x: Vec<f64>,
    /// Row breakpoints.
    pub y: Vec<f64>,
}

/// What to do with a sample beyond the table.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outside {
    /// It counts for the edge cell.
    #[default]
    Clamp,
    /// It is left out when more than half a step beyond the edge.
    Drop,
}

/// One log row placed on a table.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Sample {
    /// Index of the log.
    pub log: usize,
    /// Row in that log.
    pub row: usize,
    /// Value of the column channel.
    pub x: f64,
    /// Value of the row channel.
    pub y: f64,
    /// Value being summarised.
    pub z: f64,
    /// Dwell weight: the seconds the sample stands for.
    pub w: f64,
    /// Segment of the log (between time gaps).
    pub seg: usize,
}

/// A cell's numbers with every sample counted for its nearest cell.
#[derive(Debug, Clone, Serialize)]
pub struct NearestStat {
    /// Number of samples.
    pub n: usize,
    /// Sum of dwell weights, seconds.
    pub dwell_s: f64,
    /// Separate stays in the cell (consecutive rows of one segment).
    pub visits: usize,
    /// Number of logs with a sample here.
    pub logs: usize,
    /// Mean of z.
    pub mean: f64,
    /// Median of z.
    pub median: f64,
    /// Smallest z.
    pub min: f64,
    /// Largest z.
    pub max: f64,
    /// Standard deviation (n - 1); `None` for one sample.
    pub std: Option<f64>,
    /// 5th percentile.
    pub p05: f64,
    /// 95th percentile.
    pub p95: f64,
    /// Sum of z.
    pub sum: f64,
    /// Dwell-weighted mean (the plain mean when all weights are 0).
    pub wmean: f64,
}

/// A cell's numbers with every sample shared among its four surrounding cells.
#[derive(Debug, Clone, Serialize)]
pub struct BilinearStat {
    /// Sum of the lookup weights (a fractional sample count).
    pub n: f64,
    /// Weighted dwell, seconds.
    pub dwell_s: f64,
    /// Samples that touch the cell.
    pub samples: usize,
    /// Weighted mean of z.
    pub mean: f64,
    /// Weighted sum of z.
    pub sum: f64,
}

/// One cell that the samples reached, by either method.
#[derive(Debug, Clone, Serialize)]
pub struct CellStat {
    /// Row (index into `Grid::y`).
    pub row: usize,
    /// Column (index into `Grid::x`).
    pub col: usize,
    /// `None` when no sample is nearest to this cell.
    pub nearest: Option<NearestStat>,
    /// `None` when no sample has any weight here.
    pub bilinear: Option<BilinearStat>,
}

/// The breakpoints of one axis sorted by value, with their positions in the table.
struct Axis {
    values: Vec<f64>,
    pos: Vec<usize>,
    mids: Vec<f64>,
}

impl Axis {
    /// `None` for an empty axis or a NaN breakpoint.
    fn new(given: &[f64]) -> Option<Axis> {
        if given.is_empty() || given.iter().any(|v| v.is_nan()) {
            return None;
        }
        let mut sorted: Vec<(f64, usize)> = given.iter().copied().zip(0..).collect();
        sorted.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        sorted.dedup_by(|a, b| a.0 == b.0); // stable sort: the first occurrence stays
        let (values, pos): (Vec<f64>, Vec<usize>) = sorted.into_iter().unzip();
        let mids = values.windows(2).map(|w| (w[0] + w[1]) / 2.0).collect();
        Some(Axis { values, pos, mids })
    }

    fn dropped(&self, v: f64, outside: Outside) -> bool {
        let v_ = &self.values;
        let n = v_.len();
        outside == Outside::Drop
            && n > 1
            && (v < v_[0] - (v_[1] - v_[0]) / 2.0 || v > v_[n - 1] + (v_[n - 1] - v_[n - 2]) / 2.0)
    }

    fn nearest(&self, v: f64, outside: Outside) -> Option<usize> {
        if v.is_nan() || self.dropped(v, outside) {
            return None;
        }
        Some(self.pos[self.mids.partition_point(|&m| m < v)])
    }

    /// One or two (position, weight) pairs.
    fn bilinear(&self, v: f64) -> Vec<(usize, f64)> {
        let n = self.values.len();
        if n == 1 {
            return vec![(self.pos[0], 1.0)];
        }
        let v = v.max(self.values[0]).min(self.values[n - 1]);
        let i = (self.values.partition_point(|&b| b <= v).max(1) - 1).min(n - 2);
        let f = (v - self.values[i]) / (self.values[i + 1] - self.values[i]);
        vec![(self.pos[i], 1.0 - f), (self.pos[i + 1], f)]
    }
}

impl Grid {
    /// The nearest cell `(row, col)` of a point; `None` for NaN, for a dropped outside sample, or
    /// when an axis is empty or has a NaN breakpoint.
    pub fn locate(&self, x: f64, y: f64, outside: Outside) -> Option<(usize, usize)> {
        let col = Axis::new(&self.x)?.nearest(x, outside)?;
        let row = Axis::new(&self.y)?.nearest(y, outside)?;
        Some((row, col))
    }

    /// True when both axes have entries and only numbers, so samples can be placed.
    pub fn usable(&self) -> bool {
        Axis::new(&self.x).is_some() && Axis::new(&self.y).is_some()
    }
}

/// The samples of one log for [`cell_stats`]: the rows of `mask` (all when `None`) that have a
/// position on the grid and a value. `x` / `y` are channel names, `None` for a single-entry axis;
/// `z` `None` counts only (z = 0).
#[allow(clippy::too_many_arguments)]
pub fn samples(
    index: usize,
    log: &Log,
    grid: &Grid,
    x: Option<&str>,
    y: Option<&str>,
    z: Option<&str>,
    mask: Option<&Mask>,
    outside: Outside,
) -> Result<Vec<Sample>> {
    let column = |name: Option<&str>| name.map(|n| log.require(n)).transpose();
    let (x, y, z) = (column(x)?, column(y)?, column(z)?);
    let (Some(ax), Some(ay)) = (Axis::new(&grid.x), Axis::new(&grid.y)) else {
        return Ok(Vec::new());
    };
    let segs = log.segments(DEFAULT_GAP_S);
    let weights = dwell(&log.time, &segs);
    let mut out = Vec::new();
    for (seg, rows) in segs.iter().enumerate() {
        for row in rows.clone() {
            if mask.is_some_and(|m| !m.0.get(row).copied().unwrap_or(false)) {
                continue;
            }
            let xv = x.map_or(0.0, |c| c.values[row]);
            let yv = y.map_or(0.0, |c| c.values[row]);
            let zv = z.map_or(0.0, |c| c.values[row]);
            if ax.nearest(xv, outside).is_none() || ay.nearest(yv, outside).is_none() || zv.is_nan()
            {
                continue;
            }
            out.push(Sample {
                log: index,
                row,
                x: xv,
                y: yv,
                z: zv,
                w: weights[row],
                seg,
            });
        }
    }
    Ok(out)
}

/// Exactly rounded sum (Python's `math.fsum`).
pub fn fsum(values: impl IntoIterator<Item = f64>) -> f64 {
    let mut parts: Vec<f64> = Vec::new();
    let mut special = 0.0;
    for mut x in values {
        let original = x;
        let mut i = 0;
        for j in 0..parts.len() {
            let mut y = parts[j];
            if x.abs() < y.abs() {
                std::mem::swap(&mut x, &mut y);
            }
            let hi = x + y;
            let lo = y - (hi - x);
            if lo != 0.0 {
                parts[i] = lo;
                i += 1;
            }
            x = hi;
        }
        parts.truncate(i);
        if x.is_finite() {
            parts.push(x);
        } else {
            special += if original.is_finite() { x } else { original };
            parts.clear();
        }
    }
    if special != 0.0 {
        return special;
    }
    let Some(mut hi) = parts.pop() else {
        return 0.0;
    };
    let mut lo = 0.0;
    while let Some(y) = parts.pop() {
        let x = hi;
        hi = x + y;
        lo = y - (hi - x);
        if lo != 0.0 {
            break;
        }
    }
    // round-half-even correction across the remaining partials
    if parts
        .last()
        .is_some_and(|&p| (lo < 0.0 && p < 0.0) || (lo > 0.0 && p > 0.0))
    {
        let y = lo * 2.0;
        let x = hi + y;
        if y == x - hi {
            hi = x;
        }
    }
    hi
}

/// Linear interpolation between the closest ranks; `p` in 0..100. NaN for no values.
pub fn percentile(sorted: &[f64], p: f64) -> f64 {
    let Some(last) = sorted.len().checked_sub(1) else {
        return f64::NAN;
    };
    let pos = p / 100.0 * last as f64;
    let lo = (pos.floor() as usize).min(last);
    let hi = (lo + 1).min(last);
    sorted[lo] + (sorted[hi] - sorted[lo]) * (pos - lo as f64)
}

/// Per cell numbers of the samples, nearest and bilinear, sorted by (row, col). Samples with a NaN
/// x, y or z are left out; leave-outs beyond the table are decided by [`samples`]. Give the samples
/// in log then row order (as [`samples`] does): visits are counted from that order. An axis that is
/// empty or holds NaN gives no cells.
pub fn cell_stats(grid: &Grid, samples: &[Sample]) -> Vec<CellStat> {
    let (Some(ax), Some(ay)) = (Axis::new(&grid.x), Axis::new(&grid.y)) else {
        return Vec::new();
    };
    #[derive(Default)]
    struct Near<'a> {
        list: Vec<&'a Sample>,
        visits: usize,
    }
    #[derive(Default)]
    struct Bi {
        n: Vec<f64>,
        dwell: Vec<f64>,
        z: Vec<f64>,
    }
    let mut near: BTreeMap<(usize, usize), Near> = BTreeMap::new();
    let mut bi: BTreeMap<(usize, usize), Bi> = BTreeMap::new();
    let mut previous: Option<(&Sample, (usize, usize))> = None;
    for s in samples {
        if s.x.is_nan() || s.y.is_nan() || s.z.is_nan() {
            continue;
        }
        let (Some(col), Some(row)) = (
            ax.nearest(s.x, Outside::Clamp),
            ay.nearest(s.y, Outside::Clamp),
        ) else {
            continue;
        };
        let cell = near.entry((row, col)).or_default();
        let same_visit = previous.is_some_and(|(p, c)| {
            c == (row, col)
                && p.log == s.log
                && p.seg == s.seg
                && p.row.checked_add(1) == Some(s.row)
        });
        if !same_visit {
            cell.visits += 1;
        }
        cell.list.push(s);
        previous = Some((s, (row, col)));
        let xs = ax.bilinear(s.x);
        for (j, wy) in ay.bilinear(s.y) {
            for &(i, wx) in &xs {
                let b = wy * wx;
                if b > 0.0 {
                    let c = bi.entry((j, i)).or_default();
                    c.n.push(b);
                    c.dwell.push(b * s.w);
                    c.z.push(b * s.z);
                }
            }
        }
    }
    let mut cells: BTreeMap<(usize, usize), CellStat> = BTreeMap::new();
    let empty = |(row, col)| CellStat {
        row,
        col,
        nearest: None,
        bilinear: None,
    };
    for (key, c) in near {
        let n = c.list.len();
        let mut sorted: Vec<f64> = c.list.iter().map(|s| s.z).collect();
        sorted.sort_by(f64::total_cmp);
        let total = fsum(c.list.iter().map(|s| s.z));
        let mean = total / n as f64;
        let wsum = fsum(c.list.iter().map(|s| s.w));
        let std = (n > 1).then(|| {
            (fsum(c.list.iter().map(|s| (s.z - mean) * (s.z - mean))) / (n - 1) as f64).sqrt()
        });
        cells.entry(key).or_insert_with(|| empty(key)).nearest = Some(NearestStat {
            n,
            dwell_s: wsum,
            visits: c.visits,
            logs: c.list.iter().map(|s| s.log).collect::<HashSet<_>>().len(),
            mean,
            median: percentile(&sorted, 50.0),
            min: sorted[0],
            max: sorted[n - 1],
            std,
            p05: percentile(&sorted, 5.0),
            p95: percentile(&sorted, 95.0),
            sum: total,
            wmean: if wsum > 0.0 {
                fsum(c.list.iter().map(|s| s.z * s.w)) / wsum
            } else {
                mean
            },
        });
    }
    for (key, c) in bi {
        // plain left-to-right sums, as the Python accumulators
        let total = |v: &[f64]| v.iter().fold(0.0, |a, b| a + b);
        let (n, z) = (total(&c.n), total(&c.z));
        cells.entry(key).or_insert_with(|| empty(key)).bilinear = Some(BilinearStat {
            n,
            dwell_s: total(&c.dwell),
            samples: c.n.len(),
            mean: z / n,
            sum: z,
        });
    }
    cells.into_values().collect()
}
