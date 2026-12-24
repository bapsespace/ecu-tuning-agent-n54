//! The two CSV readers. MHD: `#Key: value` preamble, a header line starting `Time,` whose last cell
//! is MHD's stamp (`MHD [version] <x.y> <ecu> <bin name>`, data always 0), rows of numbers.
//! N54Logger: `#` comment lines, a header starting `time_ms,unix_ms,` (values keep the logger's
//! units: hPa is absolute pressure), rows, more comment lines at the end.

use crate::channels::{describe_mhd, describe_n54, scrub, Described};
use crate::{Channel, Log, LogError, Result, MAX_BYTES};
use serde::Serialize;

/// Which reader made a [`Log`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    /// MHD's CSV datalog.
    Mhd,
    /// The N54Logger RAM logger's CSV.
    N54Logger,
}

/// A data line that could not be used.
#[derive(Debug, Clone, Serialize)]
pub struct SkippedLine {
    /// Line number in the file, from 1.
    pub line: usize,
    /// Why (never quotes the line's content).
    pub reason: String,
}

const MHD_SCAN_LINES: usize = 40;
const N54_SCAN_LINES: usize = 2000;
const MAX_COLUMNS: usize = 1024;
const MAX_ROWS: usize = 2_000_000;
const MAX_SKIPPED_LISTED: usize = 100;

pub(crate) fn parse(name: &str, data: &[u8]) -> Result<Log> {
    let shown = scrub(name);
    if data.len() as u64 > MAX_BYTES {
        return Err(LogError::TooLarge {
            name: shown,
            what: "bytes",
        });
    }
    let data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
    let text = String::from_utf8_lossy(data);
    if text.starts_with("#N54Logger") {
        n54(shown, &text)
    } else {
        mhd(shown, &text)
    }
}

fn lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.split('\n')
        .enumerate()
        .map(|(i, l)| (i + 1, l.trim_end_matches('\r')))
}

/// `MHD [version] <x.y> <ecu> <bin name>` -> (version, ecu, bin name).
fn stamp(cell: &str) -> Option<(&str, &str, &str)> {
    fn space(s: &str) -> Option<&str> {
        let t = s.trim_start();
        (t.len() < s.len()).then_some(t)
    }
    fn word(s: &str) -> (&str, &str) {
        s.split_at(s.find(char::is_whitespace).unwrap_or(s.len()))
    }
    let mut rest = space(cell.trim().strip_prefix("MHD")?)?;
    if let Some(after) = rest.strip_prefix("version").and_then(space) {
        rest = after;
    }
    let (version, rest) = word(rest);
    if version.is_empty() || !version.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    let (ecu, rest) = word(space(rest)?);
    (!ecu.is_empty()).then(|| (version, ecu, rest.trim()))
}

fn number(field: &str) -> Option<f64> {
    let field = field.trim();
    if field.is_empty() {
        Some(f64::NAN)
    } else {
        field.parse().ok()
    }
}

/// The data rows, column by column.
struct Table {
    columns: Vec<Vec<f64>>,
    skipped: Vec<SkippedLine>,
    skipped_total: usize,
}

impl Table {
    /// Reads rows of `width` fields, keeping the first `keep` of each.
    fn read<'a>(
        name: &str,
        body: impl Iterator<Item = (usize, &'a str)>,
        width: usize,
        keep: usize,
        comments: bool,
    ) -> Result<Table> {
        let mut t = Table {
            columns: vec![Vec::new(); keep],
            skipped: Vec::new(),
            skipped_total: 0,
        };
        let mut row = vec![0.0; width];
        for (line, text) in body {
            if text.trim().is_empty() || (comments && text.starts_with('#')) {
                continue;
            }
            let fields = text.bytes().filter(|&b| b == b',').count() + 1;
            let reason = if fields != width {
                Some(format!("{fields} of {width} fields"))
            } else {
                let mut bad = None;
                for (k, (slot, field)) in row.iter_mut().zip(text.split(',')).enumerate() {
                    match number(field) {
                        Some(v) => *slot = v,
                        None => {
                            bad = Some(format!("field {} is not a number", k + 1));
                            break;
                        }
                    }
                }
                bad.or_else(|| {
                    row.first()
                        .is_some_and(|v| v.is_nan())
                        .then(|| "no time".to_string())
                })
            };
            if let Some(reason) = reason {
                t.skipped_total += 1;
                if t.skipped.len() < MAX_SKIPPED_LISTED {
                    t.skipped.push(SkippedLine { line, reason });
                }
                continue;
            }
            if t.columns.first().is_some_and(|c| c.len() >= MAX_ROWS) {
                return Err(LogError::TooLarge {
                    name: name.to_string(),
                    what: "rows",
                });
            }
            for (column, v) in t.columns.iter_mut().zip(&row) {
                column.push(*v);
            }
        }
        Ok(t)
    }
}

/// Builds the log from the time column and the (header, description, values) of each channel.
fn build(
    name: String,
    format: Format,
    mut time: Vec<f64>,
    columns: impl Iterator<Item = (String, Described, Vec<f64>)>,
    skipped: Vec<SkippedLine>,
    skipped_total: usize,
) -> Log {
    let mut warnings = Vec::new();
    if skipped_total > 0 {
        let shown: Vec<String> = skipped
            .iter()
            .take(3)
            .map(|s| format!("line {}: {}", s.line, s.reason))
            .collect();
        warnings.push(format!(
            "{skipped_total} row(s) dropped ({})",
            shown.join("; ")
        ));
    }
    if time.is_empty() {
        warnings.push("0 data rows".to_string());
    }
    if format == Format::N54Logger {
        time.iter_mut().for_each(|t| *t /= 1000.0);
    }
    let backwards = time.windows(2).filter(|w| w[1] < w[0]).count();
    if backwards > 0 {
        warnings.push(format!(
            "Time goes backwards {backwards} time(s) (kept as it is)"
        ));
    }
    let mut channels: Vec<Channel> = Vec::new();
    let mut converted = Vec::new();
    let mut taken = std::collections::HashSet::from(["time".to_string()]);
    for (header, info, mut values) in columns {
        let mut slug = info.slug.clone();
        let mut n = 2;
        while !taken.insert(slug.clone()) {
            slug = format!("{}_{n}", info.slug);
            n += 1;
        }
        if slug != info.slug {
            warnings.push(format!(
                "column '{header}' has the same name as an earlier one: called {slug}"
            ));
        }
        if info.fahrenheit {
            values.iter_mut().for_each(|v| *v = (*v - 32.0) * 5.0 / 9.0);
            converted.push(slug.clone());
        }
        let mut raw = None;
        if let Some((low, high)) = info.valid {
            let out = |v: f64| !v.is_nan() && !(low <= v && v <= high);
            if values.iter().any(|&v| out(v)) {
                raw = Some(values.clone());
                values
                    .iter_mut()
                    .filter(|v| out(**v))
                    .for_each(|v| *v = f64::NAN);
            }
        }
        channels.push(Channel {
            name: slug,
            header,
            unit: info.unit,
            values,
            raw,
        });
    }
    if !converted.is_empty() {
        warnings.push(format!(
            "unit converted degF -> degC: {}",
            converted.join(", ")
        ));
    }
    let mut log = Log::new(&name, time, channels);
    log.format = format;
    log.skipped = skipped;
    log.skipped_total = skipped_total;
    log.warnings = warnings;
    log
}

fn mhd(name: String, text: &str) -> Result<Log> {
    let mut all = lines(text);
    let mut header = None;
    let mut calid = None;
    for (_, line) in all.by_ref().take(MHD_SCAN_LINES) {
        if let Some(comment) = line.strip_prefix('#') {
            // only the software id is kept: the preamble also carries the VIN
            if let Some((key, value)) = comment.split_once(':') {
                if key.trim().eq_ignore_ascii_case("ecu calid") && !value.trim().is_empty() {
                    calid = Some(scrub(value.trim()));
                }
            }
            continue;
        }
        if line
            .get(..5)
            .is_some_and(|s| s.eq_ignore_ascii_case("time,"))
        {
            header = Some(line);
        }
        if header.is_some() || !line.trim().is_empty() {
            break;
        }
    }
    let Some(header) = header else {
        return Err(LogError::NoHeader {
            name,
            expected: "Time,",
            lines: MHD_SCAN_LINES,
        });
    };
    let cells: Vec<&str> = header.split(',').take(MAX_COLUMNS + 1).collect();
    if cells.len() > MAX_COLUMNS {
        return Err(LogError::TooLarge {
            name,
            what: "columns",
        });
    }
    let stamp = cells
        .last()
        .filter(|_| cells.len() > 1)
        .and_then(|c| stamp(c));
    let data = cells.len() - usize::from(stamp.is_some());
    let mut table = Table::read(&name, all, cells.len(), data, false)?;
    let time = std::mem::take(&mut table.columns[0]);
    let columns = cells
        .iter()
        .take(data)
        .zip(table.columns)
        .skip(1)
        .map(|(cell, values)| {
            let header = scrub(cell.trim());
            let info = describe_mhd(&header);
            (header, info, values)
        });
    let mut log = build(
        name,
        Format::Mhd,
        time,
        columns,
        table.skipped,
        table.skipped_total,
    );
    log.calid = calid;
    match stamp {
        Some((version, ecu, bin)) => {
            log.logger_version = Some(scrub(version));
            log.ecu = Some(scrub(ecu));
            log.bin_name = (!bin.is_empty()).then(|| scrub(bin));
        }
        None => log
            .warnings
            .push("no MHD stamp in the last header cell: it is read as a channel".to_string()),
    }
    Ok(log)
}

/// One CSV line split with quotes (a column name may hold a comma).
fn csv_cells(line: &str) -> Vec<String> {
    let mut cells = vec![String::new()];
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        let Some(cell) = cells.last_mut() else { break };
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            '"' if quoted => quoted = false,
            '"' if cell.is_empty() => quoted = true,
            ',' if !quoted => {
                if cells.len() > MAX_COLUMNS {
                    break;
                }
                cells.push(String::new());
            }
            _ => cell.push(c),
        }
    }
    cells
}

fn n54(name: String, text: &str) -> Result<Log> {
    let mut all = lines(text);
    let mut header = None;
    let mut version = None;
    let mut calid = None;
    let mut started = None;
    for (_, line) in all.by_ref().take(N54_SCAN_LINES) {
        if let Some(comment) = line.strip_prefix('#') {
            if let Some(v) = comment.strip_prefix("N54Logger ") {
                version = v.split_whitespace().next().map(scrub);
            } else if let Some(v) = comment.strip_prefix("Started:") {
                started = timestamp(v);
            } else if comment.starts_with("Scaling from the A2L") {
                calid = comment
                    .split_once("A2L (")
                    .and_then(|(_, r)| r.split_once(')'))
                    .map(|(id, _)| scrub(id));
            }
            continue;
        }
        if line.starts_with("time_ms,unix_ms,") {
            header = Some(line);
        }
        if header.is_some() || !line.trim().is_empty() {
            break;
        }
    }
    let Some(header) = header else {
        return Err(LogError::NoHeader {
            name,
            expected: "time_ms,unix_ms,",
            lines: N54_SCAN_LINES,
        });
    };
    let cells = csv_cells(header);
    if cells.len() > MAX_COLUMNS {
        return Err(LogError::TooLarge {
            name,
            what: "columns",
        });
    }
    let mut table = Table::read(&name, all, cells.len(), cells.len(), true)?;
    let time = std::mem::take(&mut table.columns[0]);
    // column 0 is the time, column 1 the wall clock: neither is a channel
    let columns = cells
        .iter()
        .zip(table.columns)
        .skip(2)
        .map(|(cell, values)| {
            let header = scrub(cell.trim());
            let info = describe_n54(&header);
            (header, info, values)
        });
    let mut log = build(
        name,
        Format::N54Logger,
        time,
        columns,
        table.skipped,
        table.skipped_total,
    );
    log.logger_version = version;
    log.calid = calid;
    log.started = started;
    Ok(log)
}

/// `2020-01-31 20:05:26  unix_ms=...` -> `2020-01-31 20_05_26`; anything else is not kept.
fn timestamp(text: &str) -> Option<String> {
    let head = text.trim_start().get(..19)?;
    let shape: String = head
        .chars()
        .map(|c| if c.is_ascii_digit() { '0' } else { c })
        .collect();
    (shape == "0000-00-00 00:00:00").then(|| head.replace(':', "_"))
}
