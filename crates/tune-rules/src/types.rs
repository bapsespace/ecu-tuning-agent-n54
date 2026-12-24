//! Everything the rules take and give back. All results serialise; people and the LLM see the same data.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use tune_core::{Bin, CellEdit, Xdf};
use tune_logs::Log;

/// A log and the bin that was in the car when it was made.
#[derive(Clone, Copy)]
pub struct LogSource<'a> {
    /// The log.
    pub log: &'a Log,
    /// The bin it ran on, as a person confirmed; `None` = unknown (the log is then left out of every rule).
    pub bin: Option<&'a Bin>,
}

/// Everything a rule looks at.
#[derive(Clone)]
pub struct Input<'a> {
    /// The definition.
    pub xdf: &'a Xdf,
    /// The bin to change.
    pub bin: &'a Bin,
    /// The logs, each with the bin it ran on.
    pub sources: &'a [LogSource<'a>],
    /// What a person said about the car.
    pub car: &'a CarProfile,
    /// The load target the person asks for (rule `load_target`).
    pub wish: Option<Wish>,
    /// The last approved revision; `None` = `bin` itself is it.
    pub approved: Option<&'a Bin>,
    /// Degrees already taken out per cell by earlier revisions (value > 0).
    pub timing_taken: &'a [CellEdit],
}

/// The turbochargers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Turbo {
    /// Not said: treated as stock.
    #[default]
    Unknown,
    /// The original ones.
    Stock,
    /// 17T upgrade.
    #[serde(rename = "17t")]
    T17,
    /// Anything else: treated as stock.
    Other,
}

/// A part that is either original or upgraded (fuel pumps).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    /// Not said: treated as stock.
    #[default]
    Unknown,
    /// The original.
    Stock,
    /// Upgraded.
    Upgraded,
}

/// The injectors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Injectors {
    /// Not said: treated as stock.
    #[default]
    Unknown,
    /// The original ones.
    Stock,
    /// Others: the fuel rule refuses.
    Other,
}

/// What is in the tank.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fuel {
    /// Not said: treated as 95 RON.
    #[default]
    Unknown,
    /// 95 RON petrol.
    Ron95,
    /// 98 RON petrol or better.
    Ron98,
    /// Petrol with added ethanol.
    EthanolBlend,
    /// Anything else.
    Other,
}

/// The boost pressure sensor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MapSensor {
    /// Not said: treated as stock.
    #[default]
    Unknown,
    /// Original, up to 2.5 bar absolute.
    Stock,
    /// The N20 sensor, up to 3.5 bar absolute.
    #[serde(rename = "bar_3_5")]
    Bar35,
}

/// Pistons and rods.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BottomEnd {
    /// Not said: treated as stock.
    #[default]
    Unknown,
    /// The original.
    Stock,
    /// Forged.
    Built,
}

/// The gearbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Gearbox {
    /// Not said: the lower rev limit counts.
    #[default]
    Unknown,
    /// Manual.
    Manual,
    /// Automatic.
    Automatic,
}

/// Catalytic converters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cats {
    /// Not said: treated as fitted.
    #[default]
    Unknown,
    /// Fitted.
    Yes,
    /// Removed.
    No,
}

/// A modification, for the text only.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Mod {
    /// What was fitted.
    pub what: String,
    /// `YYYY-MM-DD`, when known.
    pub date: Option<String>,
}

/// What differs between two N54s (RULES.md 6.2). A person fills it in. The default is an unknown car,
/// which is treated as stock. That is not always the safe assumption: injectors and fuel should be filled in.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CarProfile {
    /// Turbochargers.
    pub turbo: Turbo,
    /// High-pressure fuel pump.
    pub hpfp: Part,
    /// Low-pressure fuel pump.
    pub lpfp: Part,
    /// Injectors.
    pub injectors: Injectors,
    /// Fuel.
    pub fuel: Fuel,
    /// Boost pressure sensor.
    pub map_sensor: MapSensor,
    /// Pistons and rods.
    pub bottom_end: BottomEnd,
    /// Gearbox.
    pub gearbox: Gearbox,
    /// Map slot in use, 1 to 4; `None` = read it from the logs.
    pub slot: Option<u8>,
    /// Catalytic converters.
    pub cats: Cats,
    /// Other modifications (text only).
    pub mods: Vec<Mod>,
    /// `YYYY-MM-DD` of the last hardware change: older logs do not count for the timing rule.
    pub changed_on: Option<String>,
}

/// The load target a person asks for. Give exactly one of `peak_load` and `boost_psi`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wish {
    /// Map slot, 1 to 4.
    pub slot: u8,
    /// Highest load of the table (100 to 195 on this car).
    #[serde(default)]
    pub peak_load: Option<f64>,
    /// The same as gauge boost; turned into load from this car's logs, or refused.
    #[serde(default)]
    pub boost_psi: Option<f64>,
}

/// How bad a finding is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// No full throttle on this revision.
    Stop,
    /// Look at it.
    Warn,
    /// Good to know.
    Info,
}

/// What a finding blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Block {
    /// The rule `timing`.
    Timing,
    /// The rule `fuel`.
    Fuel,
    /// The rule `wgdc`.
    Wgdc,
    /// The rule `load_target`, raising only.
    RaiseLoad,
    /// More wastegate duty.
    RaiseWgdc,
    /// More ignition advance (no rule ever adds any).
    AddTiming,
    /// Less fuel.
    TakeFuelOut,
    /// Any fuel change at load >= 145.
    FuelUnderLoad,
    /// Less fuel at load >= 145.
    TakeFuelOutUnderLoad,
}

/// Where a finding was seen.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Evidence {
    /// Index into `Input::sources`.
    pub source: usize,
    /// The log's name.
    pub log: String,
    /// First second, on the log's own clock.
    pub t_start: f64,
    /// Last second.
    pub t_end: f64,
    /// The values that made the finding, by name (`rail_pressure`, `load_actual` ...).
    pub values: BTreeMap<String, f64>,
}

/// One thing the review found.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Finding {
    /// Its name in RULES.md section 1 (`rail_collapse` ...).
    pub id: String,
    /// How bad.
    pub severity: Severity,
    /// One plain sentence or two.
    pub what: String,
    /// Where, in log then time order (at most the first 50).
    pub evidence: Vec<Evidence>,
    /// How many events there were in all.
    pub events: usize,
    /// What it blocks.
    pub blocks: Vec<Block>,
}

/// What became of one log.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LogUse {
    /// Index into `Input::sources`.
    pub source: usize,
    /// The log's name.
    pub log: String,
    /// False: left out of everything.
    pub used: bool,
    /// Why it was left out, else empty.
    pub why: String,
    /// The map slot read from the log, when clear.
    pub slot: Option<u8>,
    /// Full-throttle pulls in it.
    pub pulls: usize,
}

/// The answer of `review`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Review {
    /// Worst first, then in the order of RULES.md.
    pub findings: Vec<Finding>,
    /// Every log given.
    pub logs: Vec<LogUse>,
    /// The map slot the logs (or the profile) say was driven.
    pub slot: Option<u8>,
    /// Full-throttle pulls in all.
    pub pulls: usize,
    /// General remarks (what a 10 Hz log cannot show ...).
    pub notes: Vec<String>,
}

impl Review {
    /// The findings that block this.
    pub fn blocking(&self, what: Block) -> Vec<&Finding> {
        self.findings.iter().filter(|f| f.blocks.contains(&what)).collect()
    }

    /// True when any finding says stop.
    pub fn stop(&self) -> bool {
        self.findings.iter().any(|f| f.severity == Severity::Stop)
    }
}

/// What a rule is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct RuleInfo {
    /// The name for `run`.
    pub id: &'static str,
    /// For people.
    pub title: &'static str,
    /// What it changes, in a sentence.
    pub changes: &'static str,
    /// The tables it may write (exact titles).
    pub tables: &'static [&'static str],
    /// Channels it cannot do without.
    pub channels: &'static [&'static str],
    /// Its place in the order in which rules are applied, from 1.
    pub order: u8,
}

/// How a rule ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// There are edits.
    Proposal,
    /// The rule ran and nothing needs changing (or nothing may change).
    NoChange,
    /// The rule could not or may not run; `summary` says why.
    Refused,
}

/// Why one cell changes, or why a wish of the data was not followed.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CellReason {
    /// Table id.
    pub table: String,
    /// Table title.
    pub title: String,
    /// Row, from 0.
    pub row: usize,
    /// Column, from 0.
    pub col: usize,
    /// Column breakpoint.
    pub x: f64,
    /// Row breakpoint.
    pub y: f64,
    /// Value now.
    pub old: f64,
    /// Value as it will be stored (`old` when the cell stays).
    pub new: f64,
    /// What the data (or the person) asked for, before any limit.
    pub wish: f64,
    /// Samples behind it (rows, or a sum of weights).
    pub samples: f64,
    /// Logs behind it.
    pub logs: usize,
    /// Pulls or knock onsets behind it, by rule.
    pub events: usize,
    /// The limit, neighbour or finding that cut the wish, if any.
    pub limited_by: Option<String>,
    /// Copied from the driven slot's table.
    pub mirrored: bool,
}

/// The answer of a rule.
#[derive(Debug, Clone, Serialize)]
pub struct Outcome {
    /// The rule.
    pub rule: String,
    /// How it ended.
    pub status: Status,
    /// One or two plain sentences.
    pub summary: String,
    /// The change, ready for `tune_core::apply`; empty unless `status` is `Proposal`.
    pub edits: Vec<CellEdit>,
    /// One entry per edit, then the wishes that were not followed.
    pub reasons: Vec<CellReason>,
    /// Remarks (logs left out, what to log next ...).
    pub notes: Vec<String>,
}

/// A hard limit that an edit breaks.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Violation {
    /// Short name of the limit (`not_allowed_table`, `absolute`, `step`, `never_up`, `blocked` ...).
    pub limit: String,
    /// Table id (as given, when it does not exist).
    pub table: String,
    /// Table title.
    pub title: String,
    /// Row, for a limit on one cell.
    pub row: Option<usize>,
    /// Column.
    pub col: Option<usize>,
    /// The value as it would be stored.
    pub value: Option<f64>,
    /// A plain sentence.
    pub what: String,
}

/// How the last change turned out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Judgement {
    /// It helped.
    Better,
    /// No clear effect.
    Unchanged,
    /// It hurt: offer the revert first.
    Worse,
    /// The two drives differ too much in weather.
    NotComparable,
    /// Not enough driving to say.
    TooLittleData,
}

/// The answer of `judge`.
#[derive(Debug, Clone, Serialize)]
pub struct Verdict {
    /// The judgement.
    pub result: Judgement,
    /// The rule whose tables changed; `None` when nothing or several kinds changed.
    pub rule: Option<String>,
    /// What was compared, with its unit.
    pub measure: String,
    /// Its value before the change.
    pub before: Option<f64>,
    /// Its value after.
    pub after: Option<f64>,
    /// Plain sentences.
    pub what: String,
    /// Stop findings that were not there before.
    pub new_stops: Vec<Finding>,
    /// The old values, filled when the result is `Worse`; a normal proposal, still under every limit.
    pub revert: Vec<CellEdit>,
    /// Remarks.
    pub notes: Vec<String>,
}

/// Why a rule could not be run at all. A rule that ran and declined gives an [`Outcome`] instead.
#[derive(Debug, thiserror::Error)]
pub enum RuleError {
    /// No such rule.
    #[error("there is no rule {0:?}; the rules are: timing, fuel, wgdc, load_target")]
    UnknownRule(String),
    /// Reading or writing a table failed.
    #[error(transparent)]
    Core(#[from] tune_core::Error),
}

/// Result of this crate (another error type can be named).
pub type Result<T, E = RuleError> = std::result::Result<T, E>;
