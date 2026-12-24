//! Channel names: the catalogue of the Python program's BMW N54 pack (`packs/bmw-n54/channels.json`),
//! how a column name becomes a stable name and unit, and the removal of VIN-like text.

/// (column label in lower case, stable name, valid range). Order matters: the first entry with a
/// stable name is the one found by that name.
type Entry = (&'static str, &'static str, Option<(f64, f64)>);

/// AFR readings outside this range are fuel cut / lean sentinels and become NaN.
const AFR: Option<(f64, f64)> = Some((8.0, 30.0));

const CATALOGUE: &[Entry] = &[
    ("time", "time", None),
    ("amb pressure", "amb_pressure", None),
    ("accel ped. pos.", "accel_ped_pos", None),
    ("boost", "boost", None),
    ("boost target", "boost_target", None),
    ("boost setpoint", "boost_setpoint", None),
    ("boost error d-fact", "boost_error_d_fact", None),
    ("cyl1 timing cor", "cyl1_timing_cor", None),
    ("cyl2 timing cor", "cyl2_timing_cor", None),
    ("cyl3 timing cor", "cyl3_timing_cor", None),
    ("cyl4 timing cor", "cyl4_timing_cor", None),
    ("cyl5 timing cor", "cyl5_timing_cor", None),
    ("cyl6 timing cor", "cyl6_timing_cor", None),
    ("fuel low pressure sensor", "fuel_low_pressure", None),
    ("rail pressure", "rail_pressure", None),
    ("gear", "gear", None),
    ("iat", "iat", None),
    ("coolant", "coolant", None),
    ("egt pre-turbo", "egt_pre_turbo", None),
    ("lambda bank 1", "lambda_b1", AFR),
    ("lambda bank 2", "lambda_b2", AFR),
    ("load actual", "load_actual", None),
    ("load req.", "load_req", None),
    ("maf", "maf", None),
    ("maf req", "maf_req", None),
    ("maf req (wgdc)", "maf_req_wgdc", None),
    ("rpm", "rpm", None),
    ("engine speed", "rpm", None),
    ("n", "rpm", None),
    ("load requested", "load_req", None),
    ("rf_zwv", "load_actual", None),
    ("rf_soll", "load_req", None),
    ("knock retard cyl 1", "cyl1_timing_cor", None),
    ("iga_adj_knk[0]", "cyl1_timing_cor", None),
    ("knock retard cyl 2", "cyl2_timing_cor", None),
    ("iga_adj_knk[1]", "cyl2_timing_cor", None),
    ("knock retard cyl 3", "cyl3_timing_cor", None),
    ("iga_adj_knk[2]", "cyl3_timing_cor", None),
    ("knock retard cyl 4", "cyl4_timing_cor", None),
    ("iga_adj_knk[3]", "cyl4_timing_cor", None),
    ("knock retard cyl 5", "cyl5_timing_cor", None),
    ("iga_adj_knk[4]", "cyl5_timing_cor", None),
    ("knock retard cyl 6", "cyl6_timing_cor", None),
    ("iga_adj_knk[5]", "cyl6_timing_cor", None),
    ("stft 1", "stft_b1", None),
    ("stft 2", "stft_b2", None),
    ("ltft 1", "ltft_b1", None),
    ("ltft 2", "ltft_b2", None),
    ("throttle position", "throttle", None),
    ("timing cyl. 1", "timing_cyl1", None),
    ("torque actual value", "torque_actual", None),
    ("torque lim. active", "torque_limit_active", None),
    ("wgdc bank 1", "wgdc_b1", None),
    ("wgdc base value", "wgdc_base", None),
    ("wgdc after pid", "wgdc_after_pid", None),
    ("fuel mode", "fuel_mode", None),
];

/// Short names accepted by [`crate::Log::channel`]: (alias, stable name).
pub const ALIASES: &[(&str, &str)] = &[
    ("load", "load_actual"),
    ("ped", "accel_ped_pos"),
    ("pedal", "accel_ped_pos"),
    ("tps", "throttle"),
    ("target", "boost_target"),
    ("lam1", "lambda_b1"),
    ("lam2", "lambda_b2"),
    ("stft1", "stft_b1"),
    ("stft2", "stft_b2"),
    ("ltft1", "ltft_b1"),
    ("ltft2", "ltft_b2"),
    ("wgdc", "wgdc_after_pid"),
];

fn entry_for(label: &str) -> Option<&'static Entry> {
    let key = label.to_lowercase();
    CATALOGUE
        .iter()
        .find(|e| e.0 == key)
        .or_else(|| CATALOGUE.iter().find(|e| e.1 == key))
}

/// Lower case, every run of other characters than a-z 0-9 becomes `_`, ends trimmed
/// (`Accel Ped. Pos.` -> `accel_ped_pos`).
pub fn default_slug(label: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in label.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if gap && !out.is_empty() {
                out.push('_');
            }
            gap = false;
            out.push(c);
        } else {
            gap = true;
        }
    }
    if out.is_empty() {
        out.push_str("channel");
    }
    out
}

fn unit_of(text: &str) -> &str {
    match text {
        "*C" | "\u{b0}C" => "degC",
        "*F" => "degF",
        "*" => "deg",
        "*CRK" | "\u{b0}CRK" | "degCRK" => "deg crank",
        "-" => "",
        "PSI" => "psi",
        "RPM" => "rpm",
        other => other,
    }
}

/// `text (unit)` -> (text, unit) when it ends in a parenthesis without inner parentheses.
fn split_unit(s: &str) -> Option<(&str, &str)> {
    let body = s.strip_suffix(')')?;
    let open = body.rfind('(')?;
    let unit = &body[open + 1..];
    (!unit.contains(')')).then(|| (body[..open].trim_end(), unit.trim()))
}

/// What a column name tells.
pub(crate) struct Described {
    pub slug: String,
    pub unit: String,
    /// The file is in °F and the values have to be converted.
    pub fahrenheit: bool,
    pub valid: Option<(f64, f64)>,
}

/// An MHD column name, e.g. `MAF Req (wgdc) (g/s)`.
pub(crate) fn describe_mhd(raw: &str) -> Described {
    let raw = raw.trim();
    let (label, unit) = match split_unit(raw) {
        Some((label, unit)) if !label.is_empty() => (label, unit),
        _ => (raw, ""),
    };
    let entry = entry_for(label);
    let unit = unit_of(unit);
    let fahrenheit = unit == "degF";
    Described {
        slug: entry.map_or_else(|| default_slug(label), |e| e.1.to_string()),
        unit: if fahrenheit { "degC" } else { unit }.to_string(),
        fahrenheit,
        valid: entry.and_then(|e| e.2),
    }
}

/// An N54Logger column name: `Friendly [a2l] (unit)`, `a2l (unit)` or `Friendly (unit)`.
pub(crate) fn describe_n54(raw: &str) -> Described {
    let mut rest = raw.trim();
    let mut unit = "";
    if let Some((head, u)) = split_unit(rest) {
        rest = head;
        unit = u;
    }
    let mut a2l = "";
    if let Some(body) = rest.strip_suffix(']') {
        let open = body
            .char_indices()
            .find(|&(i, c)| c == '[' && body[..i].ends_with(char::is_whitespace));
        if let Some((i, _)) = open {
            if i + 1 < body.len() {
                a2l = body[i + 1..].trim();
                rest = body[..i].trim_end();
            }
        }
    }
    let label = [rest.trim(), a2l, raw]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or_default();
    let entry = entry_for(label).or_else(|| (!a2l.is_empty()).then(|| entry_for(a2l)).flatten());
    let base = if !a2l.is_empty() && label == a2l {
        a2l
    } else {
        label
    };
    Described {
        slug: entry.map_or_else(|| default_slug(base), |e| e.1.to_string()),
        unit: unit_of(unit).to_string(),
        fahrenheit: false,
        valid: None,
    }
}

fn vin_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() && !matches!(c.to_ascii_uppercase(), b'I' | b'O' | b'Q')
}

/// Removes anything that matches a VIN: 17 characters of A-H J-N P R-Z 0-9 (any case) containing
/// both digits and letters, also inside a longer run of letters and digits.
pub fn scrub(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut drop = vec![false; bytes.len()];
    let mut run = 0; // length of the run of VIN characters ending here
    let (mut digits, mut letters) = (0usize, 0usize); // in the last 17 of the run
    for (i, &c) in bytes.iter().enumerate() {
        if !vin_char(c) {
            (run, digits, letters) = (0, 0, 0);
            continue;
        }
        run += 1;
        if c.is_ascii_digit() {
            digits += 1;
        } else {
            letters += 1;
        }
        if run > 17 {
            if bytes[i - 17].is_ascii_digit() {
                digits -= 1;
            } else {
                letters -= 1;
            }
        }
        if run >= 17 && digits > 0 && letters > 0 {
            drop[i - 16..=i].fill(true);
        }
    }
    // only ASCII bytes are ever dropped, so the rest stays valid UTF-8
    text.char_indices()
        .filter(|&(i, _)| !drop[i])
        .map(|(_, c)| c)
        .collect()
}

/// `YYYY-MM-DD HH_MM_SS` from an MHD or N54Logger file name, else the name without its extension.
pub(crate) fn label(name: &str) -> String {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if let Some(head) = name.get(..19) {
        let shape: String = head
            .chars()
            .map(|c| if c.is_ascii_digit() { '0' } else { c })
            .collect();
        if shape == "0000-00-00 00_00_00" {
            return head.to_string();
        }
    }
    if let (Some(d), Some(t)) = (name.get(7..15), name.get(16..22)) {
        if name.starts_with("n54log-") && digits(d) && digits(t) {
            return format!(
                "{}-{}-{} {}_{}_{}",
                &d[..4],
                &d[4..6],
                &d[6..],
                &t[..2],
                &t[2..4],
                &t[4..]
            );
        }
    }
    name.rsplit_once('.')
        .map_or(name, |(stem, _)| stem)
        .to_string()
}
