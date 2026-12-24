//! What every rule needs first (usable logs, the driven map, the review) and how it answers.

use tune_core::{apply, CellEdit};

use crate::data::{self, Frame};
use crate::types::*;

pub(crate) struct Context<'a, 'b> {
    pub input: &'b Input<'a>,
    pub rule: &'static RuleInfo,
    pub frames: Vec<Frame<'a>>,
    pub review: Review,
    pub notes: Vec<String>,
}

impl<'a, 'b> Context<'a, 'b> {
    pub fn new(input: &'b Input<'a>, rule: &'static RuleInfo) -> Self {
        let (frames, uses) = data::frames(input);
        let review = crate::review::of(input, &frames, uses);
        let notes = review
            .logs
            .iter()
            .filter(|l| !l.used)
            .map(|l| format!("{} is left out: {}", l.log, l.why))
            .collect();
        Context {
            input,
            rule,
            frames,
            review,
            notes,
        }
    }

    /// Reasons that hold whatever the logs say.
    pub fn gate(&self, petrol_only: bool) -> Result<(), String> {
        if self.input.approved.is_some_and(|a| a.bytes() != self.input.bin.bytes()) {
            return Err(
                "this bin is not the last approved revision: approve or drop the open change first (one change at a time)"
                    .into(),
            );
        }
        if petrol_only && matches!(self.input.car.fuel, Fuel::EthanolBlend | Fuel::Other) {
            return Err("the numbers of this rule hold for petrol only".into());
        }
        Ok(())
    }

    /// The findings against something, in one sentence.
    pub fn stopped_by(&self, what: Block) -> Option<String> {
        let found = self.review.blocking(what);
        let list: Vec<String> = found.iter().map(|f| format!("{} ({})", f.id, f.what)).collect();
        (!list.is_empty()).then(|| format!("blocked by {}", list.join("; ")))
    }

    /// The map this rule works on, from 0.
    pub fn slot(&self) -> Result<usize, String> {
        data::slot(self.input, &self.frames)
    }

    /// Keeps the logs that ran on the same tables (byte for byte) and have the channels; notes the others.
    /// `equal` gets the log and a map (from 0): it must hold for every map the log may have been driven in.
    pub fn pool(&mut self, equal: impl Fn(&Frame, usize) -> bool) {
        let mut kept = Vec::new();
        for f in std::mem::take(&mut self.frames) {
            let missing = f.missing(self.rule.channels);
            if !f.in_every_map(|s| equal(&f, s)) {
                self.notes.push(match f.slot {
                    Some(s) => format!(
                        "{} is not used: it ran on other values of these tables (map {s})",
                        f.name
                    ),
                    None => format!(
                        "{} is not used: it does not show which map it was driven in, and these tables differ between them",
                        f.name
                    ),
                });
            } else if !missing.is_empty() {
                self.notes
                    .push(format!("{} is not used: it has no {}", f.name, missing.join(", ")));
            } else {
                kept.push(f);
            }
        }
        self.frames = kept;
    }

    fn outcome(&mut self, status: Status, summary: String) -> Outcome {
        Outcome {
            rule: self.rule.id.into(),
            status,
            summary,
            edits: Vec::new(),
            reasons: Vec::new(),
            notes: std::mem::take(&mut self.notes),
        }
    }

    pub fn refuse(&mut self, why: String) -> Outcome {
        self.outcome(Status::Refused, why)
    }

    /// Refuses, but still shows what the data asked for.
    pub fn hold(&mut self, why: String, mut reasons: Vec<CellReason>) -> Outcome {
        reasons.retain(|r| !r.mirrored);
        for r in &mut reasons {
            r.new = r.old;
            r.limited_by = Some("the rule is blocked".into());
        }
        let mut out = self.outcome(Status::Refused, why);
        out.reasons = reasons;
        out
    }

    /// The value nearest to `new`, on the way from `old`, that is allowed after rounding to storage;
    /// `old` when there is none.
    pub fn storable(&self, cell: (&str, usize, usize), old: f64, new: f64, allowed: impl Fn(f64) -> bool) -> f64 {
        for shrink in 0..=20 {
            let edit = CellEdit {
                table: cell.0.into(),
                row: cell.1,
                col: cell.2,
                value: old + (new - old) * (1.0 - f64::from(shrink) * 0.0005),
            };
            let stored = apply(self.input.xdf, self.input.bin, std::slice::from_ref(&edit))
                .ok()
                .and_then(|a| a.changes.first().map(|c| c.new));
            if let Some(v) = stored.filter(|v| allowed(*v)) {
                return v;
            }
        }
        old
    }

    /// Turns the reasons into edits. `new` becomes the stored value; an edit that stores what is already
    /// there is not one.
    pub fn answer(&mut self, mut reasons: Vec<CellReason>, nothing: &str) -> Outcome {
        let input = self.input;
        let mut edits = Vec::new();
        for r in reasons.iter_mut().filter(|r| r.new != r.old) {
            let edit = CellEdit {
                table: r.table.clone(),
                row: r.row,
                col: r.col,
                value: r.new,
            };
            match apply(input.xdf, input.bin, std::slice::from_ref(&edit)) {
                Ok(done) => match done.changes.first() {
                    Some(c) if c.raw_new != c.raw_old => {
                        r.new = c.new;
                        edits.push(CellEdit { value: c.new, ..edit });
                    }
                    _ => {
                        r.new = r.old;
                        r.limited_by.get_or_insert("smaller than one storage step".into());
                    }
                },
                Err(why) => return self.refuse(why.to_string()),
            }
        }
        // the changes first, each group in table order
        reasons.sort_by_key(|r| r.new == r.old);
        let mut out = if edits.is_empty() {
            self.outcome(Status::NoChange, nothing.into())
        } else {
            let own = reasons.iter().filter(|r| r.new != r.old && !r.mirrored).count();
            let copies = edits.len() - own;
            let mut summary = format!("{own} cells change");
            if copies > 0 {
                summary += &format!(", and {copies} in maps that hold the same values");
            }
            self.outcome(Status::Proposal, summary)
        };
        out.edits = edits;
        out.reasons = reasons;
        out
    }
}
