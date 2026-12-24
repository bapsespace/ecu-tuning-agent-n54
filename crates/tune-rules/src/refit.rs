//! The solver of the wastegate rule: least squares over the whole table, then a table that rises both ways.
//! The same mathematics as the author's earlier Python refit; no knowledge of cars.

/// A table as rows of columns.
pub(crate) type Matrix = Vec<Vec<f64>>;

/// Pull of the change toward its neighbours' and toward 0.
const LAPLACIAN: f64 = 0.5;
const RIDGE: f64 = 0.3;
const EVIDENCE_RESIST: f64 = 50.0;

/// One measured point: its four (row, column, weight) and the table value it asks for.
pub(crate) struct Point {
    pub corners: [(usize, usize, f64); 4],
    pub value: f64,
}

/// Sum of the lookup weights per cell.
pub(crate) fn evidence(points: &[Point], rows: usize, cols: usize) -> Matrix {
    let mut out = vec![vec![0.0; cols]; rows];
    for (r, c, w) in points.iter().flat_map(|p| p.corners) {
        out[r][c] += w;
    }
    out
}

/// The table that fits the points best while its change from `prior` stays small and smooth.
/// `None` when the numbers are not finite.
pub(crate) fn least_squares(points: &[Point], prior: &Matrix) -> Option<Matrix> {
    let (rows, cols) = (prior.len(), prior.first()?.len());
    let n = rows * cols;
    let mut a = vec![vec![0.0; n]; n];
    let mut b = vec![0.0; n];
    for p in points {
        let now: f64 = p.corners.iter().map(|(r, c, w)| prior[*r][*c] * w).sum();
        for (r, c, w) in p.corners {
            b[r * cols + c] += w * (p.value - now);
            for (r2, c2, w2) in p.corners {
                a[r * cols + c][r2 * cols + c2] += w * w2;
            }
        }
    }
    for (i, row) in a.iter_mut().enumerate() {
        row[i] += RIDGE;
    }
    let mut couple = |i: usize, j: usize| {
        a[i][i] += LAPLACIAN;
        a[j][j] += LAPLACIAN;
        a[i][j] -= LAPLACIAN;
        a[j][i] -= LAPLACIAN;
    };
    for r in 0..rows {
        for c in 0..cols {
            if c + 1 < cols {
                couple(r * cols + c, r * cols + c + 1);
            }
            if r + 1 < rows {
                couple(r * cols + c, (r + 1) * cols + c);
            }
        }
    }
    let change = cholesky(a, b)?;
    let fitted = |r: usize, c: usize| prior[r][c] + change[r * cols + c];
    Some((0..rows).map(|r| (0..cols).map(|c| fitted(r, c)).collect()).collect())
}

/// Solves `a x = b` for a symmetric positive definite `a`.
fn cholesky(mut a: Matrix, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    for i in 0..n {
        for j in 0..=i {
            let sum: f64 = (0..j).map(|k| a[i][k] * a[j][k]).sum();
            let v = a[i][j] - sum;
            if i == j {
                if !(v > 0.0 && v.is_finite()) {
                    return None;
                }
                a[i][i] = v.sqrt();
            } else {
                a[i][j] = v / a[j][j];
            }
        }
    }
    for i in 0..n {
        let sum: f64 = (0..i).map(|k| a[i][k] * b[k]).sum();
        b[i] = (b[i] - sum) / a[i][i];
    }
    for i in (0..n).rev() {
        let sum: f64 = (i + 1..n).map(|k| a[k][i] * b[k]).sum();
        b[i] = (b[i] - sum) / a[i][i];
    }
    b.iter().all(|v| v.is_finite()).then_some(b)
}

/// The nearest rising sequence (weighted least squares, pool adjacent violators).
fn isotonic(values: &[f64], weights: &[f64]) -> Vec<f64> {
    let mut pools: Vec<(f64, f64, usize)> = Vec::new();
    for (v, w) in values.iter().zip(weights) {
        let mut last = (w * v, *w, 1);
        while let Some(before) = pools.last().copied() {
            if before.0 / before.1 <= last.0 / last.1 + 1e-12 {
                break;
            }
            pools.pop();
            last = (before.0 + last.0, before.1 + last.1, before.2 + last.2);
        }
        pools.push(last);
    }
    pools
        .iter()
        .flat_map(|(sum, w, n)| std::iter::repeat_n(sum / w, *n))
        .collect()
}

/// Makes a table rise with row and column; cells with evidence resist being moved.
pub(crate) fn rising(mut m: Matrix, evidence: &Matrix) -> Matrix {
    let weight = |r: usize, c: usize| 1.0 + EVIDENCE_RESIST * evidence[r][c].min(20.0) / 20.0;
    let (rows, cols) = (m.len(), m.first().map_or(0, Vec::len));
    for _ in 0..100 {
        let mut moved: f64 = 0.0;
        for c in 0..cols {
            let v: Vec<f64> = (0..rows).map(|r| m[r][c]).collect();
            let w: Vec<f64> = (0..rows).map(|r| weight(r, c)).collect();
            for (r, new) in isotonic(&v, &w).into_iter().enumerate() {
                moved = moved.max((new - m[r][c]).abs());
                m[r][c] = new;
            }
        }
        for (r, row) in m.iter_mut().enumerate() {
            let w: Vec<f64> = (0..cols).map(|c| weight(r, c)).collect();
            let new = isotonic(row, &w);
            for (a, b) in new.iter().zip(row.iter()) {
                moved = moved.max((a - b).abs());
            }
            *row = new;
        }
        if moved < 1e-6 {
            break;
        }
    }
    m
}

/// Shrinks the wanted changes until the table rises both ways and no step between neighbours is larger than
/// `max(max_step, the old step)`. A change is never enlarged and never changes sign.
pub(crate) fn shrink(old: &Matrix, want: &Matrix, max_step: f64) -> Matrix {
    let (rows, cols) = (old.len(), old.first().map_or(0, Vec::len));
    let mut change = want.clone();
    for _ in 0..2000 {
        let mut moved = false;
        for r in 0..rows {
            for c in 0..cols {
                if change[r][c] == 0.0 {
                    continue;
                }
                let now = |r: usize, c: usize| old[r][c] + change[r][c];
                let (mut low, mut high) = (f64::NEG_INFINITY, f64::INFINITY);
                let mut before = |r2: usize, c2: usize| {
                    low = low.max(now(r2, c2));
                    high = high.min(now(r2, c2) + max_step.max(old[r][c] - old[r2][c2]));
                };
                if r > 0 {
                    before(r - 1, c);
                }
                if c > 0 {
                    before(r, c - 1);
                }
                let mut after = |r2: usize, c2: usize| {
                    high = high.min(now(r2, c2));
                    low = low.max(now(r2, c2) - max_step.max(old[r2][c2] - old[r][c]));
                };
                if r + 1 < rows {
                    after(r + 1, c);
                }
                if c + 1 < cols {
                    after(r, c + 1);
                }
                let wish = change[r][c];
                // toward 0 only: up is cut by the ceiling, down by the floor
                let new = if wish > 0.0 {
                    wish.min(high - old[r][c]).max(0.0)
                } else {
                    wish.max(low - old[r][c]).min(0.0)
                };
                if (new - wish).abs() > 1e-9 {
                    change[r][c] = new;
                    moved = true;
                }
            }
        }
        if !moved {
            return change;
        }
    }
    // did not settle: change nothing rather than something half right
    vec![vec![0.0; cols]; rows]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isotonic_pools_by_weight() {
        assert_eq!(isotonic(&[1.0, 2.0, 3.0], &[1.0; 3]), [1.0, 2.0, 3.0]);
        assert_eq!(isotonic(&[3.0, 1.0], &[1.0, 3.0]), [1.5, 1.5]);
        assert_eq!(isotonic(&[1.0, 4.0, 2.0, 0.0], &[1.0; 4]), [1.0, 2.0, 2.0, 2.0]);
    }

    #[test]
    fn a_point_moves_its_cells_most_and_the_rest_a_little() {
        let prior = vec![vec![10.0, 11.0, 12.0], vec![12.0, 13.0, 14.0]];
        let points: Vec<Point> = (0..20)
            .map(|_| Point {
                corners: [(0, 1, 1.0), (0, 2, 0.0), (1, 1, 0.0), (1, 2, 0.0)],
                value: 12.0,
            })
            .collect();
        let m = least_squares(&points, &prior).unwrap();
        assert!(m[0][1] > 11.9 && m[0][1] < 12.0);
        assert!(m[1][2] > 14.0 && m[1][2] < m[0][1] - 11.0 + 14.0);
        assert!(least_squares(&points, &vec![vec![f64::NAN; 3]; 2]).is_none());
    }

    #[test]
    fn shrinking_keeps_the_table_rising() {
        let old = vec![vec![0.0, 2.0, 4.0], vec![1.0, 8.0, 14.0]];
        // up: stopped by the cell to the right, then the step from the left
        let up = shrink(&old, &vec![vec![0.0, 3.0, 0.0], vec![0.0; 3]], 6.0);
        assert_eq!(up[0][1], 2.0);
        let step = shrink(&old, &vec![vec![0.0; 3], vec![0.0, 3.0, 0.0]], 6.0);
        assert_eq!(step[1][1], 0.0); // 8 - 1 = 7 and 8 - 2 = 6 are the old steps
        let down = shrink(&old, &vec![vec![0.0, -3.0, 0.0], vec![0.0; 3]], 6.0);
        assert_eq!(down[0][1], 0.0); // the step to the cell below would grow past 6
                                     // two neighbours that move together may both move
        let both = shrink(&old, &vec![vec![0.0; 3], vec![0.0, -2.0, -2.0]], 6.0);
        assert_eq!(both[1], [0.0, -2.0, -2.0]);
    }

    /// The archived Python program on the same points: `tools/rules_compare.py` writes the file.
    #[test]
    fn same_as_the_archived_program() {
        let Some(path) = std::env::var_os("RULES_REFIT_JSON") else {
            println!("skipped: run tools/rules_compare.py");
            return;
        };
        let j: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let list =
            |v: &serde_json::Value| -> Vec<f64> { v.as_array().unwrap().iter().map(|a| a.as_f64().unwrap()).collect() };
        let matrix = |v: &serde_json::Value| -> Matrix { v.as_array().unwrap().iter().map(list).collect() };
        for case in j.as_array().unwrap() {
            let prior = matrix(&case["prior"]);
            let points: Vec<Point> = matrix(&case["points"])
                .iter()
                .map(|p| Point {
                    corners: std::array::from_fn(|k| (p[3 * k] as usize, p[3 * k + 1] as usize, p[3 * k + 2])),
                    value: p[12],
                })
                .collect();
            let seen = evidence(&points, prior.len(), prior[0].len());
            let raw = least_squares(&points, &prior).unwrap();
            let done = rising(raw.clone(), &seen);
            for (name, got, tolerance) in [("evidence", &seen, 1e-9), ("raw", &raw, 1e-7), ("rising", &done, 1e-5)] {
                let want = matrix(&case[name]);
                let worst = got
                    .iter()
                    .flatten()
                    .zip(want.iter().flatten())
                    .map(|(a, b)| (a - b).abs())
                    .fold(0.0, f64::max);
                println!(
                    "{} {name}: {} points, largest difference {worst:.1e}",
                    case["name"],
                    points.len()
                );
                assert!(worst < tolerance);
            }
        }
    }
}
