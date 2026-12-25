//! What can be done with a project. The MCP server, the viewer and the CLI all go through here, so the same checks
//! hold for each. Things only a person may do take a [`Person`], which the MCP server has no way to make.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use serde::Serialize;
use serde_json::{json, Value};
use tune_core::{apply, diff, fix_checksums, read_table, write_new, Bin, CellEdit, Diff, TableView, Xdf};
use tune_logs::{find_pulls, scrub, Log, Pull};
use tune_rules::{
    check_limits, judge, review, rules, run, CarProfile, Finding, Input, Judgement, LogSource, Outcome, Review, Status, Verdict,
    Violation, Wish,
};

use crate::base;
use crate::error::{refuse, Error, Result};
use crate::logs::{by_finding, cant_count, ecu_of, left_out_note, oddities, short, stamp_match};
use crate::store::{
    clean_text, is_past_day, read_capped, read_input, sha256, Actor, Event, Kind, LogRef, Override, Project, Proposal, State, Store,
};
use crate::system::{self, HERE};

/// Proof that a person is acting: made only by the viewer after its checks, and by the CLI after a typed confirmation.
#[derive(Debug, Clone, Copy)]
pub struct Person(Actor);

impl Person {
    /// The viewer, for a request that passed cookie, origin and CSRF checks.
    pub(crate) fn in_viewer() -> Person {
        Person(Actor::Viewer)
    }
    /// The CLI, after a typed confirmation on a real terminal.
    pub(crate) fn in_terminal() -> Person {
        Person(Actor::Cli)
    }
}

/// The work behind every surface.
pub struct Service {
    /// The projects.
    pub store: Store,
    xdfs: Mutex<HashMap<String, Arc<Xdf>>>,
    logs: Mutex<HashMap<String, Arc<Log>>>,
}

/// A log in memory with the revision a person confirmed.
pub struct UsedLog {
    /// `L1` ...
    pub id: String,
    /// The data.
    pub log: Arc<Log>,
    /// The revision it ran on, when confirmed.
    pub rev: Option<u32>,
}

/// A project with its files loaded and checked.
pub struct Loaded {
    /// The project.
    pub p: Project,
    /// The definition.
    pub xdf: Arc<Xdf>,
    bins: BTreeMap<u32, Arc<Bin>>,
    /// Logs that can be read, minus those a person excluded.
    pub logs: Vec<UsedLog>,
    /// Confirmed logs that can't be read now, as "L2 (name) can't be read where it was".
    pub unread: Vec<String>,
    /// What to know about the logs: unread, undecided, left out although they showed something.
    pub log_problems: Vec<String>,
}

/// A broken limit with the key an override has to name.
#[derive(Debug, Clone, Serialize)]
pub struct Broken {
    /// The limit.
    #[serde(flatten)]
    pub limit: Violation,
    /// See [`Override::keys`].
    pub key: String,
}

/// What came of telling which revision logs ran on.
pub enum Told {
    /// Nothing was stored yet: the person has to see these sentences first.
    Ask(Vec<String>),
    /// Stored.
    Done(Box<Project>),
}

/// What came of adding logs.
pub struct Added {
    /// The project after it.
    pub project: Project,
    /// A line per file.
    pub lines: Vec<String>,
    /// The lines among them that need attention.
    pub special: Vec<String>,
}

/// What came of asking for a revision.
#[derive(Debug, Serialize)]
pub struct Proposed {
    /// The new revision, when there is one.
    pub revision: Option<u32>,
    /// An identical proposal was already waiting.
    pub existing: bool,
    /// `proposal`, `no_change` or `refused`.
    pub status: Status,
    /// Plain sentences.
    pub summary: String,
    /// Remarks.
    pub notes: Vec<String>,
    /// Cells changed.
    pub cells: usize,
    /// Broken limits.
    pub violations: Vec<Violation>,
}

/// What should happen next, and by whom.
#[derive(Debug, Clone, Serialize)]
pub struct Next {
    /// `you` (the LLM) or `person`.
    pub who: &'static str,
    /// The tool to call, for `you`.
    pub tool: Option<&'static str>,
    /// In a sentence, for the LLM.
    pub what: String,
    /// The same for the person in the viewer or a terminal.
    pub for_person: String,
}

/// One changed table of a revision.
#[derive(Debug, Serialize)]
pub struct ChangedTable {
    /// Before.
    pub before: TableView,
    /// After.
    pub after: TableView,
    /// Changed cells as `[row, col]`.
    pub changed: Vec<(usize, usize)>,
}

/// Names a broken limit together with all that stands behind it, so that anything found later has another key.
fn key(v: &Violation, findings: &[Finding]) -> String {
    let n = |x: Option<usize>| x.map_or("-".into(), |x| x.to_string());
    let about: Vec<&Finding> = findings.iter().filter(|f| v.what.split_whitespace().any(|w| w == f.id)).collect();
    let behind = sha256(format!("{}\n{}", v.what, json!(about)).as_bytes());
    let names: Vec<&str> = about.iter().map(|f| f.id.as_str()).collect();
    format!("{}|{}|{}|{}|{}|{}", v.limit, v.table, n(v.row), n(v.col), names.join("+"), &behind[..12])
}

/// The rules say "remove"; what this program offers is leaving a log out.
fn our_words(text: &str) -> String {
    text.replace("Confirm or remove them", "Leave them out in the viewer")
}

fn to_json<T: Serialize>(v: &T) -> Result<Value> {
    serde_json::to_value(v).map_err(|e| Error::Refused(format!("can't store the result: {e}")))
}

/// `~/x` and absolute paths; anything else depends on where the server was started, so it is refused.
pub fn user_path(text: &str) -> Result<PathBuf> {
    match system::full_path(HERE, text, system::env) {
        Some(path) => Ok(path),
        None => refuse(format!("give the full path, {} (got {:?})", system::full_path_hint(HERE), scrub(text.trim()))),
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The 5 characters at 0x1FC07 of an MSD80/81 bin, e.g. `IKM0S`.
fn ecu_id(bin: &[u8]) -> Option<String> {
    let raw = bin.get(0x1FC07..0x1FC0C)?;
    raw.iter()
        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        .then(|| raw.iter().map(|b| char::from(*b)).collect())
}

/// What became of the checksums in an exported bin.
#[derive(Debug, Clone, Serialize)]
pub struct Checksums {
    /// All that this program looks at are right in the exported file.
    pub ok: bool,
    /// The same for a person.
    pub text: String,
}

impl Loaded {
    /// A revision's bin.
    pub fn bin(&self, rev: u32) -> Result<&Arc<Bin>> {
        self.bins.get(&rev).ok_or_else(|| {
            Error::NotFound(format!("there is no revision r{rev}; this project has r0 (the start) to r{}", self.p.revisions.len()))
        })
    }

    /// The bin as it is exported, and what to tell the person about its checksums. A bin this program does not know well
    /// enough stays as it is.
    pub fn for_export(&self, rev: u32) -> Result<(Bin, Checksums)> {
        let bin = self.bin(rev)?.as_ref();
        Ok(match fix_checksums(bin) {
            Ok(c) => {
                let mut text = match c.corrected.as_slice() {
                    [] => "The checksums are right.".to_string(),
                    all => format!("The checksums are corrected ({}).", all.join(", ")),
                };
                if !c.has_boot {
                    text += " This bin has no boot part, so that part was not checked.";
                }
                (c.bin, Checksums { ok: true, text })
            }
            Err(why) => {
                let text = format!("The checksums are NOT corrected: {why}. Your flash tool has to do that before you flash.");
                (bin.clone(), Checksums { ok: false, text })
            }
        })
    }

    /// Degrees taken out per cell on the way from the base to `rev`.
    fn timing_taken(&self, rev: u32) -> Result<Vec<CellEdit>> {
        let tables: &[&str] = rules().iter().find(|r| r.id == "timing").map_or(&[], |r| r.tables);
        let mut sum: BTreeMap<(String, usize, usize), f64> = BTreeMap::new();
        for r in self.p.chain(rev) {
            let done = apply(&self.xdf, self.bin(r.proposal.parent)?, &r.proposal.edits)?;
            for c in done.changes {
                if self.xdf.find(&c.table).is_ok_and(|t| tables.contains(&t.title.as_str())) {
                    *sum.entry((c.table, c.row, c.col)).or_default() += c.old - c.new;
                }
            }
        }
        Ok(sum
            .into_iter()
            .filter(|(_, v)| *v > 0.0)
            .map(|((table, row, col), value)| CellEdit { table, row, col, value })
            .collect())
    }

    /// Calls `f` with the rules' input for a change on top of `rev`, using the logs `keep` lets through.
    fn with_input<T>(
        &self,
        rev: u32,
        wish: Option<Wish>,
        keep: impl Fn(&UsedLog) -> bool,
        f: impl FnOnce(&Input) -> T,
    ) -> Result<T> {
        // without a confirmed revision a log counts for nothing; `unsettled` says so
        let logs: Vec<(&Log, u32)> = self.logs.iter().filter(|l| keep(l)).filter_map(|l| Some((l.log.as_ref(), l.rev?))).collect();
        self.with_sources(rev, wish, &logs, f)
    }

    fn with_sources<T>(&self, rev: u32, wish: Option<Wish>, logs: &[(&Log, u32)], f: impl FnOnce(&Input) -> T) -> Result<T> {
        let mut sources = Vec::new();
        for (log, ran) in logs {
            sources.push(LogSource {
                log,
                bin: Some(self.bin(*ran)?.as_ref()),
            });
        }
        let unknown = CarProfile::default();
        let taken = self.timing_taken(rev)?;
        Ok(f(&Input {
            xdf: &self.xdf,
            bin: self.bin(rev)?,
            sources: &sources,
            car: self.p.profile.as_ref().unwrap_or(&unknown),
            wish,
            approved: None,
            timing_taken: &taken,
        }))
    }

    /// The review of all logs, for changes on top of the current revision.
    pub fn review(&self) -> Result<Review> {
        let mut r = self.with_input(self.p.head, None, |_| true, review)?;
        for f in &mut r.findings {
            f.what = our_words(&f.what);
        }
        Ok(r)
    }

    /// What has to be settled about the logs before anything new: a danger that can't be read is not "no danger".
    pub fn unsettled(&self) -> Option<String> {
        let mut out = Vec::new();
        if !self.unread.is_empty() {
            let more = self.unread.len().saturating_sub(5);
            out.push(format!(
                "{}{}, so nobody knows what the log shows. Put it back, add the same file from its new place, or leave it out in the viewer",
                self.unread.iter().take(5).cloned().collect::<Vec<_>>().join(", "),
                if more > 0 { format!(" and {more} more") } else { String::new() }
            ));
        }
        let open: Vec<&str> = self.p.logs.iter().filter(|l| l.confirmed.is_none()).map(|l| l.log.id.as_str()).collect();
        if !open.is_empty() {
            let it = if open.len() == 1 { "it" } else { "them" };
            out.push(format!("nobody has said which revision {} ran on. Say it in the viewer, or leave {it} out there", short(open.into_iter())));
        }
        (!out.is_empty()).then(|| out.join("; "))
    }

    /// Does this only take load, duty or timing out, or put fuel in?
    fn only_careful(&self, parent: u32, edits: &[CellEdit]) -> Result<bool> {
        let made = apply(&self.xdf, self.bin(parent)?, edits)?;
        Ok(made.changes.iter().all(|c| {
            let title = self.xdf.find(&c.table).map(|t| t.title.as_str()).unwrap_or_default();
            match rules().iter().find(|r| r.tables.contains(&title)).map(|r| r.id) {
                Some("fuel") => c.new >= c.old,
                Some("timing" | "wgdc" | "load_target") => c.new <= c.old,
                _ => false,
            }
        }))
    }

    /// Why this revision can't be decided on before the logs are settled. Lowering load stays possible, and so does
    /// going back (where that adds something, [`Loaded::check`] names the logs as a limit).
    pub fn logs_first(&self, rev: u32) -> Result<Option<String>> {
        let q = &self.p.revision(rev)?.proposal;
        let free = q.kind == Kind::Rollback || (q.rule.as_deref() == Some("load_target") && self.only_careful(q.parent, &q.edits)?);
        Ok(if free { None } else { self.unsettled() })
    }

    /// The hard limits for a set of edits on top of `parent`, with everything known now.
    fn limits(&self, parent: u32, edits: &[CellEdit], kind: Kind) -> Result<Vec<Broken>> {
        let (mut all, findings) = self.with_input(parent, None, |_| true, |i| (check_limits(i, edits), review(i).findings))?;
        if let (Kind::Rollback, Some(what)) = (kind, self.unsettled()) {
            if !self.only_careful(parent, edits)? {
                all.push(Violation {
                    limit: "logs_first".into(),
                    table: String::new(),
                    title: String::new(),
                    row: None,
                    col: None,
                    value: None,
                    what: format!("it adds load, duty or timing or takes fuel out, and {what}"),
                });
            }
        }
        Ok(all.into_iter().map(|limit| Broken { key: key(&limit, &findings), limit }).collect())
    }

    /// The hard limits for a revision, with everything known now.
    pub fn check(&self, rev: u32) -> Result<Vec<Broken>> {
        let r = &self.p.revision(rev)?.proposal;
        // the stored bin must still be exactly what the stored edits give
        let made = apply(&self.xdf, self.bin(r.parent)?, &r.edits)?;
        if made.bin.bytes() != self.bin(rev)?.bytes() {
            return Err(Error::Damaged(format!("r{rev}: the stored bin is not what its edits give; it can't be used")));
        }
        self.limits(r.parent, &r.edits, r.kind)
    }

    /// The broken limits of a revision that no override covers.
    pub fn left(&self, rev: u32) -> Result<Vec<Broken>> {
        let mut all = self.check(rev)?;
        if let Some(o) = &self.p.revision(rev)?.over {
            all.retain(|b| !o.keys.contains(&b.key));
        }
        Ok(all)
    }

    /// Full-throttle pulls: the log's id with each.
    pub fn pulls(&self) -> Vec<(&UsedLog, Pull)> {
        self.logs
            .iter()
            .flat_map(|l| find_pulls(std::slice::from_ref(l.log.as_ref())).into_iter().map(move |p| (l, p)))
            .collect()
    }

    /// How the current revision turned out; `None` for the base or one that never ran.
    pub fn verdict(&self) -> Result<Option<Verdict>> {
        let head = self.p.head;
        if head == 0 || self.p.revision(head)?.not_driven {
            return Ok(None);
        }
        if let (false, Some(why)) = (self.unread.is_empty(), self.unsettled()) {
            return refuse(format!("r{head} can't be judged: {why}"));
        }
        // the last one before it that was driven
        let mut before = self.p.revision(head)?.proposal.parent;
        while before > 0 && self.p.revision(before)?.not_driven {
            before = self.p.revision(before)?.proposal.parent;
        }
        let v = self.with_input(before, None, |l| l.rev == Some(before), |b| {
            self.with_input(head, None, |l| l.rev == Some(head), |a| judge(b, a))
        })??;
        let mut v = v;
        for f in &mut v.new_stops {
            f.what = our_words(&f.what);
        }
        Ok(Some(v))
    }

    fn logs_on(&self, rev: u32) -> usize {
        self.logs.iter().filter(|l| l.rev == Some(rev)).count()
    }

    /// RULES.md 0.4: nothing new before the last change was judged. `Err` says what is missing, `Ok` carries remarks.
    fn gate(&self, rule: &str) -> Result<Vec<String>> {
        let head = self.p.head;
        let Some(v) = (if head > 0 && self.logs_on(head) == 0 && !self.p.revision(head)?.not_driven {
            return refuse(format!(
                "r{head} is approved but there is no confirmed log of it yet, so nobody knows how it did. Flash it, drive, add the logs and let the \
                 person confirm in the viewer that they ran on r{head} (or say there that it was never driven)"
            ));
        } else {
            self.verdict()?
        }) else {
            return Ok(Vec::new());
        };
        match v.result {
            Judgement::TooLittleData => refuse(format!("r{head} can't be judged yet, so nothing new is proposed: {}", v.what)),
            Judgement::Worse => refuse(format!(
                "r{head} made it worse ({}). First go back: propose_rollback to r{}",
                v.what,
                self.p.revision(head)?.proposal.parent
            )),
            Judgement::Unchanged => {
                let chain = self.p.chain(head);
                let same = |i: usize| chain.iter().rev().nth(i).is_some_and(|r| r.proposal.rule.as_deref() == Some(rule));
                if same(0) && same(1) {
                    return refuse(format!(
                        "the rule {rule} already ran twice and the last time changed nothing measurable ({}); a third step would not help. Look for \
                         what the logs don't explain",
                        v.what
                    ));
                }
                Ok(Vec::new())
            }
            Judgement::NotComparable => Ok(vec![format!(
                "the drives before and after r{head} are not comparable ({}); the person decides if that is good enough",
                v.what
            )]),
            Judgement::Better => Ok(Vec::new()),
        }
    }

    /// The tables that differ between a revision and its parent.
    pub fn changed_tables(&self, a: u32, b: u32) -> Result<(Diff, Vec<ChangedTable>)> {
        let (a, b) = (self.bin(a)?, self.bin(b)?);
        let d = diff(&self.xdf, a, b);
        let mut out = Vec::new();
        for t in &d.tables {
            let def = self.xdf.find(&t.id)?;
            out.push(ChangedTable {
                before: read_table(def, a)?,
                after: read_table(def, b)?,
                changed: t.cells.iter().map(|c| (c.row, c.col)).collect(),
            });
        }
        Ok((d, out))
    }

}

/// The sensible next step, from the journal alone.
pub fn next_step(p: &Project) -> Next {
    let you = |tool, what: String, for_person: String| Next { who: "you", tool: Some(tool), what, for_person };
    let person = |what: String| Next { who: "person", tool: Some("open_viewer"), for_person: what.clone(), what };
    let open: Vec<String> = p
        .revisions
        .iter()
        .filter(|r| r.state == State::Proposed)
        .map(|r| format!("r{}", r.proposal.rev))
        .collect();
    // only whether the file is there: reading them all takes too long for this
    let there = |l: &LogRef| Path::new(&l.path).is_file();
    let gone: Vec<&str> =
        p.logs.iter().filter(|l| matches!(l.confirmed, Some(Some(_))) && !there(&l.log)).map(|l| l.log.id.as_str()).collect();
    if !gone.is_empty() {
        let ids = short(gone.into_iter());
        return person(format!("{ids} can't be found any more: put the file back, have it added from its new place, or leave it out in the viewer."));
    }
    let open_logs = p.logs.iter().filter(|l| l.confirmed.is_none()).count();
    let logs_first = format!("Confirm in the viewer which revision {open_logs} log(s) ran on, or leave them out.");
    if !open.is_empty() {
        let look = format!("Look at {} in the viewer and approve or reject.", open.join(" and "));
        return person(if open_logs > 0 { format!("{logs_first} Then: {look}") } else { look });
    }
    if p.profile_suggested.is_some() {
        return person("Check the suggested car profile in the viewer and confirm it.".into());
    }
    if p.profile.is_none() {
        return you(
            "propose_car_profile",
            "Ask the person about the car (turbo, pumps, injectors, fuel, MAP sensor, engine internals, gearbox, map slot) and propose the profile. \
             Until it is confirmed every unknown counts as stock."
                .into(),
            "Say what your car is: tell Claude, or fill it in in the viewer. Until then every unknown counts as original.".into(),
        );
    }
    if let Some(why) = base::unfit(p) {
        return person(why);
    }
    let on_head = p.logs.iter().filter(|l| l.confirmed == Some(Some(p.head))).count();
    if open_logs > 0 {
        return person(logs_first);
    }
    let Ok(r) = p.revision(p.head) else {
        if on_head == 0 && base::is_base(p) {
            return Next {
                tool: Some("add_logs"),
                ..person(
                    "Flash the base bin with MHD first, then drive and log it, and have those logs added. Logs from before it was flashed don't count."
                        .into(),
                )
            };
        }
        if on_head == 0 {
            return you(
                "add_logs",
                "Add MHD logs of the bin the project started with.".into(),
                "Add logs of the bin that is in the car now: ask Claude, or run \u{201c}n54tune logs add\u{201d}.".into(),
            );
        }
        return you(
            "review_logs",
            "Review the logs, then run the first rule that has something to do.".into(),
            "Ask Claude to review the logs and to propose the first change.".into(),
        );
    };
    let head = p.head;
    if r.state == State::Approved {
        return person(format!("Export r{head} in the viewer, which also corrects the checksums or says that it can't, and flash it with your own tool."));
    }
    if r.not_driven {
        return you(
            "run_rule",
            format!("r{head} was never driven; run the first rule that has something to do."),
            "Ask Claude for the next change.".into(),
        );
    }
    if on_head == 0 {
        return Next {
            tool: Some("add_logs"),
            ..person(format!("Flash r{head}, drive and log it, then have the logs added."))
        };
    }
    you(
        "judge_last_revision",
        format!("Judge r{head} from its logs, then run the next rule."),
        format!("Ask Claude how r{head} did, and for the next change."),
    )
}

impl Service {
    /// On this store.
    pub fn new(store: Store) -> Service {
        Service {
            store,
            xdfs: Mutex::default(),
            logs: Mutex::default(),
        }
    }

    fn xdf(&self, p: &Project) -> Result<Arc<Xdf>> {
        let data = self.store.read_file(p, &p.xdf.sha256)?;
        let mut cache = self.xdfs.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(x) = cache.get(&p.xdf.sha256) {
            return Ok(x.clone());
        }
        let x = Arc::new(Xdf::parse(&data)?);
        cache.insert(p.xdf.sha256.clone(), x.clone());
        Ok(x)
    }

    fn log(&self, l: &LogRef) -> Result<Arc<Log>> {
        let data = read_capped(Path::new(&l.path), tune_logs::MAX_BYTES)
            .map_err(|_| Error::NotFound(format!("{} ({}) can't be read where it was", l.id, l.name)))?;
        if sha256(&data) != l.sha256 {
            return Err(Error::Damaged(format!("{} ({}) is not the file that was added any more", l.id, l.name)));
        }
        if let Some(log) = self.logs.lock().unwrap_or_else(PoisonError::into_inner).get(&l.sha256) {
            return Ok(log.clone());
        }
        let log = Arc::new(Log::parse(&l.name, &data)?);
        self.logs.lock().unwrap_or_else(PoisonError::into_inner).insert(l.sha256.clone(), log.clone());
        Ok(log)
    }

    /// Loads a project with its bins, without the logs.
    pub fn load_bins(&self, project: Option<&str>) -> Result<Loaded> {
        let p = self.store.find(project)?;
        let xdf = self.xdf(&p)?;
        let mut bins = BTreeMap::new();
        let mut by_sha: HashMap<String, Arc<Bin>> = HashMap::new();
        for rev in 0..=p.revisions.len() as u32 {
            let sha = p.bin_sha(rev)?;
            let bin = match by_sha.get(sha) {
                Some(b) => b.clone(),
                None => {
                    let b = Arc::new(Bin::from_bytes(self.store.read_file(&p, sha)?));
                    by_sha.insert(sha.into(), b.clone());
                    b
                }
            };
            bins.insert(rev, bin);
        }
        Ok(Loaded {
            p,
            xdf,
            bins,
            logs: Vec::new(),
            unread: Vec::new(),
            log_problems: Vec::new(),
        })
    }

    /// Loads a project with bins and logs.
    pub fn load(&self, project: Option<&str>) -> Result<Loaded> {
        let mut l = self.load_bins(project)?;
        for s in l.p.logs.iter().filter(|s| s.confirmed != Some(None)) {
            match self.log(&s.log) {
                Ok(log) => l.logs.push(UsedLog {
                    id: s.log.id.clone(),
                    log,
                    rev: s.confirmed.flatten(),
                }),
                // an undecided one stands in the way as undecided
                Err(e) if s.confirmed.is_some() => l.unread.push(e.to_string()),
                Err(_) => {}
            }
        }
        l.log_problems.extend(l.unsettled());
        l.log_problems.extend(left_out_note(&l.p));
        Ok(l)
    }

    /// Makes a project from an XDF and the bin that is in the car now. Returns it with remarks.
    pub fn create(&self, name: &str, xdf: &str, bin: &str) -> Result<(Project, Vec<String>)> {
        let (xdf_path, bin_path) = (user_path(xdf)?, user_path(bin)?);
        let (xdf_data, bin_data) = (read_input(&xdf_path)?, read_input(&bin_path)?);
        let x = Xdf::parse(&xdf_data)?;
        let b = Bin::from_bytes(bin_data);
        let mut notes = Vec::new();
        let titles: Vec<&str> = rules().iter().flat_map(|r| r.tables.iter().copied()).collect();
        let usable = titles.iter().filter(|t| x.find(t).is_ok_and(|d| read_table(d, &b).is_ok())).count();
        if usable == 0 {
            return refuse(
                "none of the tables the rules work on can be read with this XDF and bin; they don't belong together, or this is not an N54 XDF. \
                 Check both paths",
            );
        }
        if usable < titles.len() {
            notes.push(format!("only {usable} of the {} tables the rules write are in this XDF; some rules will refuse", titles.len()));
        }
        let ecu = ecu_id(b.bytes());
        if ecu.is_none() {
            notes.push("no ECU id found in the bin; logs can't be matched to it".into());
        }
        for id in self.store.ids()? {
            if self.store.load(&id).is_ok_and(|p| p.name == name.trim()) {
                notes.push(format!("{id} has the same name; from now on use the ids"));
            }
        }
        let p = self.store.create(
            name,
            (&file_name(&xdf_path), &xdf_data),
            (&file_name(&bin_path), b.bytes()),
            ecu,
        )?;
        Ok((p, notes))
    }

    /// Makes a project for a person who has only a log: its ECU id says which XDF and base bin to fetch.
    /// The log itself is not added, it ran on another bin. Returns the ECU id and where the base bin is, too.
    pub fn create_from_log(&self, name: &str, log: &str) -> Result<(Project, Vec<String>, String, PathBuf)> {
        let path = user_path(log)?;
        let data = read_capped(&path, tune_logs::MAX_BYTES)?;
        let Some(ecu) = Log::parse(&file_name(&path), &data)?.ecu else {
            return refuse("this log doesn't name the ECU software; take a CSV log recorded with MHD");
        };
        let f = base::files(&self.store.base_dir(), &ecu)?;
        let text = |p: &Path| p.to_string_lossy().into_owned();
        let (p, notes) = self.create(name, &text(&f.xdf), &text(&f.bin))?;
        Ok((p, notes, ecu, f.bin))
    }

    /// Adds log files, or all CSV files of a folder. `rev` is a suggestion of the revision they ran on.
    pub fn add_logs(&self, project: Option<&str>, paths: &[String], rev: Option<u32>, by: Actor) -> Result<Added> {
        let p = self.store.find(project)?;
        if let Some(r) = rev {
            if !p.was_approved(r) {
                p.revision(r)?;
                return refuse(format!("r{r} was never approved, so no log can come from it"));
            }
        }
        let mut files = Vec::new();
        for text in paths {
            let path = user_path(text)?;
            if path.is_dir() {
                let entries = std::fs::read_dir(&path).map_err(|e| Error::Io("can't read the folder".into(), e))?;
                let mut found: Vec<PathBuf> = entries
                    .filter_map(|e| Some(e.ok()?.path()))
                    .filter(|f| f.extension().is_some_and(|x| x.eq_ignore_ascii_case("csv")))
                    .collect();
                found.sort();
                files.extend(found);
            } else {
                files.push(path);
            }
        }
        if files.is_empty() {
            return refuse("no log given: name CSV files, or a folder that holds some");
        }
        if files.len() > 200 {
            return refuse(format!("{} files at once; add at most 200", files.len()));
        }
        let (mut lines, mut special) = (Vec::new(), Vec::new());
        let mut events = Vec::new();
        let mut known: HashMap<String, String> = p.logs.iter().map(|l| (l.log.sha256.clone(), l.log.id.clone())).collect();
        for path in files {
            let shown = scrub(&file_name(&path));
            let one = (|| -> Result<(String, Arc<Log>, String)> {
                let path = std::fs::canonicalize(&path).map_err(|e| Error::Io(format!("can't read {shown:?}"), e))?;
                let text = system::without_prefix(&path.to_string_lossy());
                if scrub(&text) != text {
                    return refuse(format!("the path of {shown:?} holds something like a VIN; rename the file or folder"));
                }
                let data = read_capped(&path, tune_logs::MAX_BYTES)?;
                let sha = sha256(&data);
                let log = Arc::new(Log::parse(&file_name(&path), &data)?);
                if log.rows() == 0 {
                    return refuse(format!("it has no usable row ({})", log.warnings.join("; ")));
                }
                Ok((sha, log, text))
            })();
            let (sha, log, path) = match one {
                Ok(x) => x,
                Err(e) => {
                    lines.push(format!("{shown:?}: not added: {e}"));
                    special.extend(lines.last().cloned());
                    continue;
                }
            };
            let suggestion = |id: &str, stamp: Option<&str>| {
                let (revision, by) = match rev {
                    Some(r) => (r, by),
                    None => (stamp_match(&p, stamp?)?, Actor::Program),
                };
                Some(Event::LogRevisionSuggested { log: id.into(), revision, by })
            };
            if let Some(id) = known.get(&sha) {
                let mut line = format!("{id} {shown:?}: already there");
                // not found for a file given twice in this call
                if let Ok(l) = p.log(id) {
                    if self.log(&l.log).is_err() {
                        events.push(Event::LogMoved { log: id.clone(), path, by });
                        line += "; its new place is noted";
                        special.push(line.clone());
                    }
                    if let (None, Some(e)) = (l.confirmed, suggestion(id, None)) {
                        events.push(e);
                        line += "; revision suggested";
                    }
                }
                lines.push(line);
                continue;
            }
            let id = format!("L{}", known.len() + 1);
            let seconds = log.time.last().zip(log.time.first()).map_or(0.0, |(b, a)| b - a);
            let mut line = format!("{id} {shown:?}: added, {seconds:.0} s, {} pull(s)", find_pulls(std::slice::from_ref(log.as_ref())).len());
            let ecu = ecu_of(&log);
            let useless = cant_count(&p, ecu.as_deref());
            events.push(Event::LogAdded {
                log: LogRef {
                    id: id.clone(),
                    path,
                    sha256: sha.clone(),
                    name: log.name.clone(),
                    ecu,
                    stamp: log.bin_name.clone(),
                    seconds,
                },
            });
            if let Some(why) = useless {
                line += &format!("; {why}");
                special.push(line.clone());
            } else if let Some(e) = suggestion(&id, log.bin_name.as_deref()) {
                if let Event::LogRevisionSuggested { revision, .. } = &e {
                    line += &format!("; probably r{revision}");
                }
                events.push(e);
            }
            self.logs.lock().unwrap_or_else(PoisonError::into_inner).insert(sha.clone(), log);
            known.insert(sha, id);
            lines.push(line);
        }
        let project = if events.is_empty() { p } else { self.store.append(&p, events)? };
        Ok(Added { project, lines, special })
    }

    fn clean_profile(mut profile: CarProfile) -> Result<CarProfile> {
        if profile.slot.is_some_and(|s| !(1..=4).contains(&s)) {
            return refuse("the map slot is 1 to 4, or empty to read it from the logs");
        }
        let date = |d: &Option<String>| match d {
            Some(d) if !is_past_day(d) => refuse(format!("a date must be a real day, not in the future, as YYYY-MM-DD (got {:?})", scrub(d))),
            _ => Ok(()),
        };
        date(&profile.changed_on)?;
        if profile.mods.len() > 40 {
            return refuse("at most 40 modifications");
        }
        for m in &mut profile.mods {
            date(&m.date)?;
            m.what = clean_text("a modification", m.what.trim(), 200)?;
        }
        Ok(profile)
    }

    /// Notes a suggestion of what the car is.
    pub fn suggest_profile(&self, project: Option<&str>, profile: CarProfile, by: Actor) -> Result<Project> {
        let p = self.store.find(project)?;
        let profile = Self::clean_profile(profile)?;
        self.store.append(&p, vec![Event::ProfileSuggested { profile, by }])
    }

    /// A person says what the car is.
    pub fn confirm_profile(&self, who: Person, project: &str, profile: CarProfile) -> Result<Project> {
        let p = self.store.find(Some(project))?;
        let profile = Self::clean_profile(profile)?;
        self.store.append(&p, vec![Event::ProfileConfirmed { profile, by: who.0 }])
    }

    /// A person says which revision logs ran on (`None`: leave it out). What is unusual about it comes back as a question
    /// first; `seen` holds the sentences the person has said yes to.
    pub fn confirm_logs(&self, who: Person, project: &str, logs: &[(String, Option<u32>)], seen: &[String]) -> Result<Told> {
        let l = self.load(Some(project))?;
        let mut now: Vec<(&str, Option<u32>)> = Vec::new();
        for (id, revision) in logs {
            let id = l.p.log(id)?.log.id.as_str();
            if now.iter().any(|(x, _)| *x == id) {
                return refuse(format!("{id} is named twice"));
            }
            if let Some(r) = revision {
                l.bin(*r)?;
            }
            now.push((id, *revision));
        }
        let showed = self.would_hide(&l, &now)?;
        let mut ask: Vec<String> = by_finding(showed.iter().flat_map(|(id, all)| all.iter().map(move |s| (*id, s.as_str()))));
        if !ask.is_empty() {
            ask.insert(0, "Some of the logs you leave out show something that blocks changes. Left out, it no longer does:".into());
        }
        ask.extend(oddities(&l.p, &now));
        if ask.iter().any(|a| !seen.contains(a)) {
            return Ok(Told::Ask(ask));
        }
        let events = now
            .iter()
            .map(|(id, revision)| Event::LogRevisionConfirmed {
                log: id.to_string(),
                revision: *revision,
                by: who.0,
                showed: match (revision, l.p.log(id)) {
                    (None, Ok(s)) if s.confirmed == Some(None) => s.showed.clone(),
                    (None, _) => showed.get(id).cloned().unwrap_or_default(),
                    _ => Vec::new(),
                },
            })
            .collect();
        Ok(Told::Done(Box::new(self.store.append(&l.p, events)?)))
    }

    /// For each log about to be left out: the findings that block something and go with it.
    fn would_hide<'a>(&self, l: &Loaded, now: &[(&'a str, Option<u32>)]) -> Result<BTreeMap<&'a str, Vec<String>>> {
        let mut out: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        let mut leaving: Vec<(&str, Arc<Log>, u32)> = Vec::new();
        for (id, _) in now.iter().filter(|(_, r)| r.is_none()) {
            let s = l.p.log(id)?;
            if s.confirmed == Some(None) {
                continue;
            }
            match self.log(&s.log) {
                Err(e) => {
                    let why = if matches!(e, Error::NotFound(_)) { "can't be read" } else { "is not the file that was added" };
                    out.insert(id, vec![format!("{why}: nobody knows what it shows")]);
                }
                Ok(_) if s.log.ecu.is_none() => {
                    out.insert(id, vec!["no ECU named: nothing in it was checked".into()]);
                }
                // of another ECU software: it says nothing about this bin
                Ok(_) if s.log.ecu != l.p.ecu => {}
                Ok(log) => {
                    let named = s.log.stamp.as_deref().and_then(|x| stamp_match(&l.p, x));
                    let ran = s.confirmed.flatten().or(s.suggested.map(|x| x.0)).or(named).unwrap_or(l.p.head);
                    leaving.push((id, log, ran));
                }
            }
        }
        let blocking = |logs: &[(&Log, u32)]| -> Result<Vec<Finding>> {
            let r = l.with_sources(l.p.head, None, logs, review)?;
            // what a log lacks is no danger that goes with it
            let lacks = ["wrong_ecu", "unknown_bin", "too_little_data", "missing_channel", "cannot_see_danger"];
            let ours = |f: &Finding| !f.blocks.is_empty() && !lacks.contains(&f.id.as_str());
            Ok(r.findings.into_iter().filter(ours).collect())
        };
        let text = |f: &Finding| format!("{}: {}", f.id, f.what);
        for (id, log, ran) in &leaving {
            let found: Vec<String> = blocking(&[(log, *ran)])?.iter().map(text).collect();
            if !found.is_empty() {
                out.insert(id, found);
            }
        }
        // what only shows in several logs together
        if !leaving.is_empty() {
            let stays: Vec<(&Log, u32)> = l
                .logs
                .iter()
                .filter(|u| !leaving.iter().any(|x| x.0 == u.id))
                .filter_map(|u| Some((u.log.as_ref(), now.iter().find(|(id, _)| *id == u.id).map_or(u.rev, |x| x.1)?)))
                .collect();
            let all: Vec<(&Log, u32)> = stays.iter().copied().chain(leaving.iter().map(|x| (x.1.as_ref(), x.2))).collect();
            let after = blocking(&stays)?;
            for f in blocking(&all)?.iter().filter(|f| !after.iter().any(|a| a.id == f.id)) {
                let in_it = |log: &Log| f.evidence.iter().any(|e| e.log == log.name);
                let known = format!("{}:", f.id);
                if out.values().flatten().any(|t| t.starts_with(&known)) {
                    continue; // said of the logs that show it on their own
                }
                let some = leaving.iter().any(|x| in_it(&x.1));
                for (id, ..) in leaving.iter().filter(|x| !some || in_it(&x.1)) {
                    out.entry(id).or_default().push(text(f));
                }
            }
        }
        Ok(out)
    }

    /// Runs a rule on the current revision and stores what it proposes.
    pub fn run_rule(&self, project: Option<&str>, rule: &str, wish: Option<Wish>, by: Actor) -> Result<Proposed> {
        let l = self.load(project)?;
        let Some(info) = rules().iter().find(|r| r.id == rule) else {
            return Err(tune_rules::RuleError::UnknownRule(clean_text("the rule name", rule, 60)?).into());
        };
        if info.id == "load_target" && wish.is_none() {
            return refuse("the rule load_target needs the person's wish: use set_load_target (or `n54tune run load_target --slot .. --peak-load ..`)");
        }
        if let Some(why) = base::unfit(&l.p) {
            return Ok(refused(why, Vec::new()));
        }
        let head = l.p.head;
        let mut out = l.with_input(head, wish, |_| true, |i| run(rule, i))??;
        out.summary = our_words(&out.summary);
        out.notes = out.notes.iter().map(|n| our_words(n)).collect();
        let lowers_only = info.id == "load_target" && !out.edits.is_empty() && l.only_careful(head, &out.edits)?;
        if let (false, Some(why)) = (lowers_only, l.unsettled()) {
            return Ok(refused(format!("first the logs: {why}"), Vec::new()));
        }
        if out.status == Status::Proposal && !lowers_only {
            // the last change comes first (RULES.md 0.4), then the rules in their order
            match l.gate(rule) {
                Ok(notes) => out.notes.extend(notes),
                Err(Error::Refused(why)) => return Ok(refused(why, out.notes)),
                Err(e) => return Err(e),
            }
            for earlier in rules().iter().filter(|r| r.order < info.order) {
                let o = l.with_input(head, None, |_| true, |i| run(earlier.id, i))??;
                if o.status == Status::Proposal {
                    return Ok(refused(
                        format!("one kind of change per revision, and the rule \"{}\" comes first and has something to change: {}", earlier.id, o.summary),
                        out.notes,
                    ));
                }
            }
        }
        out.notes.extend(l.log_problems.iter().cloned());
        if l.p.profile.is_none() {
            out.notes.push("no confirmed car profile: every unknown counted as stock".into());
        }
        if out.status != Status::Proposal {
            return Ok(Proposed {
                revision: None,
                existing: false,
                status: out.status,
                summary: out.summary,
                notes: out.notes,
                cells: 0,
                violations: Vec::new(),
            });
        }
        let violations = l.limits(head, &out.edits, Kind::Rule)?;
        if !violations.is_empty() {
            let mut r = refused(format!("the rule's own result breaks {} limit(s), so it was not proposed", violations.len()), out.notes);
            r.violations = plain(violations);
            return Ok(r);
        }
        self.propose(&l, Kind::Rule, Some(rule), wish, None, out, violations, by)
    }

    /// Proposes to go back to an approved earlier revision. With broken limits it is only stored when `accept_broken`
    /// (a person in a terminal) and can then only be approved with an override.
    pub fn rollback(&self, project: Option<&str>, to: u32, by: Actor, accept_broken: Option<Person>) -> Result<Proposed> {
        let l = self.load(project)?;
        let head = l.p.head;
        if to == head {
            return refuse(format!("r{to} is the current revision already"));
        }
        if !l.p.was_approved(to) {
            l.p.revision(to)?;
            return refuse(format!("r{to} was never approved, so there is nothing to go back to"));
        }
        let (d, tables) = l.changed_tables(head, to)?;
        let mut edits = Vec::new();
        for t in &tables {
            for &(row, col) in &t.changed {
                let value = t.after.cells.get(row).and_then(|r| r.get(col)).copied().unwrap_or(f64::NAN);
                edits.push(CellEdit {
                    table: t.after.id.clone(),
                    row,
                    col,
                    value,
                });
            }
        }
        if edits.is_empty() {
            return refuse(format!("r{to} and r{head} hold the same values"));
        }
        let made = apply(&l.xdf, l.bin(head)?, &edits)?;
        if !d.outside.is_empty() || made.bin.bytes() != l.bin(to)?.bytes() {
            return refuse(format!("the way back to r{to} can't be written as table changes; nothing was proposed"));
        }
        let violations = l.limits(head, &edits, Kind::Rollback)?;
        if !violations.is_empty() && accept_broken.is_none() {
            let mut r = refused(
                format!(
                    "going back to r{to} breaks {} limit(s), so it was not proposed. Only a person can do it anyway, in a terminal: n54tune rollback",
                    violations.len()
                ),
                Vec::new(),
            );
            r.violations = plain(violations);
            return Ok(r);
        }
        let out = Outcome {
            rule: "rollback".into(),
            status: Status::Proposal,
            summary: format!("Back from r{head} to the values of r{to}: {} cell(s).", edits.len()),
            edits,
            reasons: Vec::new(),
            notes: l.log_problems.clone(),
        };
        self.propose(&l, Kind::Rollback, None, None, Some(to), out, violations, by)
    }

    #[allow(clippy::too_many_arguments)]
    fn propose(
        &self,
        l: &Loaded,
        kind: Kind,
        rule: Option<&str>,
        wish: Option<Wish>,
        back_to: Option<u32>,
        out: Outcome,
        violations: Vec<Broken>,
        by: Actor,
    ) -> Result<Proposed> {
        let violations = plain(violations);
        let head = l.p.head;
        let made = apply(&l.xdf, l.bin(head)?, &out.edits)?;
        let cells = made.changes.iter().filter(|c| c.raw_old != c.raw_new).count();
        if cells == 0 {
            return Ok(Proposed {
                revision: None,
                existing: false,
                status: Status::NoChange,
                summary: "The new values are stored as the same numbers, so nothing would change.".into(),
                notes: out.notes,
                cells: 0,
                violations,
            });
        }
        let sha = sha256(made.bin.bytes());
        let same = |s: State| l.p.revisions.iter().find(|r| r.state == s && r.proposal.parent == head && r.proposal.bin == sha);
        let mut notes = out.notes;
        if let Some(r) = same(State::Proposed) {
            return Ok(Proposed {
                revision: Some(r.proposal.rev),
                existing: true,
                status: Status::Proposal,
                summary: format!("The same change already waits for a decision as r{}.", r.proposal.rev),
                notes,
                cells,
                violations,
            });
        }
        if let Some(r) = same(State::Rejected) {
            notes.push(format!("the person rejected exactly this change before, as r{}", r.proposal.rev));
        }
        self.store.put_file(&l.p, made.bin.bytes())?;
        let rev = l.p.revisions.len() as u32 + 1;
        let proposal = Proposal {
            rev,
            parent: head,
            kind,
            rule: rule.map(String::from),
            wish,
            back_to,
            summary: out.summary.clone(),
            edits: out.edits,
            reasons: to_json(&out.reasons)?,
            notes: notes.clone(),
            findings: to_json(&l.review()?.findings)?,
            violations: to_json(&violations)?,
            logs: l.logs.iter().filter(|l| l.rev.is_some()).map(|l| l.id.clone()).collect(),
            profile: l.p.profile.clone(),
            bin: sha,
            by,
        };
        self.store.append(&l.p, vec![Event::Proposed(Box::new(proposal))])?;
        Ok(Proposed {
            revision: Some(rev),
            existing: false,
            status: Status::Proposal,
            summary: out.summary,
            notes,
            cells,
            violations,
        })
    }

    /// Fails unless every broken limit is one the person switched off.
    fn cleared(left: &[Broken], over: Option<&Override>) -> Result<()> {
        let left: Vec<&Broken> = left.iter().filter(|b| !over.is_some_and(|o| o.keys.contains(&b.key))).collect();
        if left.is_empty() {
            return Ok(());
        }
        let lines = grouped(left.iter().map(|b| b.limit.what.as_str()), 5);
        refuse(format!("not possible, it breaks {} limit(s): {}", left.len(), lines.join("; ")))
    }

    /// The record of the limits a person is about to switch off.
    pub fn override_of(broken: &[Broken]) -> Option<Override> {
        (!broken.is_empty()).then(|| Override {
            keys: broken.iter().map(|b| b.key.clone()).collect(),
            what: broken.iter().map(|b| b.limit.what.clone()).collect(),
        })
    }

    /// A person approves a proposal. `bin` is the hash of what they looked at.
    pub fn approve(&self, who: Person, project: &str, rev: u32, bin: &str, over: Option<Override>) -> Result<Project> {
        let l = self.load(Some(project))?;
        let r = l.p.revision(rev)?;
        if r.state != State::Proposed {
            return refuse(format!("r{rev} is {}, it can't be approved", r.state.word()));
        }
        if r.proposal.bin != bin {
            return refuse(format!("r{rev} is not what was shown; look at it again"));
        }
        if let Some(why) = l.logs_first(rev)? {
            return refuse(format!("not approved, first the logs: {why}"));
        }
        Self::cleared(&l.left(rev)?, over.as_ref())?;
        self.store.append(&l.p, vec![Event::Approved { rev, by: who.0, over }])
    }

    /// A person turns a proposal down.
    pub fn reject(&self, who: Person, project: &str, rev: u32, note: &str) -> Result<Project> {
        let p = self.store.find(Some(project))?;
        let note = clean_text("the reason", note.trim(), 1000)?;
        self.store.append(&p, vec![Event::Rejected { rev, by: who.0, note }])
    }

    /// A person says a revision never ran in the car.
    pub fn not_driven(&self, who: Person, project: &str, rev: u32) -> Result<Project> {
        let p = self.store.find(Some(project))?;
        if rev != p.head {
            return refuse(format!("only the current revision r{} can be marked so", p.head));
        }
        self.store.append(&p, vec![Event::NotDriven { rev, by: who.0 }])
    }

    /// The file name offered for an export.
    pub fn export_name(p: &Project, rev: u32) -> String {
        format!("{}_{}_r{rev}.bin", p.ecu.as_deref().unwrap_or("N54"), p.id)
    }

    /// Writes the current approved revision as a new file, with its checksums corrected where that is possible.
    pub fn export(
        &self,
        who: Person,
        project: &str,
        rev: u32,
        folder: &str,
        name: Option<&str>,
        over: Option<Override>,
    ) -> Result<(PathBuf, Checksums)> {
        let l = self.load(Some(project))?;
        if rev == 0 {
            return refuse("r0 is the bin you gave; there is nothing to export");
        }
        let r = l.p.revision(rev)?;
        if !matches!(r.state, State::Approved | State::Exported) {
            return refuse(format!("r{rev} is {}; only an approved revision can be exported", r.state.word()));
        }
        if rev != l.p.head {
            return refuse(format!("r{} came after r{rev}. To go back, propose a rollback to r{rev} and approve it", l.p.head));
        }
        if let Some(why) = l.logs_first(rev)? {
            return refuse(format!("not exported, first the logs: {why}"));
        }
        Self::cleared(&l.left(rev)?, over.as_ref())?;
        let folder = user_path(folder)?;
        if !folder.is_dir() {
            return refuse(format!("{} is not a folder", scrub(&folder.display().to_string())));
        }
        let mut name = match name.map(str::trim).filter(|n| !n.is_empty()) {
            Some(n) => clean_text("the file name", n, 200)?,
            None => Self::export_name(&l.p, rev),
        };
        if !name.to_ascii_lowercase().ends_with(".bin") {
            name.push_str(".bin");
        }
        if let Some(why) = system::bad_file_name(&name) {
            return refuse(why);
        }
        let path = folder.join(&name);
        let (bin, checksums) = l.for_export(rev)?;
        write_new(&bin, &path)?;
        self.store
            .append(&l.p, vec![Event::Exported { rev, name, by: who.0, over }])
            .map_err(|e| Error::Refused(format!("{} was written, but the project could not note it: {e}", path.display())))?;
        Ok((path, checksums))
    }
}

fn plain(all: Vec<Broken>) -> Vec<Violation> {
    all.into_iter().map(|b| b.limit).collect()
}

fn refused(summary: String, notes: Vec<String>) -> Proposed {
    Proposed {
        revision: None,
        existing: false,
        status: Status::Refused,
        summary,
        notes,
        cells: 0,
        violations: Vec::new(),
    }
}

/// Each sentence once, with how often it was said; at most `max` lines.
pub fn grouped<'a>(lines: impl Iterator<Item = &'a str>, max: usize) -> Vec<String> {
    let mut seen: Vec<(&str, usize)> = Vec::new();
    for l in lines {
        match seen.iter_mut().find(|(s, _)| *s == l) {
            Some((_, n)) => *n += 1,
            None => seen.push((l, 1)),
        }
    }
    let more = seen.len().saturating_sub(max);
    let mut out: Vec<String> = seen
        .into_iter()
        .take(max)
        .map(|(l, n)| if n > 1 { format!("{l} ({n} times)") } else { l.to_string() })
        .collect();
    if more > 0 {
        out.push(format!("and {more} more"));
    }
    out
}

/// A revision as JSON for the viewer and the CLI.
pub fn revision_json(p: &Project, rev: u32) -> Result<Value> {
    let r = p.revision(rev)?;
    let q = &r.proposal;
    let info = q.rule.as_deref().and_then(|id| rules().iter().find(|i| i.id == id));
    Ok(json!({
        "about": info.map(|i| i.changes),
        "rev": rev, "parent": q.parent, "kind": q.kind, "rule": q.rule, "wish": q.wish, "back_to": q.back_to,
        "title": info.map_or("Back to an earlier revision", |i| i.title),
        "summary": q.summary, "notes": q.notes, "state": r.state, "time": r.time, "by": q.by, "logs": q.logs,
        "cells": q.edits.len(), "decided": r.decided.as_ref().map(|(by, t)| json!({"by": by, "time": t})), "note": r.note,
        "override": r.over, "exports": r.exports, "not_driven": r.not_driven, "bin": q.bin, "current": p.head == rev,
    }))
}
