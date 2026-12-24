//! Where a table's bytes are in the bin, and its values as TunerPro shows them.

use std::collections::HashMap;

use serde::Serialize;

use crate::xdf::{Axis, Storage, TableDef, FLAG_FLOAT, OUTPUT_HEX, OUTPUT_INT};
use crate::{Bin, Error, Result};

/// One axis of a table as shown.
#[derive(Debug, Serialize, Clone)]
pub struct AxisView {
    /// What the axis is, as far as the XDF says (its units).
    pub label: String,
    /// Units.
    pub units: String,
    /// The breakpoints; NaN where the entry is a text or cannot be computed.
    pub values: Vec<f64>,
    /// The entries as TunerPro shows them.
    pub text: Vec<String>,
    /// The values are bytes of the bin (not labels typed into the XDF, or plain positions).
    pub from_bin: bool,
}

/// A table of a bin, decoded.
#[derive(Debug, Serialize, Clone)]
pub struct TableView {
    /// Table id.
    pub id: String,
    /// Table title.
    pub title: String,
    /// Units of the cells.
    pub units: String,
    /// Decimals the XDF asks for.
    pub decimals: u32,
    /// Columns.
    pub x: AxisView,
    /// Rows.
    pub y: AxisView,
    /// `[row][col]`; NaN where the formula cannot be computed (the text says `err`).
    pub cells: Vec<Vec<f64>>,
    /// The cells as TunerPro shows them.
    pub text: Vec<Vec<String>>,
}

/// Bytes per element: only whole bytes up to 32 bits are handled.
pub(crate) fn element_size(s: &Storage) -> std::result::Result<usize, String> {
    let bits = s.bits.unwrap_or(0);
    let float = s.flags & FLAG_FLOAT != 0;
    match bits {
        8 | 16 | 24 if !float => Ok(bits as usize / 8),
        32 => Ok(4),
        64 if float => Ok(8),
        _ => Err(format!(
            "{bits}-bit {}cells are not supported",
            if float { "float " } else { "" }
        )),
    }
}

/// Byte address of element (r, c) of a rows x cols block (XDF_FORMAT.md 3.6).
pub(crate) fn element_address(s: &Storage, size: usize, r: usize, c: usize, rows: usize, cols: usize) -> Option<i64> {
    let cs = size as i64;
    let major = if s.major_bits > 0 { s.major_bits / 8 } else { cs };
    let minor = if s.minor_bits > 0 { s.minor_bits / 8 } else { cs };
    let (outer, inner, length) = if s.flags & 0x04 != 0 {
        (c, r, rows)
    } else {
        (r, c, cols)
    };
    let line = (length as i64 - 1).checked_mul(major)?.checked_add(minor)?;
    s.address?
        .checked_add((outer as i64).checked_mul(line)?)?
        .checked_add((inner as i64).checked_mul(major)?)
}

/// The offset of element (r, c), checked to lie inside a bin of `len` bytes.
pub(crate) fn offset(
    s: &Storage,
    size: usize,
    (r, c): (usize, usize),
    (rows, cols): (usize, usize),
    len: usize,
) -> std::result::Result<usize, String> {
    let address = element_address(s, size, r, c, rows, cols);
    address
        .and_then(|a| usize::try_from(a).ok())
        .filter(|a| a.checked_add(size).is_some_and(|end| end <= len))
        .ok_or_else(|| {
            format!(
                "needs bytes at {} but the bin has only 0x{len:X} bytes (is this the right bin for this XDF?)",
                address.map_or("an impossible address".into(), |a| format!("0x{a:X}"))
            )
        })
}

/// A raw element as stored: an integer, or for a float the value's bit pattern.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Raw(pub i64);

pub(crate) fn read_raw(data: &[u8], at: usize, size: usize, flags: i64) -> Option<Raw> {
    let bytes = data.get(at..at.checked_add(size)?)?;
    let little = flags & 0x02 != 0;
    let mut v: u64 = 0;
    for i in 0..bytes.len() {
        let b = bytes[if little { bytes.len() - 1 - i } else { i }];
        v = (v << 8) | u64::from(b);
    }
    if flags & (0x01 | FLAG_FLOAT) == 0x01 && size < 8 {
        let shift = 64 - 8 * size as u32;
        return Some(Raw(((v << shift) as i64) >> shift));
    }
    Some(Raw(v as i64))
}

/// The number a raw element stands for, before the formula.
pub(crate) fn number(raw: Raw, size: usize, flags: i64) -> f64 {
    match (flags & FLAG_FLOAT != 0, size) {
        (true, 4) => f64::from(f32::from_bits(raw.0 as u32)),
        (true, _) => f64::from_bits(raw.0 as u64),
        _ => raw.0 as f64,
    }
}

/// (rows, cols) of an axis stored in the bin: 1 x N, or N x 1 when declared as a column.
fn axis_shape(a: &Axis) -> (usize, usize) {
    if a.storage.rows > 1 && a.storage.cols <= 1 {
        (a.count, 1)
    } else {
        (1, a.count)
    }
}

fn axis_in_bin(a: &Axis) -> bool {
    a.from_bin && a.storage.address.is_some() && a.storage.bits.is_some()
}

/// The raw numbers of an axis read from the bin, with their offsets; `None` for label and index axes.
pub(crate) fn axis_raws(a: &Axis, data: &[u8]) -> std::result::Result<Option<Vec<(usize, Raw)>>, String> {
    if !axis_in_bin(a) {
        return Ok(None);
    }
    let size = element_size(&a.storage)?;
    let shape = axis_shape(a);
    (0..a.count)
        .map(|i| {
            let cell = if shape.1 == 1 { (i, 0) } else { (0, i) };
            let at = offset(&a.storage, size, cell, shape, data.len())?;
            let raw = read_raw(data, at, size, a.storage.flags).ok_or("read outside the bin")?;
            Ok((at, raw))
        })
        .collect::<std::result::Result<Vec<_>, String>>()
        .map(Some)
}

/// The cells as raw numbers with their offsets, row by row.
pub(crate) fn cell_raws(
    z: &Axis,
    rows: usize,
    cols: usize,
    data: &[u8],
) -> std::result::Result<Vec<(usize, Raw)>, String> {
    let size = element_size(&z.storage)?;
    let mut out = Vec::new();
    for r in 0..rows {
        for c in 0..cols {
            let at = offset(&z.storage, size, (r, c), (rows, cols), data.len())?;
            out.push((
                at,
                read_raw(data, at, size, z.storage.flags).ok_or("read outside the bin")?,
            ));
        }
    }
    Ok(out)
}

/// The axis's formula bound to this bin (variables read from the bin filled in).
pub(crate) struct Evaluator<'a> {
    axis: &'a Axis,
    size: usize,
    env: HashMap<String, f64>,
}

impl<'a> Evaluator<'a> {
    pub(crate) fn new(axis: &'a Axis, data: &[u8], default_bits: i64) -> std::result::Result<Self, String> {
        let mut env = HashMap::new();
        for v in axis.variables.iter().filter(|v| v.kind == "address") {
            let store = Storage {
                bits: Some(default_bits),
                flags: v.flags,
                address: v.address,
                ..Storage::default()
            };
            let size = element_size(&store)?;
            let at = offset(&store, size, (0, 0), (1, 1), data.len())?;
            let raw = read_raw(data, at, size, v.flags).ok_or("read outside the bin")?;
            env.insert(v.name.clone(), number(raw, size, v.flags));
        }
        Ok(Evaluator {
            axis,
            size: element_size(&axis.storage).unwrap_or(2),
            env,
        })
    }

    /// The displayed value, or NaN if the formula cannot be computed.
    pub(crate) fn value(&mut self, raw: Raw) -> Option<f64> {
        let x = number(raw, self.size, self.axis.storage.flags);
        let Some(equation) = &self.axis.equation else {
            return Some(x);
        };
        self.env.insert(self.axis.cell_variable().to_string(), x);
        equation.eval(&self.env).ok()
    }
}

/// A value the way TunerPro prints it (XDF_FORMAT.md 3.10); `None` is a formula that failed.
pub(crate) fn format_value(value: Option<f64>, axis: &Axis) -> String {
    let Some(v) = value else {
        return "err".into();
    };
    let decimals = axis.decimals as usize;
    let bits = axis.storage.bits.filter(|b| *b > 0).unwrap_or(16).min(64);
    match axis.output {
        // like C's "%.*d": the fraction is cut off, `decimals` is the minimum number of digits
        OUTPUT_INT if v.is_finite() => {
            let n = v as i128;
            if n == 0 && decimals == 0 {
                return String::new();
            }
            let sign = if n < 0 { "-" } else { "" };
            format!("{sign}{:0decimals$}", n.unsigned_abs())
        }
        OUTPUT_HEX if v.is_finite() => {
            let mask = u64::MAX >> (64 - bits as u32);
            let width = decimals.max(bits as usize / 4);
            format!("{:0width$X}", (v as i128 as u64) & mask)
        }
        _ if v.is_nan() => "nan".into(),
        _ => format!("{v:.decimals$}"),
    }
}

fn axis_view(a: &Axis, data: &[u8], default_bits: i64) -> std::result::Result<AxisView, String> {
    let (values, text, from_bin): (Vec<f64>, Vec<String>, bool) = if let Some(raws) = axis_raws(a, data)? {
        let mut eval = Evaluator::new(a, data, default_bits)?;
        let values: Vec<Option<f64>> = raws.iter().map(|(_, r)| eval.value(*r)).collect();
        let text = values.iter().map(|v| format_value(*v, a)).collect();
        (values.into_iter().map(|v| v.unwrap_or(f64::NAN)).collect(), text, true)
    } else if a.labels.keys().any(|&i| i >= 0) {
        let text: Vec<String> = (0..a.count)
            .map(|i| a.labels.get(&(i as i64)).cloned().unwrap_or_default())
            .collect();
        (
            text.iter().map(|t| t.trim().parse().unwrap_or(f64::NAN)).collect(),
            text,
            false,
        )
    } else {
        let values: Vec<f64> = (0..a.count).map(|i| i as f64).collect();
        let text = values.iter().map(|v| format_value(Some(*v), a)).collect();
        (values, text, false)
    };
    Ok(AxisView {
        label: a.units.clone(),
        units: a.units.clone(),
        values,
        text,
        from_bin,
    })
}

/// Read one table of a bin with its axes.
pub fn read_table(def: &TableDef, bin: &Bin) -> Result<TableView> {
    let body = def.body()?;
    let data = bin.bytes();
    let fail = |e: String| Error::BinMismatch(format!("[{}] \"{}\": {e}", def.id, def.title));
    let x = axis_view(&body.x, data, body.default_bits).map_err(fail)?;
    let y = axis_view(&body.y, data, body.default_bits).map_err(fail)?;
    let mut eval = Evaluator::new(&body.z, data, body.default_bits).map_err(fail)?;
    let raws = cell_raws(&body.z, def.rows, def.cols, data).map_err(fail)?;
    let mut cells = Vec::with_capacity(def.rows);
    let mut text = Vec::with_capacity(def.rows);
    for row in raws.chunks(def.cols.max(1)) {
        let values: Vec<Option<f64>> = row.iter().map(|(_, r)| eval.value(*r)).collect();
        text.push(values.iter().map(|v| format_value(*v, &body.z)).collect());
        cells.push(values.into_iter().map(|v| v.unwrap_or(f64::NAN)).collect());
    }
    Ok(TableView {
        id: def.id.clone(),
        title: def.title.clone(),
        units: body.z.units.clone(),
        decimals: body.z.decimals as u32,
        x,
        y,
        cells,
        text,
    })
}
