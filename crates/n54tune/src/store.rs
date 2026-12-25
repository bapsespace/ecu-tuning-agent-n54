//! The project store: an append-only journal per project, plus own copies of the XDF and the bins.
//!
//! `projects/<id>/journal/000001.<sha256 of the file>.json` holds one [`Entry`]; each names the hash of the one before
//! it, so a changed, missing or added entry is noticed. Nothing is rewritten and nothing is deleted. The state of a
//! project is what the entries add up to ([`Project::apply`], which also refuses impossible steps).
//! `projects/<id>/files/<sha256>` are the copies; they are hashed at every load.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tune_core::CellEdit;
use tune_logs::scrub;
use tune_rules::{CarProfile, Wish};

use crate::error::{refuse, Error, Result};
use crate::system::{self, Os, HERE};

/// Version of the journal format; a newer one is refused.
pub const FORMAT: u32 = 1;
/// XDFs and bins above this are refused.
const MAX_FILE: u64 = 64 << 20;
/// A journal entry above this is not ours.
const MAX_ENTRY: u64 = 64 << 20;

/// Who did something.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Actor {
    /// The language model, through the MCP server.
    Llm,
    /// A person in the viewer.
    Viewer,
    /// A person in a terminal.
    Cli,
    /// The program itself (a log's stamp).
    Program,
}

impl Actor {
    fn is_person(self) -> bool {
        matches!(self, Actor::Viewer | Actor::Cli)
    }
}

/// A file the store holds a copy of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileRef {
    /// Its name when it was taken in, scrubbed.
    pub name: String,
    /// SHA-256 of its bytes, lower-case hex.
    pub sha256: String,
}

/// A log: where it is and what it was. The file is not copied (its header holds a VIN).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LogRef {
    /// `L1`, `L2` ...
    pub id: String,
    /// Absolute path.
    pub path: String,
    /// SHA-256 of the file.
    pub sha256: String,
    /// File name, scrubbed.
    pub name: String,
    /// ECU software id from the log.
    pub ecu: Option<String>,
    /// Bin name from MHD's stamp.
    pub stamp: Option<String>,
    /// Seconds of driving.
    pub seconds: f64,
}

/// What made a proposal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// One of the rules.
    Rule,
    /// Back to an earlier revision.
    Rollback,
}

/// A proposed revision, as computed. Never changed afterwards.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Proposal {
    /// Its number, from 1; 0 is the bin the project started with.
    pub rev: u32,
    /// The approved revision it changes.
    pub parent: u32,
    /// What made it.
    pub kind: Kind,
    /// Rule id, for `Kind::Rule`.
    pub rule: Option<String>,
    /// The load wish, for `load_target`.
    pub wish: Option<Wish>,
    /// Target revision, for `Kind::Rollback`.
    pub back_to: Option<u32>,
    /// Plain sentences.
    pub summary: String,
    /// The change.
    pub edits: Vec<CellEdit>,
    /// `tune_rules::CellReason`s.
    pub reasons: Value,
    /// Remarks of the rule.
    pub notes: Vec<String>,
    /// `tune_rules::Finding`s at that time.
    pub findings: Value,
    /// Broken limits (`tune_rules::Violation`s); only a person's override lets any through.
    pub violations: Value,
    /// Logs it was computed from.
    pub logs: Vec<String>,
    /// The confirmed car profile it was computed with.
    pub profile: Option<CarProfile>,
    /// SHA-256 of the resulting bin.
    pub bin: String,
    /// Who asked for it.
    pub by: Actor,
}

/// Limits a person switched off, for good on the record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Override {
    /// One per broken limit: `limit|table|row|col`, and for a finding of the logs its name and a print of all it showed.
    /// The same finding with more behind it has another key, so it needs an override of its own.
    pub keys: Vec<String>,
    /// The sentences the person was shown.
    pub what: Vec<String>,
}

/// One step in a project's life.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// The first entry.
    Created {
        /// Name for people.
        name: String,
        /// The definition.
        xdf: FileRef,
        /// The bin that is in the car now: revision 0.
        base: FileRef,
        /// ECU software id in the bin.
        ecu: Option<String>,
    },
    /// Someone suggests what the car is.
    ProfileSuggested {
        /// The suggestion.
        profile: CarProfile,
        /// Who.
        by: Actor,
    },
    /// A person says what the car is.
    ProfileConfirmed {
        /// The profile that counts from now on.
        profile: CarProfile,
        /// Viewer or CLI.
        by: Actor,
    },
    /// A log joins.
    LogAdded {
        /// The log.
        log: LogRef,
    },
    /// Someone suggests which revision a log ran on.
    LogRevisionSuggested {
        /// Log id.
        log: String,
        /// Revision.
        revision: u32,
        /// Who.
        by: Actor,
    },
    /// A person says which revision a log ran on.
    LogRevisionConfirmed {
        /// Log id.
        log: String,
        /// Revision; `None` = none of these, leave the log out.
        revision: Option<u32>,
        /// Viewer or CLI.
        by: Actor,
        /// For a log left out: what it showed that blocks something. The person was told before.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        showed: Vec<String>,
    },
    /// The same file (same hash) is at another place now.
    LogMoved {
        /// Log id.
        log: String,
        /// Absolute path.
        path: String,
        /// Who.
        by: Actor,
    },
    /// A new revision, proposed.
    Proposed(Box<Proposal>),
    /// A person approved a proposal: it is now the current revision.
    Approved {
        /// Revision.
        rev: u32,
        /// Viewer or CLI.
        by: Actor,
        /// Limits switched off (CLI only).
        #[serde(default, rename = "override")]
        over: Option<Override>,
    },
    /// A person turned a proposal down.
    Rejected {
        /// Revision.
        rev: u32,
        /// Viewer or CLI.
        by: Actor,
        /// In the person's words.
        note: String,
    },
    /// A bin was written for flashing.
    Exported {
        /// Revision.
        rev: u32,
        /// File name given.
        name: String,
        /// Viewer or CLI.
        by: Actor,
        /// Limits switched off at export (CLI only).
        #[serde(default, rename = "override")]
        over: Option<Override>,
    },
    /// A person says the revision never ran in the car, so there is nothing to judge.
    NotDriven {
        /// Revision.
        rev: u32,
        /// Viewer or CLI.
        by: Actor,
    },
}

/// A journal file.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Entry {
    format: u32,
    seq: u64,
    /// Hash of the entry before; empty for the first.
    prev: String,
    /// UTC, `YYYY-MM-DD HH:MM:SS`.
    time: String,
    #[serde(flatten)]
    event: Event,
}

/// Where a revision stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Waits for a person.
    Proposed,
    /// Another revision was approved since: it can't be approved any more.
    Outdated,
    /// A person approved it.
    Approved,
    /// A person turned it down.
    Rejected,
    /// Approved and written out.
    Exported,
}

/// A proposal and what became of it.
#[derive(Debug, Clone)]
pub struct Revision {
    /// As computed.
    pub proposal: Proposal,
    /// When.
    pub time: String,
    /// Where it stands.
    pub state: State,
    /// Who decided, when.
    pub decided: Option<(Actor, String)>,
    /// The person's words on a rejection.
    pub note: String,
    /// Limits a person switched off.
    pub over: Option<Override>,
    /// File names written, with the time.
    pub exports: Vec<(String, String)>,
    /// A person said it never ran.
    pub not_driven: bool,
}

/// A log and what is known about it.
#[derive(Debug, Clone)]
pub struct LogState {
    /// The file.
    pub log: LogRef,
    /// The last suggestion of its revision.
    pub suggested: Option<(u32, Actor)>,
    /// What a person confirmed: `Some(None)` = none of these.
    pub confirmed: Option<Option<u32>>,
    /// What a log that was left out had shown.
    pub showed: Vec<String>,
}

/// A project: the sum of its journal.
#[derive(Debug, Clone)]
pub struct Project {
    /// Folder name.
    pub id: String,
    /// Name for people.
    pub name: String,
    /// When it was made.
    pub created: String,
    /// The definition.
    pub xdf: FileRef,
    /// Revision 0.
    pub base: FileRef,
    /// ECU software id in the bin.
    pub ecu: Option<String>,
    /// The profile that counts.
    pub profile: Option<CarProfile>,
    /// A newer suggestion, not confirmed.
    pub profile_suggested: Option<(CarProfile, Actor)>,
    /// Logs in the order added.
    pub logs: Vec<LogState>,
    /// Revisions 1 ...
    pub revisions: Vec<Revision>,
    /// The approved revision everything builds on.
    pub head: u32,
    /// Number of journal entries.
    pub seq: u64,
    last_hash: String,
}

fn impossible(what: &str) -> Error {
    Error::Refused(what.to_string())
}

impl Project {
    fn start(id: &str, time: &str, event: Event) -> Result<Project> {
        let Event::Created { name, xdf, base, ecu } = event else {
            return Err(impossible("the first entry must create the project"));
        };
        Ok(Project {
            id: id.into(),
            name,
            created: time.into(),
            xdf,
            base,
            ecu,
            profile: None,
            profile_suggested: None,
            logs: Vec::new(),
            revisions: Vec::new(),
            head: 0,
            seq: 1,
            last_hash: String::new(),
        })
    }

    /// A revision by number (not 0).
    pub fn revision(&self, rev: u32) -> Result<&Revision> {
        (rev as usize)
            .checked_sub(1)
            .and_then(|i| self.revisions.get(i))
            .ok_or_else(|| {
                Error::NotFound(format!(
                    "there is no revision r{rev} to look at; this project has r1 to r{} (r0 is the bin it started with)",
                    self.revisions.len()
                ))
            })
    }

    fn revision_mut(&mut self, rev: u32) -> Result<&mut Revision> {
        self.revision(rev)?;
        self.revisions
            .get_mut(rev as usize - 1)
            .ok_or_else(|| impossible("no such revision"))
    }

    /// SHA-256 of a revision's bin.
    pub fn bin_sha(&self, rev: u32) -> Result<&str> {
        if rev == 0 {
            return Ok(&self.base.sha256);
        }
        Ok(&self.revision(rev)?.proposal.bin)
    }

    /// The approved revisions from the first after the base up to `rev`, oldest first.
    pub fn chain(&self, rev: u32) -> Vec<&Revision> {
        let mut out = Vec::new();
        let mut at = rev;
        while let Ok(r) = self.revision(at) {
            out.push(r);
            at = r.proposal.parent; // always smaller, `apply` checks it
        }
        out.reverse();
        out
    }

    /// Does this revision exist and did a person ever approve it (0 always)? Only such ones can have been in the car.
    pub fn was_approved(&self, rev: u32) -> bool {
        rev == 0 || self.revision(rev).is_ok_and(|r| matches!(r.state, State::Approved | State::Exported))
    }

    /// A log by id.
    pub fn log(&self, id: &str) -> Result<&LogState> {
        self.logs
            .iter()
            .find(|l| l.log.id.eq_ignore_ascii_case(id))
            .ok_or_else(|| Error::NotFound(format!("no log {id:?} in this project; project_status lists the ids")))
    }

    /// Takes one step, or refuses it. The same check guards new entries and the reading of old ones.
    fn apply(&mut self, time: &str, event: Event) -> Result<()> {
        let person = |by: Actor| {
            if by.is_person() {
                Ok(())
            } else {
                Err(impossible("only a person can do this, in the viewer or a terminal"))
            }
        };
        match event {
            Event::Created { .. } => return Err(impossible("the project exists already")),
            Event::ProfileSuggested { profile, by } => self.profile_suggested = Some((profile, by)),
            Event::ProfileConfirmed { profile, by } => {
                person(by)?;
                self.profile = Some(profile);
                self.profile_suggested = None;
            }
            Event::LogAdded { log } => {
                if self.logs.iter().any(|l| l.log.id == log.id || l.log.sha256 == log.sha256) {
                    return Err(impossible("this log is already in the project"));
                }
                self.logs.push(LogState {
                    log,
                    suggested: None,
                    confirmed: None,
                    showed: Vec::new(),
                });
            }
            Event::LogRevisionSuggested { log, revision, by } => {
                self.can_have_run(revision)?;
                self.log_mut(&log)?.suggested = Some((revision, by));
            }
            Event::LogRevisionConfirmed { log, revision, by, showed } => {
                person(by)?;
                if let Some(r) = revision {
                    self.can_have_run(r)?;
                    if r > 0 {
                        // a log of it proves that it was driven after all
                        self.revision_mut(r)?.not_driven = false;
                    }
                }
                let l = self.log_mut(&log)?;
                l.confirmed = Some(revision);
                l.showed = showed;
            }
            Event::LogMoved { log, path, .. } => self.log_mut(&log)?.log.path = path,
            Event::Proposed(p) => {
                if p.rev as usize != self.revisions.len() + 1 {
                    return Err(impossible("revision numbers must follow each other"));
                }
                if p.parent != self.head {
                    return Err(impossible("a proposal must build on the current revision"));
                }
                self.revisions.push(Revision {
                    proposal: *p,
                    time: time.into(),
                    state: State::Proposed,
                    decided: None,
                    note: String::new(),
                    over: None,
                    exports: Vec::new(),
                    not_driven: false,
                });
            }
            Event::Approved { rev, by, over } => {
                person(by)?;
                if over.is_some() && by != Actor::Cli {
                    return Err(impossible("a limit can only be switched off in a terminal"));
                }
                let r = self.revision_mut(rev)?;
                if r.state != State::Proposed {
                    return Err(Error::Refused(format!("r{rev} is {}, it can't be approved", r.state.word())));
                }
                r.state = State::Approved;
                r.decided = Some((by, time.into()));
                r.over = over;
                self.head = rev;
                for other in &mut self.revisions {
                    if other.state == State::Proposed {
                        other.state = State::Outdated;
                    }
                }
            }
            Event::Rejected { rev, by, note } => {
                person(by)?;
                let r = self.revision_mut(rev)?;
                if !matches!(r.state, State::Proposed | State::Outdated) {
                    return Err(Error::Refused(format!("r{rev} is {}, it can't be rejected", r.state.word())));
                }
                r.state = State::Rejected;
                r.decided = Some((by, time.into()));
                r.note = note;
            }
            Event::Exported { rev, name, by, over } => {
                person(by)?;
                if over.is_some() && by != Actor::Cli {
                    return Err(impossible("a limit can only be switched off in a terminal"));
                }
                let r = self.revision_mut(rev)?;
                if !matches!(r.state, State::Approved | State::Exported) {
                    return Err(Error::Refused(format!(
                        "r{rev} is {}; only an approved revision can be exported",
                        r.state.word()
                    )));
                }
                r.state = State::Exported;
                r.exports.push((name, time.into()));
                if let Some(new) = over {
                    let all = r.over.get_or_insert(Override { keys: vec![], what: vec![] });
                    all.keys.extend(new.keys);
                    all.what.extend(new.what);
                }
            }
            Event::NotDriven { rev, by } => {
                person(by)?;
                if self.logs.iter().any(|l| l.confirmed == Some(Some(rev))) {
                    return Err(Error::Refused(format!("there are logs of r{rev}, so it was driven")));
                }
                self.revision_mut(rev)?.not_driven = true;
            }
        }
        self.seq += 1;
        Ok(())
    }

    fn can_have_run(&self, rev: u32) -> Result<()> {
        if self.was_approved(rev) {
            return Ok(());
        }
        self.revision(rev)?;
        refuse(format!("r{rev} was never approved, so no log can come from it"))
    }

    fn log_mut(&mut self, id: &str) -> Result<&mut LogState> {
        let id = self.log(id)?.log.id.clone();
        self.logs
            .iter_mut()
            .find(|l| l.log.id == id)
            .ok_or_else(|| impossible("no such log"))
    }
}

impl State {
    /// For sentences.
    pub fn word(self) -> &'static str {
        match self {
            State::Proposed => "proposed",
            State::Outdated => "outdated",
            State::Approved => "approved",
            State::Rejected => "rejected",
            State::Exported => "exported",
        }
    }
}

/// SHA-256 as lower-case hex.
pub fn sha256(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

/// Reads a file whole, refusing one larger than `max`.
pub fn read_capped(path: &Path, max: u64) -> Result<Vec<u8>> {
    let io = |e| Error::Io(format!("can't read {}", scrub(&path.display().to_string())), e);
    if HERE == Os::Windows && path.is_dir() {
        // opening it would only say "access denied"
        return refuse(format!("{} is not a file", scrub(&path.display().to_string())));
    }
    let file = File::open(path).map_err(io)?;
    if !file.metadata().map_err(io)?.is_file() {
        return refuse(format!("{} is not a file", scrub(&path.display().to_string())));
    }
    let mut data = Vec::new();
    file.take(max + 1).read_to_end(&mut data).map_err(io)?;
    if data.len() as u64 > max {
        return refuse(format!(
            "{} is larger than {} MB, not read",
            scrub(&path.display().to_string()),
            max >> 20
        ));
    }
    Ok(data)
}

/// Reads an XDF or a bin.
pub fn read_input(path: &Path) -> Result<Vec<u8>> {
    read_capped(path, MAX_FILE)
}

/// Refuses text that holds something like a VIN; also drops control characters and limits the length.
pub fn clean_text(what: &str, text: &str, max: usize) -> Result<String> {
    if scrub(text) != text {
        return refuse(format!("{what} seems to hold a VIN (17 letters and digits); leave it out"));
    }
    Ok(text.chars().filter(|c| !c.is_control() || *c == '\n').take(max).collect())
}

fn no_vin(v: &Value) -> bool {
    match v {
        // a SHA-256 is the one text that may look like one
        Value::String(s) => (s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())) || scrub(s) == *s,
        Value::Array(a) => a.iter().all(no_vin),
        Value::Object(o) => o.values().all(no_vin),
        _ => true,
    }
}

/// UTC now, `YYYY-MM-DD HH:MM:SS`.
fn now() -> String {
    clock(0)
}

/// Is this a day of the calendar, written `YYYY-MM-DD`, that has begun somewhere on earth?
pub fn is_past_day(d: &str) -> bool {
    let shape = d.len() == 10 && d.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() });
    let part = |r: std::ops::Range<usize>| d.get(r).and_then(|t| t.parse::<u32>().ok()).unwrap_or(0);
    if !shape {
        return false;
    }
    let (y, m, day) = (part(0..4), part(5..7), part(8..10));
    let last = match m {
        2 if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => 0,
    };
    // the clocks of the earliest time zone are 14 hours before UTC
    (1..=last).contains(&day) && y > 0 && clock(14 * 3600).get(..10).is_some_and(|today| d <= today)
}

/// UTC in this many seconds.
fn clock(ahead: u64) -> String {
    let s = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) + ahead;
    let (days, rest) = ((s / 86400) as i64, s % 86400);
    // days to civil date, Howard Hinnant's algorithm
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}", rest / 3600, rest / 60 % 60, rest % 60)
}

fn slug(name: &str, os: Os) -> String {
    let mut s = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            s.push(c.to_ascii_lowercase());
        } else if !s.is_empty() && !s.ends_with('-') {
            s.push('-');
        }
        if s.len() >= 40 {
            break;
        }
    }
    let s = s.trim_matches('-');
    match s {
        "" => "project".into(),
        // no folder on Windows can be called `con` or `nul`
        s if os == Os::Windows && system::is_device(s) => format!("{s}-project"),
        s => s.into(),
    }
}

fn is_id(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn sync_dir(dir: &Path) {
    // Makes the new name durable; Windows and some file systems can't, and the entry is complete either way.
    if let Ok(d) = File::open(dir) {
        let _ = d.sync_all();
    }
}

/// Writes a file under a temporary name and renames it when complete. The caller holds the project's lock or owns the
/// folder.
fn write_atomic(dir: &Path, name: &str, data: &[u8]) -> Result<()> {
    let path = dir.join(name);
    let io = |e| Error::Io(format!("can't write {}", path.display()), e);
    let tmp = dir.join(format!("{name}.{}.tmp", std::process::id()));
    let mut f = OpenOptions::new().write(true).create(true).truncate(true).open(&tmp).map_err(io)?;
    f.write_all(data).and_then(|()| f.sync_all()).map_err(io)?;
    drop(f);
    if fs::symlink_metadata(&path).is_ok() {
        return Err(Error::Damaged(format!("{} exists already; nothing was overwritten", path.display())));
    }
    system::rename(&tmp, &path).map_err(io)?;
    sync_dir(dir);
    Ok(())
}

/// The folder all projects live in.
pub struct Store {
    root: PathBuf,
}

impl Store {
    /// `$N54TUNE_HOME`, else `~/.local/share/n54tune`; on Windows `%USERPROFILE%\.n54tune`.
    pub fn open_default() -> Result<Store> {
        system::store_folder(HERE, system::env).map(Store::at).map_err(Error::Refused)
    }

    /// A store in this folder (made when the first project is).
    pub fn at(root: PathBuf) -> Store {
        Store { root }
    }

    /// Where fetched starting files are kept.
    pub fn base_dir(&self) -> PathBuf {
        self.root.join("base")
    }

    fn projects_dir(&self) -> PathBuf {
        self.root.join("projects")
    }

    /// The ids of all projects, sorted.
    pub fn ids(&self) -> Result<Vec<String>> {
        let dir = self.projects_dir();
        let entries = match fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(Error::Io(format!("can't read {}", dir.display()), e)),
        };
        let mut ids: Vec<String> = entries
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|n| is_id(n))
            .collect();
        ids.sort();
        Ok(ids)
    }

    /// The project with this id or exact name; without one, the only project there is.
    pub fn find(&self, wanted: Option<&str>) -> Result<Project> {
        let ids = self.ids()?;
        let Some(wanted) = wanted.map(str::trim).filter(|w| !w.is_empty()) else {
            return match ids.as_slice() {
                [one] => self.load(one),
                [] => Err(Error::NotFound("there is no project yet; create one (create_project, or `n54tune project new`)".into())),
                many => refuse(format!("there are {} projects, say which: {}", many.len(), many.join(", "))),
            };
        };
        // compared with what is there, never used as a path
        if let Some(id) = ids.iter().find(|i| *i == wanted) {
            return self.load(id);
        }
        let mut named: Vec<Project> = ids.iter().filter_map(|id| self.load(id).ok()).filter(|p| p.name == wanted).collect();
        if named.len() > 1 {
            let ids: Vec<&str> = named.iter().map(|p| p.id.as_str()).collect();
            return refuse(format!("{} projects have this name; say which by its id: {}", ids.len(), ids.join(", ")));
        }
        if let Some(p) = named.pop() {
            return Ok(p);
        }
        let known = if ids.is_empty() { "none yet".into() } else { ids.join(", ") };
        Err(Error::NotFound(format!("no project by that name; the projects are: {known}")))
    }

    fn dir(&self, id: &str) -> Result<PathBuf> {
        if !is_id(id) {
            return refuse("not a project id");
        }
        Ok(self.projects_dir().join(id))
    }

    /// Reads a project's journal, checking every entry.
    pub fn load(&self, id: &str) -> Result<Project> {
        let dir = self.dir(id)?.join("journal");
        let bad = |what: String| {
            Error::Damaged(format!(
                "project {id}: {what}. The store was changed from outside this program; restore the folder from a backup"
            ))
        };
        let mut names: BTreeMap<u64, String> = BTreeMap::new();
        for e in fs::read_dir(&dir).map_err(|e| Error::Io(format!("can't read project {id}"), e))? {
            let e = e.map_err(|e| Error::Io(format!("can't read project {id}"), e))?;
            let Ok(name) = e.file_name().into_string() else { continue };
            let Some(stem) = name.strip_suffix(".json") else { continue }; // a crash leaves *.tmp
            let parts = stem.split_once('.').and_then(|(n, h)| Some((n.parse::<u64>().ok()?, h.to_string())));
            let Some((n, hash)) = parts else {
                return Err(bad(format!("unknown file {:?} in the journal", scrub(&name))));
            };
            if names.insert(n, hash).is_some() {
                return Err(bad(format!("entry {n} exists twice")));
            }
        }
        let mut project: Option<Project> = None;
        let mut prev = String::new();
        for (i, (n, hash)) in names.iter().enumerate() {
            if *n != i as u64 + 1 {
                return Err(bad(format!("entry {} is missing", i + 1)));
            }
            let data = read_capped(&dir.join(format!("{n:06}.{hash}.json")), MAX_ENTRY)?;
            if sha256(&data) != *hash {
                return Err(bad(format!("entry {n} was changed")));
            }
            #[derive(Deserialize)]
            struct Head {
                format: u32,
            }
            let head: Head = serde_json::from_slice(&data).map_err(|e| bad(format!("entry {n}: {e}")))?;
            if head.format > FORMAT {
                return refuse(format!(
                    "project {id} was written by a newer n54tune (format {}, this one knows {FORMAT}); update the program",
                    head.format
                ));
            }
            let entry: Entry = serde_json::from_slice(&data).map_err(|e| bad(format!("entry {n}: {e}")))?;
            if entry.seq != *n || entry.prev != prev {
                return Err(bad(format!("entry {n} does not follow the one before it")));
            }
            match &mut project {
                None => project = Some(Project::start(id, &entry.time, entry.event)?),
                Some(p) => p.apply(&entry.time, entry.event).map_err(|e| bad(format!("entry {n}: {e}")))?,
            }
            prev.clone_from(hash);
        }
        let mut p = project.ok_or_else(|| bad("the journal is empty".into()))?;
        p.last_hash = prev;
        Ok(p)
    }

    /// Holds the project against other processes until the file is dropped.
    fn lock(&self, id: &str) -> Result<File> {
        let path = self.dir(id)?.join("lock");
        let io = |e| Error::Io(format!("can't lock project {id}"), e);
        let file = OpenOptions::new().write(true).create(true).truncate(false).open(&path).map_err(io)?;
        let start = Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(fs::TryLockError::WouldBlock) if start.elapsed() < Duration::from_secs(10) => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(fs::TryLockError::WouldBlock) => {
                    return Err(Error::Busy(format!("project {id} is being changed by another n54tune; try again")));
                }
                Err(fs::TryLockError::Error(e)) => return Err(io(e)),
            }
        }
    }

    /// Adds entries on top of the state `seen` and returns the new state. If anyone changed the project since `seen` was read, nothing is
    /// written: what was decided on is no longer what is there.
    pub fn append(&self, seen: &Project, events: Vec<Event>) -> Result<Project> {
        let _lock = self.lock(&seen.id)?;
        let mut p = self.load(&seen.id)?;
        if p.seq != seen.seq || p.last_hash != seen.last_hash {
            return Err(Error::Busy("the project was changed meanwhile; look at it again and repeat".into()));
        }
        let dir = self.dir(&seen.id)?.join("journal");
        // every step is tried before the first one is written
        let mut trial = p.clone();
        let time = now();
        for e in &events {
            trial.apply(&time, e.clone())?;
        }
        for event in events {
            write_entry(&dir, &mut p, &time, event)?;
        }
        Ok(p)
    }

    /// Makes a project. `xdf` and `base` are (file name, bytes).
    pub fn create(&self, name: &str, xdf: (&str, &[u8]), base: (&str, &[u8]), ecu: Option<String>) -> Result<Project> {
        let name = clean_text("the project name", name.trim(), 80)?.replace('\n', " ");
        if name.is_empty() {
            return refuse("give the project a name");
        }
        let projects = self.projects_dir();
        let io = |e| Error::Io(format!("can't make a project in {}", projects.display()), e);
        make_private_dir(&projects).map_err(io)?;
        let mut tag = [0u8; 8];
        random(&mut tag)?;
        // a dot and capitals: never taken for a project id if a crash leaves it behind
        let tmp = projects.join(format!(".NEW-{}", u64::from_le_bytes(tag)));
        make_private_dir(&tmp.join("journal")).map_err(io)?;
        make_private_dir(&tmp.join("files")).map_err(io)?;
        let file_ref = |(n, data): (&str, &[u8])| FileRef {
            name: scrub(n).chars().filter(|c| !c.is_control()).collect(),
            sha256: sha256(data),
        };
        let (x, b) = (file_ref(xdf), file_ref(base));
        write_atomic(&tmp.join("files"), &x.sha256, xdf.1)?;
        if b.sha256 != x.sha256 {
            write_atomic(&tmp.join("files"), &b.sha256, base.1)?;
        }
        let event = Event::Created {
            name: name.clone(),
            xdf: x,
            base: b,
            ecu,
        };
        let entry = Entry {
            format: FORMAT,
            seq: 1,
            prev: String::new(),
            time: now(),
            event,
        };
        put_entry(&tmp.join("journal"), &entry)?;
        let stem = slug(&name, HERE);
        for n in 1..1000 {
            let id = if n == 1 { stem.clone() } else { format!("{stem}-{n}") };
            let target = projects.join(&id);
            if fs::symlink_metadata(&target).is_ok() {
                continue;
            }
            match system::rename(&tmp, &target) {
                Ok(()) => {
                    sync_dir(&projects);
                    return self.load(&id);
                }
                // someone else took the name in this moment
                Err(_) if fs::symlink_metadata(&target).is_ok() => continue,
                Err(e) => return Err(io(e)),
            }
        }
        refuse("too many projects with this name; choose another")
    }

    /// The bytes of a stored file, checked against its hash.
    pub fn read_file(&self, p: &Project, sha: &str) -> Result<Vec<u8>> {
        let path = self.file_path(p, sha)?;
        let data = read_capped(&path, MAX_FILE)?;
        if sha256(&data) != sha {
            return Err(Error::Damaged(format!(
                "a stored file of project {} was changed from outside ({}...); restore it from a backup",
                p.id,
                &sha[..12]
            )));
        }
        Ok(data)
    }

    fn file_path(&self, p: &Project, sha: &str) -> Result<PathBuf> {
        if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::Damaged(format!("project {}: a file hash in the journal is not one", p.id)));
        }
        Ok(self.dir(&p.id)?.join("files").join(sha))
    }

    /// Keeps a copy of these bytes and returns their hash. Bytes already there are checked, not written again.
    pub fn put_file(&self, p: &Project, data: &[u8]) -> Result<String> {
        let sha = sha256(data);
        let _lock = self.lock(&p.id)?;
        if fs::symlink_metadata(self.file_path(p, &sha)?).is_ok() {
            self.read_file(p, &sha)?;
        } else {
            write_atomic(&self.dir(&p.id)?.join("files"), &sha, data)?;
        }
        Ok(sha)
    }
}

fn make_private_dir(path: &Path) -> std::io::Result<()> {
    let mut b = fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    b.create(path)
}

/// Random bytes from the system.
pub fn random(buf: &mut [u8]) -> Result<()> {
    getrandom::fill(buf).map_err(|e| Error::Refused(format!("the system gives no random numbers: {e}")))
}

fn put_entry(dir: &Path, entry: &Entry) -> Result<String> {
    let broken = |e: serde_json::Error| Error::Refused(format!("can't store this: {e}"));
    if !no_vin(&serde_json::to_value(entry).map_err(broken)?) {
        return refuse("this holds something that looks like a VIN; nothing was stored");
    }
    let data = serde_json::to_vec_pretty(entry).map_err(broken)?;
    let hash = sha256(&data);
    write_atomic(dir, &format!("{:06}.{hash}.json", entry.seq), &data)?;
    Ok(hash)
}

fn write_entry(dir: &Path, p: &mut Project, time: &str, event: Event) -> Result<()> {
    p.apply(time, event.clone())?;
    let entry = Entry {
        format: FORMAT,
        seq: p.seq,
        prev: p.last_hash.clone(),
        time: time.into(),
        event,
    };
    p.last_hash = put_entry(dir, &entry)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_folder_has_a_name_windows_takes() {
        for (name, id) in [("Con", "con-project"), ("nul", "nul-project"), ("My Car", "my-car"), ("..", "project"), ("Console", "console")] {
            assert_eq!(slug(name, Os::Windows), id);
        }
        assert_eq!(slug("Con", Os::Linux), "con");
    }
}
