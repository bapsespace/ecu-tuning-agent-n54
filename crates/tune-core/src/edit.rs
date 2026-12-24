//! Writing cell values with TunerPro's rounding, on exact fractions. A value that does not fit is refused,
//! never clamped, and nothing but the cells asked for changes.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::rational::Rat;
use crate::table::{element_size, offset, read_raw, Evaluator, Raw};
use crate::xdf::{Limit, TableDef, Xdf, FLAG_FLOAT, OUTPUT_STRING};
use crate::{Bin, Error, Result};

/// Set one cell of a table to a displayed value.
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct CellEdit {
    /// Table id or exact title.
    pub table: String,
    /// Row, counted from 0.
    pub row: usize,
    /// Column, counted from 0.
    pub col: usize,
    /// The value in displayed units.
    pub value: f64,
}

/// One cell before and after. `raw_old == raw_new` means the asked value is what the cell already holds.
#[derive(Debug, Serialize, Clone)]
pub struct CellChange {
    /// Table id.
    pub table: String,
    /// Row.
    pub row: usize,
    /// Column.
    pub col: usize,
    /// Value before.
    pub old: f64,
    /// Value as stored now.
    pub new: f64,
    /// Stored number before.
    pub raw_old: i64,
    /// Stored number now.
    pub raw_new: i64,
}

/// The result of [`apply`].
#[derive(Debug, Clone)]
pub struct Applied {
    /// A new bin; the input is unchanged.
    pub bin: Bin,
    /// Every edited cell once, in the order first edited.
    pub changes: Vec<CellChange>,
}

/// value = a * raw + b, plus what the stored integer can hold.
struct Codec {
    a: Rat,
    b: Rat,
    size: usize,
    flags: i64,
}

impl Codec {
    fn for_table(def: &TableDef, place: &str) -> Result<Codec> {
        let z = &def.body()?.z;
        let refuse = |why: String| Error::Unsupported(format!("{place}: {why}"));
        if z.output == OUTPUT_STRING {
            return Err(refuse("its cells are text, not numbers".into()));
        }
        if z.storage.flags & FLAG_FLOAT != 0 {
            return Err(refuse("writing float cells is not supported".into()));
        }
        let size = element_size(&z.storage).map_err(refuse)?;
        let (a, b) = match &z.equation {
            None => (Rat::int(1), Rat::ZERO),
            Some(eq) => eq.affine(z.cell_variable()).ok_or_else(|| {
                refuse(format!(
                    "the formula {:?} can't be turned back into a raw number exactly (only plain a*X+b formulas can)",
                    eq.text()
                ))
            })?,
        };
        if a.is_zero() {
            return Err(refuse(
                "its formula doesn't depend on the cell, nothing to write".into(),
            ));
        }
        Ok(Codec {
            a,
            b,
            size,
            flags: z.storage.flags,
        })
    }

    fn raw_range(&self) -> (i64, i64) {
        let bits = 8 * self.size as u32;
        if self.flags & 0x01 != 0 {
            (-(1i64 << (bits - 1)), (1i64 << (bits - 1)) - 1)
        } else {
            (0, (1i64 << bits) - 1)
        }
    }

    fn value(&self, raw: i64) -> Option<Rat> {
        self.a.mul(Rat::int(raw))?.add(self.b)
    }

    fn encode(&self, def: &TableDef, v: Rat, place: &str) -> Result<i64> {
        let overflow = || Error::Refused(format!("{place}: the numbers are too large to compute exactly"));
        let z = &def.body()?.z;
        // a value within half a raw step of a limit rounds to the limit's own raw number
        let slack = self.a.abs().and_then(|a| a.div(Rat::int(2))).ok_or_else(overflow)?;
        for (limit, above) in [(z.limit_high, true), (z.limit_low, false)] {
            let Some(limit) = limit else { continue };
            let Limit::Value(limit) = limit else {
                return Err(Error::Refused(format!(
                    "{place}: the table's limit is not a usable number"
                )));
            };
            let (edge, wrong, word) = if above {
                (limit.add(slack), Ordering::Greater, "above the table's maximum")
            } else {
                (limit.sub(slack), Ordering::Less, "below the table's minimum")
            };
            if edge.and_then(|e| v.cmp(e)).ok_or_else(overflow)? == wrong {
                return Err(Error::Refused(format!(
                    "{place}: {} is {word} {}",
                    v.show(),
                    limit.show()
                )));
            }
        }
        let raw = v
            .sub(self.b)
            .and_then(|x| x.div(self.a))
            .and_then(Rat::round_tie_odd)
            .ok_or_else(overflow)?;
        let (low, high) = self.raw_range();
        i64::try_from(raw)
            .ok()
            .filter(|r| (low..=high).contains(r))
            .ok_or_else(|| {
                let range = [self.value(low), self.value(high)].map(|r| r.map_or("?".into(), Rat::show));
                Error::Refused(format!(
                    "{place}: {} does not fit this {}-bit cell, which holds {} to {}",
                    v.show(),
                    8 * self.size,
                    range[0],
                    range[1]
                ))
            })
    }
}

fn write_raw(data: &mut [u8], at: usize, size: usize, flags: i64, raw: i64) -> Option<()> {
    let out = data.get_mut(at..at.checked_add(size)?)?;
    let bytes = raw.to_le_bytes();
    out.copy_from_slice(bytes.get(..size)?);
    if flags & 0x02 == 0 {
        out.reverse();
    }
    Some(())
}

/// Apply all edits to a copy of the bin, or none. Later edits of the same cell win. Every value is checked
/// against the storage range and the XDF's limits; nothing is clamped.
pub fn apply(xdf: &Xdf, bin: &Bin, edits: &[CellEdit]) -> Result<Applied> {
    let data = bin.bytes();
    let mut out = data.to_vec();
    let mut changes: Vec<CellChange> = Vec::new();
    let mut writes: Vec<(usize, usize, i64)> = Vec::new(); // offset, size, flags of each change
    let mut seen: BTreeMap<(&str, usize, usize), usize> = BTreeMap::new();
    for edit in edits {
        let def = xdf.find(&edit.table)?;
        let place = format!("[{}] \"{}\" row {}, column {}", def.id, def.title, edit.row, edit.col);
        let codec = Codec::for_table(def, &place)?;
        if edit.row >= def.rows || edit.col >= def.cols {
            return Err(Error::Refused(format!(
                "{place}: outside the table, which has {} rows and {} columns (counted from 0)",
                def.rows, def.cols
            )));
        }
        let value = Rat::from_f64(edit.value)
            .ok_or_else(|| Error::Refused(format!("{place}: {} is not a usable number", edit.value)))?;
        let body = def.body()?;
        let at = offset(
            &body.z.storage,
            codec.size,
            (edit.row, edit.col),
            (def.rows, def.cols),
            data.len(),
        )
        .map_err(|e| Error::BinMismatch(format!("{place}: {e}")))?;
        let raw_new = codec.encode(def, value, &place)?;
        let outside = || Error::BinMismatch(format!("{place}: outside the bin"));
        let Raw(raw_old) = read_raw(data, at, codec.size, codec.flags).ok_or_else(outside)?;
        let mut eval = Evaluator::new(&body.z, data, body.default_bits).map_err(Error::BinMismatch)?;
        let new = eval.value(Raw(raw_new)).unwrap_or(f64::NAN);
        let change = CellChange {
            table: def.id.clone(),
            row: edit.row,
            col: edit.col,
            old: eval.value(Raw(raw_old)).unwrap_or(f64::NAN),
            new,
            raw_old,
            raw_new,
        };
        let index = *seen.entry((&def.id, edit.row, edit.col)).or_insert(changes.len());
        match changes.get_mut(index) {
            Some(existing) => *existing = change,
            None => {
                changes.push(change);
                writes.push((at, codec.size, codec.flags));
            }
        }
    }
    for (change, &(at, size, flags)) in changes.iter().zip(&writes) {
        write_raw(&mut out, at, size, flags, change.raw_new)
            .ok_or_else(|| Error::BinMismatch("write outside the bin".into()))?;
    }
    // Two tables can share bytes: refuse edits that disagree about them.
    for (change, &(at, size, flags)) in changes.iter().zip(&writes) {
        if read_raw(&out, at, size, flags) != Some(Raw(change.raw_new)) {
            return Err(Error::Refused(format!(
                "[{}] row {}, column {}: another edit writes a different value to the same bytes",
                change.table, change.row, change.col
            )));
        }
    }
    Ok(Applied {
        bin: Bin::from_bytes(out),
        changes,
    })
}
