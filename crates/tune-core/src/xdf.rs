//! Loading an XDF definition. Only tables are read; constants, flags, patches and functions are skipped.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use crate::equation::Equation;
use crate::rational::Rat;
use crate::{bin::read_capped, Error, Result};

const MAX_XDF: u64 = 32 << 20;
/// No real table comes close; a larger shape is a broken or hostile definition.
const MAX_CELLS: i64 = 1 << 16;
/// A float cell (TunerPro's storage flag).
pub(crate) const FLAG_FLOAT: i64 = 0x10000;
const FLAG_LOW_RANGE: i64 = 0x10;
const FLAG_HIGH_RANGE: i64 = 0x20;
pub(crate) const OUTPUT_INT: i64 = 2;
pub(crate) const OUTPUT_HEX: i64 = 3;
pub(crate) const OUTPUT_STRING: i64 = 4;

/// The bytes of an axis or of the cells (`EMBEDDEDDATA`).
#[derive(Debug, Clone, Default)]
pub(crate) struct Storage {
    pub address: Option<i64>,
    pub bits: Option<i64>,
    pub rows: i64,
    pub cols: i64,
    pub major_bits: i64,
    pub minor_bits: i64,
    pub flags: i64,
}

#[derive(Debug, Clone)]
pub(crate) struct Variable {
    pub name: String,
    pub kind: String,
    pub address: Option<i64>,
    pub flags: i64,
}

/// A displayed-value limit that TunerPro enforces on typing.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Limit {
    Value(Rat),
    /// The XDF gives a number that does not fit exact arithmetic: edits are refused rather than unlimited.
    Unusable,
}

#[derive(Debug, Clone)]
pub(crate) struct Axis {
    pub storage: Storage,
    pub count: usize,
    pub labels: BTreeMap<i64, String>,
    pub from_bin: bool,
    pub units: String,
    pub decimals: i64,
    pub output: i64,
    pub equation: Option<Equation>,
    pub variables: Vec<Variable>,
    pub limit_low: Option<Limit>,
    pub limit_high: Option<Limit>,
}

impl Axis {
    /// The name the formula gives to the cell's own raw value.
    pub(crate) fn cell_variable(&self) -> &str {
        self.variables.iter().find(|v| v.kind == "raw").map_or("X", |v| &v.name)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Body {
    pub x: Axis,
    pub y: Axis,
    pub z: Axis,
    /// The XDF's default element size, used for formula variables read from the bin.
    pub default_bits: i64,
}

/// One table of an XDF.
#[derive(Debug, Clone)]
pub struct TableDef {
    /// `t` + position among the tables of the XDF, e.g. `t314` (the same ids as the Python program).
    pub id: String,
    /// Title, without stray spaces. Not unique.
    pub title: String,
    /// Description from the XDF.
    pub description: String,
    /// Category names, outermost first.
    pub categories: Vec<String>,
    /// Number of rows (0 if the definition is broken).
    pub rows: usize,
    /// Number of columns (0 if the definition is broken).
    pub cols: usize,
    /// Units of the cells.
    pub units: String,
    /// Why this table cannot be read, if it cannot.
    pub problem: Option<String>,
    pub(crate) body: Option<Body>,
}

impl TableDef {
    pub(crate) fn body(&self) -> Result<&Body> {
        match &self.body {
            Some(b) => Ok(b),
            None => Err(Error::Unsupported(format!(
                "[{}] {}",
                self.id,
                self.problem.as_deref().unwrap_or("this table cannot be read")
            ))),
        }
    }
}

/// An XDF nests about four deep. The XML parser recurses per level, so deeper input is refused before parsing.
const MAX_NESTING: usize = 64;

fn too_deep(text: &str) -> bool {
    let mut depth = 0usize;
    let mut rest = text;
    while let Some(start) = rest.find('<') {
        rest = &rest[start..];
        let skip = [("<!--", "-->"), ("<![CDATA[", "]]>"), ("<?", "?>")]
            .iter()
            .find(|(open, _)| rest.starts_with(open));
        if let Some((open, close)) = skip {
            let Some(end) = rest[open.len()..].find(close) else {
                return false;
            };
            rest = &rest[open.len() + end + close.len()..];
            continue;
        }
        // the end of the tag, not counting a '>' inside an attribute value
        let mut quote = None;
        let mut end = None;
        for (i, b) in rest.bytes().enumerate().skip(1) {
            match quote {
                Some(q) if b == q => quote = None,
                Some(_) => {}
                None if b == b'"' || b == b'\'' => quote = Some(b),
                None if b == b'>' => {
                    end = Some(i);
                    break;
                }
                None => {}
            }
        }
        let Some(end) = end else { return false };
        if rest.starts_with("</") {
            depth = depth.saturating_sub(1);
        } else if !rest.starts_with("<!") && !rest[..end].ends_with('/') {
            depth += 1;
            if depth > MAX_NESTING {
                return true;
            }
        }
        rest = &rest[end + 1..];
    }
    false
}

/// A loaded XDF definition.
#[derive(Debug, Clone)]
pub struct Xdf {
    /// The definition's title (usually the ECU software, e.g. `IKM0S`).
    pub title: String,
    tables: Vec<TableDef>,
    ids: HashMap<String, usize>,
}

/// XDF numbers: "0x5DED2", "-32", "16", also zero-padded ("010").
fn parse_int(text: Option<&str>, default: i64) -> i64 {
    let Some(t) = text.map(str::trim) else {
        return default;
    };
    let (neg, body) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let (radix, digits) = match body.get(..2) {
        Some("0x" | "0X") => (16, &body[2..]),
        Some("0o" | "0O") => (8, &body[2..]),
        Some("0b" | "0B") => (2, &body[2..]),
        _ => (10, body),
    };
    if digits.starts_with(['+', '-']) {
        return default;
    }
    match i64::from_str_radix(digits, radix) {
        Ok(n) if neg => -n,
        Ok(n) => n,
        Err(_) => default,
    }
}

type Node<'a, 'i> = roxmltree::Node<'a, 'i>;

fn child<'a, 'i>(node: Node<'a, 'i>, tag: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|c| c.is_element() && c.tag_name().name() == tag)
}

fn children<'a, 'i: 'a>(node: Node<'a, 'i>, tag: &'a str) -> impl Iterator<Item = Node<'a, 'i>> + 'a {
    node.children()
        .filter(move |c| c.is_element() && c.tag_name().name() == tag)
}

/// The text of the first child with this tag: `None` if there is no such child.
fn text_of(node: Node, tag: &str) -> Option<String> {
    let el = child(node, tag)?;
    Some(
        el.children()
            .take_while(|c| !c.is_element())
            .filter(|c| c.is_text())
            .filter_map(|c| c.text())
            .collect(),
    )
}

fn trimmed(node: Node, tag: &str) -> String {
    text_of(node, tag).unwrap_or_default().trim().to_string()
}

/// Windows-1252, which is what TunerPro (a Windows program) writes when the text is not UTF-8.
fn cp1252(data: &[u8]) -> String {
    const HIGH: &str = "€\u{FFFD}‚ƒ„…†‡ˆ‰Š‹Œ\u{FFFD}Ž\u{FFFD}\u{FFFD}‘’“”•–—˜™š›œ\u{FFFD}žŸ";
    let high: Vec<char> = HIGH.chars().collect();
    data.iter()
        .map(|&b| match b {
            0x80..=0x9F => high.get(usize::from(b - 0x80)).copied().unwrap_or('\u{FFFD}'),
            _ => char::from(b),
        })
        .collect()
}

fn decode(data: &[u8]) -> String {
    if let [a @ (0xFF | 0xFE), b @ (0xFF | 0xFE), rest @ ..] = data {
        let little = (*a, *b) == (0xFF, 0xFE);
        let units = rest.as_chunks::<2>().0.iter().map(|&pair| {
            if little {
                u16::from_le_bytes(pair)
            } else {
                u16::from_be_bytes(pair)
            }
        });
        return char::decode_utf16(units).map(|c| c.unwrap_or('\u{FFFD}')).collect();
    }
    let data = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data);
    let head = String::from_utf8_lossy(&data[..data.len().min(200)]).to_ascii_lowercase();
    let declared_latin = head
        .split_once("?>")
        .is_some_and(|(decl, _)| decl.contains("8859-1") || decl.contains("windows-1252"));
    match std::str::from_utf8(data) {
        Ok(s) if !declared_latin => s.to_string(),
        _ => cp1252(data),
    }
}

fn storage(axis: Node, base: i64) -> Storage {
    let Some(e) = child(axis, "EMBEDDEDDATA") else {
        return Storage {
            rows: 1,
            cols: 1,
            ..Storage::default()
        };
    };
    let int = |name: &str, default| parse_int(e.attribute(name), default);
    Storage {
        address: e
            .attribute("mmedaddress")
            .map(|a| parse_int(Some(a), 0).saturating_add(base)),
        bits: e.attribute("mmedelementsizebits").map(|b| parse_int(Some(b), 0)),
        rows: int("mmedrowcount", 1),
        cols: int("mmedcolcount", 1),
        major_bits: int("mmedmajorstridebits", 0),
        minor_bits: int("mmedminorstridebits", 0),
        flags: int("mmedtypeflags", 0),
    }
}

struct Defaults {
    bits: i64,
    decimals: i64,
    output: i64,
}

fn limit(el: Node, tag: &str, on: bool) -> Option<Limit> {
    let text = text_of(el, tag).filter(|_| on)?;
    match Rat::parse_decimal(&text) {
        Some(r) => Some(Limit::Value(r)),
        None => text
            .trim()
            .parse::<f64>()
            .is_ok_and(f64::is_finite)
            .then_some(Limit::Unusable),
    }
}

fn axis(table: Node, id: &str, base: i64, d: &Defaults, title: &str) -> std::result::Result<Axis, String> {
    let el = children(table, "XDFAXIS")
        .find(|a| a.attribute("id") == Some(id))
        .ok_or_else(|| format!("table \"{title}\" has no {id} axis"))?;
    let labels = children(el, "LABEL")
        .map(|l| {
            (
                parse_int(l.attribute("index"), 0),
                l.attribute("value").unwrap_or("").to_string(),
            )
        })
        .collect();
    let (mut equation, mut variables) = (None, Vec::new());
    if let Some(math) = child(el, "MATH") {
        if let Some(text) = math.attribute("equation").filter(|t| !t.is_empty()) {
            equation = Some(Equation::parse(text).map_err(|e| format!("table \"{title}\", {id} axis: {e}"))?);
            variables = children(math, "VAR")
                .take(64)
                .map(|v| Variable {
                    name: v.attribute("id").unwrap_or("").to_string(),
                    kind: v
                        .attribute("type")
                        .filter(|t| !t.is_empty())
                        .unwrap_or("raw")
                        .to_string(),
                    address: v
                        .attribute("address")
                        .map(|a| parse_int(Some(a), 0).saturating_add(base)),
                    flags: parse_int(v.attribute("flags"), 0),
                })
                .collect();
            if variables.iter().any(|v: &Variable| v.kind == "link") {
                return Err(format!(
                    "table \"{title}\", {id} axis: equations that link to another item (VAR type=\"link\") are not \
                     supported"
                ));
            }
        }
    }
    let flags = parse_int(table.attribute("flags"), 0);
    let count = parse_int(text_of(el, "indexcount").as_deref(), 0);
    if count > MAX_CELLS {
        return Err(format!(
            "table \"{title}\", {id} axis: {count} entries is not believable"
        ));
    }
    Ok(Axis {
        storage: storage(el, base),
        count: usize::try_from(count).unwrap_or(0),
        labels,
        from_bin: child(el, "embedinfo").is_some(),
        units: trimmed(el, "units"),
        decimals: parse_int(text_of(el, "decimalpl").as_deref(), d.decimals).clamp(0, 30),
        output: parse_int(text_of(el, "outputtype").as_deref(), d.output),
        equation,
        variables,
        limit_low: limit(el, "min", flags & FLAG_LOW_RANGE != 0),
        limit_high: limit(el, "max", flags & FLAG_HIGH_RANGE != 0),
    })
}

fn body(table: Node, base: i64, d: &Defaults, title: &str) -> std::result::Result<(Body, usize, usize), String> {
    let mut x = axis(table, "x", base, d, title)?;
    let mut y = axis(table, "y", base, d, title)?;
    let z = axis(table, "z", base, d, title)?;
    if z.storage.address.is_none() || z.storage.bits.is_none() {
        return Err(format!(
            "table \"{title}\": the z axis has no address/size, so there are no cells to read"
        ));
    }
    let (rows, cols) = (z.storage.rows, z.storage.cols);
    let cells = rows
        .checked_mul(cols)
        .filter(|n| rows > 0 && cols > 0 && *n <= MAX_CELLS);
    if cells.is_none() {
        return Err(format!(
            "table \"{title}\": {rows} rows x {cols} columns is not a believable table"
        ));
    }
    // bounded by MAX_CELLS just above
    let (rows, cols) = (rows as usize, cols as usize);
    if x.count == 0 {
        x.count = cols;
    }
    if y.count == 0 {
        y.count = rows;
    }
    if (x.count, y.count) != (cols, rows) {
        return Err(format!(
            "table \"{title}\": z holds {rows} rows x {cols} columns but the axes say {} (y) x {} (x)",
            y.count, x.count
        ));
    }
    Ok((
        Body {
            x,
            y,
            z,
            default_bits: d.bits,
        },
        rows,
        cols,
    ))
}

impl Xdf {
    /// Read an XDF file.
    pub fn load(path: impl AsRef<Path>) -> Result<Xdf> {
        Xdf::parse(&read_capped(path.as_ref(), MAX_XDF)?)
    }

    /// Parse the bytes of an XDF.
    pub fn parse(data: &[u8]) -> Result<Xdf> {
        if data.len() as u64 > MAX_XDF {
            return Err(Error::NotXdf("the file is too large".into()));
        }
        let text = decode(data);
        if too_deep(&text) {
            return Err(Error::NotXdf("nested too deeply".into()));
        }
        let options = roxmltree::ParsingOptions {
            nodes_limit: 4_000_000,
            ..Default::default()
        };
        let doc = roxmltree::Document::parse_with_options(&text, options)
            .map_err(|e| Error::NotXdf(format!("not valid XML: {e}")))?;
        let root = doc.root_element();
        if root.tag_name().name() != "XDFFORMAT" {
            return Err(Error::NotXdf(format!(
                "root element is <{}>, expected <XDFFORMAT>",
                root.tag_name().name()
            )));
        }
        let header = child(root, "XDFHEADER").ok_or_else(|| Error::NotXdf("no <XDFHEADER>".into()))?;
        let base = match child(header, "BASEOFFSET") {
            Some(b) => {
                let offset = parse_int(b.attribute("offset"), 0);
                if b.attribute("subtract") == Some("1") {
                    offset.saturating_neg()
                } else {
                    offset
                }
            }
            None => parse_int(Some(&trimmed(header, "baseoffset")), 0),
        };
        let categories: HashMap<i64, &str> = children(header, "CATEGORY")
            .map(|c| (parse_int(c.attribute("index"), 0), c.attribute("name").unwrap_or("")))
            .collect();
        let d = child(header, "DEFAULTS");
        let get = |name: &str, default| parse_int(d.and_then(|d| d.attribute(name)), default);
        let defaults = Defaults {
            bits: get("datasizeinbits", 16),
            decimals: get("sigdigits", 2),
            output: get("outputtype", 1),
        };

        let mut tables = Vec::new();
        for el in children(root, "XDFTABLE") {
            let id = format!("t{}", tables.len());
            let title = trimmed(el, "title");
            let mut memberships: Vec<(i64, i64)> = children(el, "CATEGORYMEM")
                .take(32)
                .map(|m| {
                    let category = parse_int(m.attribute("category"), 0).saturating_sub(1);
                    (parse_int(m.attribute("index"), 0), category)
                })
                .collect();
            memberships.sort_unstable();
            let names = memberships
                .iter()
                .filter_map(|(_, c)| categories.get(c))
                .map(|n| n.to_string())
                .collect();
            let (body, rows, cols, problem) = match body(el, base, &defaults, &title) {
                Ok((b, r, c)) => (Some(b), r, c, None),
                Err(e) => (None, 0, 0, Some(e)),
            };
            tables.push(TableDef {
                units: body.as_ref().map_or_else(String::new, |b| b.z.units.clone()),
                id,
                title,
                description: trimmed(el, "description"),
                categories: names,
                rows,
                cols,
                problem,
                body,
            });
        }
        let ids = tables.iter().enumerate().map(|(i, t)| (t.id.clone(), i)).collect();
        Ok(Xdf {
            title: trimmed(header, "deftitle"),
            tables,
            ids,
        })
    }

    /// All tables, in the order of the file.
    pub fn tables(&self) -> &[TableDef] {
        &self.tables
    }

    /// A table by id (`t12`, any case) or by title (exact, else ignoring case and stray spaces).
    pub fn find(&self, id_or_exact_title: &str) -> Result<&TableDef> {
        let wanted = id_or_exact_title.trim();
        if let Some(t) = self.ids.get(&wanted.to_lowercase()).and_then(|&i| self.tables.get(i)) {
            return Ok(t);
        }
        let folded = wanted.to_lowercase();
        let exact: Vec<&TableDef> = self.tables.iter().filter(|t| t.title == wanted).collect();
        let found = if exact.is_empty() {
            self.tables
                .iter()
                .filter(|t| t.title.to_lowercase() == folded)
                .collect()
        } else {
            exact
        };
        match found[..] {
            [one] => Ok(one),
            [] => {
                let close: Vec<&str> = self.search(wanted).iter().take(5).map(|t| t.title.as_str()).collect();
                let hint = if close.is_empty() {
                    String::new()
                } else {
                    format!(" (similar titles: {})", close.join(", "))
                };
                Err(Error::NotFound(wanted.into(), hint))
            }
            _ => Err(Error::Ambiguous {
                name: wanted.into(),
                count: found.len(),
                ids: found.iter().map(|t| t.id.as_str()).collect::<Vec<_>>().join(", "),
            }),
        }
    }

    /// Tables whose id, title, description or categories contain every word of `text` (ignoring case).
    pub fn search(&self, text: &str) -> Vec<&TableDef> {
        let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
        self.tables
            .iter()
            .filter(|t| {
                let hay = format!("{} {} {} {}", t.id, t.title, t.description, t.categories.join(" ")).to_lowercase();
                words.iter().all(|w| hay.contains(w))
            })
            .collect()
    }
}
