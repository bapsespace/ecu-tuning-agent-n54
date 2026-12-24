//! Which tables and cells differ between two bins. Raw bytes are compared, so it never depends on rounding.

use serde::Serialize;

use crate::table::{axis_raws, cell_raws, element_size, Evaluator, Raw};
use crate::xdf::{Body, TableDef, Xdf};
use crate::{Bin, CellChange};

/// A table that differs.
#[derive(Debug, Serialize, Clone)]
pub struct TableChange {
    /// Table id.
    pub id: String,
    /// Title.
    pub title: String,
    /// Category names, outermost first.
    pub categories: Vec<String>,
    /// The changed cells.
    pub cells: Vec<CellChange>,
    /// Cells the table has.
    pub cells_total: usize,
    /// `x` and/or `y`: drawn axes whose bytes changed.
    pub axes_changed: Vec<String>,
}

/// A table that could not be compared.
#[derive(Debug, Serialize, Clone)]
pub struct UncomparedTable {
    /// Table id.
    pub id: String,
    /// Title.
    pub title: String,
    /// The reason.
    pub why: String,
}

/// The differences between two bins.
#[derive(Debug, Serialize, Clone)]
pub struct Diff {
    /// Set to both lengths if the bins differ in size: they are then not two versions of the same software.
    pub size_mismatch: Option<(usize, usize)>,
    /// Changed tables, in XDF order.
    pub tables: Vec<TableChange>,
    /// Tables that could not be read.
    pub not_compared: Vec<UncomparedTable>,
    /// Number of tables compared.
    pub tables_compared: usize,
    /// Bytes that differ between the files.
    pub bytes_differing: usize,
    /// Positions of differing bytes that no table's cells or drawn axes cover.
    pub outside: Vec<usize>,
}

type Compared = (Vec<CellChange>, Vec<String>, Vec<(usize, usize)>);

fn compare(def: &TableDef, body: &Body, a: &[u8], b: &[u8]) -> Result<Compared, String> {
    let (za, zb) = (
        cell_raws(&body.z, def.rows, def.cols, a)?,
        cell_raws(&body.z, def.rows, def.cols, b)?,
    );
    let size = element_size(&body.z.storage)?;
    let mut spans: Vec<(usize, usize)> = za.iter().map(|&(at, _)| (at, size)).collect();
    let mut axes = Vec::new();
    // only the axes TunerPro draws: the dummy axis of a scalar often points at the cell's own bytes
    for (name, axis, shown) in [("x", &body.x, def.cols > 1), ("y", &body.y, def.rows > 1)] {
        if !shown {
            continue;
        }
        if let (Some(ra), Some(rb)) = (axis_raws(axis, a)?, axis_raws(axis, b)?) {
            let size = element_size(&axis.storage)?;
            spans.extend(ra.iter().map(|&(at, _)| (at, size)));
            if ra.iter().map(|p| p.1).ne(rb.iter().map(|p| p.1)) {
                axes.push(name.to_string());
            }
        }
    }
    let mut cells = Vec::new();
    if za.iter().map(|p| p.1).ne(zb.iter().map(|p| p.1)) {
        let mut ea = Evaluator::new(&body.z, a, body.default_bits)?;
        let mut eb = Evaluator::new(&body.z, b, body.default_bits)?;
        for (i, (&(_, Raw(old)), &(_, Raw(new)))) in za.iter().zip(&zb).enumerate() {
            if old != new {
                cells.push(CellChange {
                    table: def.id.clone(),
                    row: i / def.cols,
                    col: i % def.cols,
                    old: ea.value(Raw(old)).unwrap_or(f64::NAN),
                    new: eb.value(Raw(new)).unwrap_or(f64::NAN),
                    raw_old: old,
                    raw_new: new,
                });
            }
        }
    }
    Ok((cells, axes, spans))
}

/// Compare every table of the XDF in two bins.
pub fn diff(xdf: &Xdf, a: &Bin, b: &Bin) -> Diff {
    let (a, b) = (a.bytes(), b.bytes());
    let mut covered = vec![false; a.len().max(b.len())];
    let mut tables = Vec::new();
    let mut not_compared = Vec::new();
    for def in xdf.tables() {
        let result = match &def.body {
            Some(body) => compare(def, body, a, b),
            None => Err(def.problem.clone().unwrap_or_default()),
        };
        match result {
            Ok((cells, axes_changed, spans)) => {
                for (at, size) in spans {
                    if let Some(s) = covered.get_mut(at..at + size) {
                        s.fill(true);
                    }
                }
                if !cells.is_empty() || !axes_changed.is_empty() {
                    tables.push(TableChange {
                        id: def.id.clone(),
                        title: def.title.clone(),
                        categories: def.categories.clone(),
                        cells,
                        cells_total: def.rows * def.cols,
                        axes_changed,
                    });
                }
            }
            Err(why) => not_compared.push(UncomparedTable {
                id: def.id.clone(),
                title: def.title.clone(),
                why,
            }),
        }
    }
    // a byte only one of the files has counts as differing
    let differing: Vec<usize> = (0..covered.len()).filter(|&i| a.get(i) != b.get(i)).collect();
    Diff {
        size_mismatch: (a.len() != b.len()).then_some((a.len(), b.len())),
        tables_compared: xdf.tables().len() - not_compared.len(),
        tables,
        not_compared,
        bytes_differing: differing.len(),
        outside: differing.into_iter().filter(|&i| !covered[i]).collect(),
    }
}
