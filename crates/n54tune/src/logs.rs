//! Which revision a log ran on: the names in the logs, grouped, and what is unusual about an answer.

use serde::Serialize;
use tune_logs::Log;

use crate::store::Project;

/// Logs nobody has decided about that name the same bin.
#[derive(Debug, Clone, Serialize)]
pub struct Group {
    /// The bin's name as the first of them has it.
    pub stamp: Option<String>,
    /// ECU software id.
    pub ecu: Option<String>,
    /// Their ids.
    pub logs: Vec<String>,
    /// The ids in short: `L2-L10`.
    pub ids: String,
    /// Driving time.
    pub seconds: f64,
    /// The one revision whose bin has this name.
    pub hint: Option<u32>,
    /// Why they can't count, whatever revision they ran on.
    pub cant_count: Option<String>,
}

/// MHD cuts names short and sometimes drops the spaces: compare letters and digits only.
fn stamp_key(name: &str) -> String {
    let name = name.to_ascii_lowercase();
    let name = name.strip_suffix(".bin").unwrap_or(&name);
    name.chars().filter(char::is_ascii_alphanumeric).collect()
}

/// The same name, or one cut short.
fn alike(a: &str, b: &str) -> bool {
    let (a, b) = (stamp_key(a), stamp_key(b));
    a == b || (a.len().min(b.len()) >= 8 && (a.starts_with(&b) || b.starts_with(&a)))
}

/// The one revision whose bin has this name.
pub fn stamp_match(p: &Project, stamp: &str) -> Option<u32> {
    if stamp_key(stamp).len() < 8 {
        return None;
    }
    let named = |r: &crate::store::Revision| r.exports.iter().any(|(name, _)| alike(name, stamp));
    let base = alike(&p.base.name, stamp).then_some(0);
    let mut hits = base.into_iter().chain(p.revisions.iter().filter(|r| named(r)).map(|r| r.proposal.rev));
    match (hits.next(), hits.next()) {
        (Some(one), None) => Some(one),
        _ => None,
    }
}

/// The ECU a log is from. An N54Logger file names the A2L it was made with (`4CC3KM0S`): its last four letters.
pub fn ecu_of(log: &Log) -> Option<String> {
    log.ecu.clone().or_else(|| {
        let id = log.calid.as_deref()?;
        Some(format!("I{}", id.get(id.len().checked_sub(4)?..)?))
    })
}

/// Why a log of this ECU can't count in this project.
pub fn cant_count(p: &Project, ecu: Option<&str>) -> Option<String> {
    match (ecu, p.ecu.as_deref()) {
        (_, None) => Some("this project's bin has no ECU id, so no log can count".into()),
        (None, _) => Some("names no ECU, so it can't count: leave it out in the viewer".into()),
        (Some(a), Some(b)) if a != b => Some(format!("ECU {a:?} is not the bin's {b:?}, so it can't count: leave it out in the viewer")),
        _ => None,
    }
}

/// The undecided logs by the bin they name.
pub fn undecided(p: &Project) -> Vec<Group> {
    let mut out: Vec<Group> = Vec::new();
    for l in p.logs.iter().filter(|l| l.confirmed.is_none()).map(|l| &l.log) {
        let same = |g: &&mut Group| {
            g.ecu == l.ecu
                && match (&g.stamp, &l.stamp) {
                    (Some(a), Some(b)) => alike(a, b),
                    (a, b) => a.is_none() && b.is_none(),
                }
        };
        if let Some(g) = out.iter_mut().find(same) {
            g.logs.push(l.id.clone());
            g.seconds += l.seconds;
            continue;
        }
        out.push(Group {
            stamp: l.stamp.clone(),
            ecu: l.ecu.clone(),
            logs: vec![l.id.clone()],
            ids: String::new(),
            seconds: l.seconds,
            hint: l.stamp.as_deref().and_then(|s| stamp_match(p, s)),
            cant_count: cant_count(p, l.ecu.as_deref()),
        });
    }
    for g in &mut out {
        g.ids = short(g.logs.iter().map(String::as_str));
    }
    out
}

impl Group {
    /// One line for a terminal or the model.
    pub fn line(&self) -> String {
        let name = self.stamp.as_ref().map_or("no bin name".into(), |s| format!("{s:?}"));
        let hint = match (&self.cant_count, self.hint) {
            (Some(why), _) => format!("; {why}"),
            (None, Some(r)) => format!("; the name of r{r}'s bin"),
            _ => String::new(),
        };
        format!("{} ({}): {name}{hint}", self.ids, self.logs.len())
    }
}

/// `L2-L10 L12` for ids in the order they were added.
pub fn short<'a>(ids: impl Iterator<Item = &'a str>) -> String {
    let mut runs: Vec<(&str, &str, u32, u32)> = Vec::new(); // first, last, its number, how many
    for id in ids {
        let n = id.trim_start_matches('L').parse().unwrap_or(0);
        match runs.last_mut() {
            Some((_, last, at, count)) if n > 0 && n == *at + 1 => (*last, *at, *count) = (id, n, *count + 1),
            _ => runs.push((id, id, n, 1)),
        }
    }
    let text = |(a, b, _, n): &(&str, &str, u32, u32)| match n {
        1 => (*a).to_string(),
        2 => format!("{a} {b}"),
        _ => format!("{a}-{b}"),
    };
    runs.iter().map(text).collect::<Vec<_>>().join(" ")
}

/// What the logs a person left out had shown: `rail_collapse: L2 L5-L9`.
pub fn left_out(p: &Project) -> Vec<String> {
    findings_gone(p).into_iter().map(|(name, ids)| format!("{name}: {}", short(ids.into_iter()))).collect()
}

/// The same in one sentence, for the notes and the model.
pub fn left_out_note(p: &Project) -> Option<String> {
    let all: Vec<String> = findings_gone(p)
        .into_iter()
        .map(|(name, ids)| match ids.len() {
            n if n > 5 => format!("{name} ({n} logs)"),
            _ => format!("{name} ({})", short(ids.into_iter())),
        })
        .collect();
    (!all.is_empty()).then(|| format!("logs that a person left out show something that would block changes: {}", all.join(", ")))
}

fn findings_gone(p: &Project) -> Vec<(&str, Vec<&str>)> {
    let mut out: Vec<(&str, Vec<&str>)> = Vec::new();
    for l in p.logs.iter().filter(|l| l.confirmed == Some(None)) {
        for name in l.showed.iter().filter_map(|s| s.split(':').next()) {
            match out.iter_mut().find(|(n, _)| *n == name) {
                Some((_, ids)) => ids.push(&l.log.id),
                None => out.push((name, vec![&l.log.id])),
            }
        }
    }
    out
}

/// `(log, "finding: what")` pairs as one line per finding.
pub fn by_finding<'a>(all: impl Iterator<Item = (&'a str, &'a str)>) -> Vec<String> {
    let name = |s: &'a str| s.split(':').next().unwrap_or(s);
    let mut groups: Vec<(&str, Vec<&str>, bool)> = Vec::new();
    for (id, text) in all {
        match groups.iter_mut().find(|(t, ..)| name(t) == name(text)) {
            Some((first, ids, differ)) => {
                *differ |= *first != text;
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            None => groups.push((text, vec![id], false)),
        }
    }
    let line = |(text, mut ids, differ): (&str, Vec<&str>, bool)| {
        let example = if differ { format!(" (so in {}, much the same in the others)", ids[0]) } else { String::new() };
        ids.sort_by_key(|id| (id.len(), *id));
        format!("{}: {text}{example}", short(ids.into_iter()))
    };
    groups.into_iter().map(line).collect()
}

/// What is odd about putting these logs on these revisions; `now` is only what changes.
pub fn oddities(p: &Project, now: &[(&str, Option<u32>)]) -> Vec<String> {
    let mut out = Vec::new();
    let after = |id: &str, was: Option<Option<u32>>| now.iter().find(|(x, _)| *x == id).map_or(was.flatten(), |(_, r)| *r);
    let mut revs: Vec<u32> = now.iter().filter_map(|(_, r)| *r).collect();
    revs.sort_unstable();
    revs.dedup();
    for rev in revs {
        let mut names: Vec<&str> = Vec::new();
        let mut elsewhere: Vec<(u32, &str)> = Vec::new();
        for l in p.logs.iter().filter(|l| after(&l.log.id, l.confirmed) == Some(rev)) {
            let Some(stamp) = l.log.stamp.as_deref() else { continue };
            if !names.iter().any(|n| alike(n, stamp)) {
                names.push(stamp);
            }
            match stamp_match(p, stamp) {
                Some(r) if r != rev && now.iter().any(|(id, _)| *id == l.log.id) => elsewhere.push((r, &l.log.id)),
                _ => {}
            }
        }
        if names.len() > 1 {
            let names: Vec<String> = names.iter().map(|n| format!("{n:?}")).collect();
            out.push(format!(
                "r{rev} would get logs that name {} different bins: {}. That is only right if it was the same bin under other names.",
                names.len(),
                names.join(", ")
            ));
        }
        elsewhere.sort_unstable();
        for same in elsewhere.chunk_by(|a, b| a.0 == b.0) {
            let ids = short(same.iter().map(|x| x.1));
            out.push(format!("{ids}: the bin named in the log is r{}'s, not r{rev}'s.", same[0].0));
        }
        if p.revision(rev).is_ok_and(|r| r.not_driven) {
            out.push(format!("r{rev} was marked as never driven. A log of it takes that back."));
        }
    }
    out
}
