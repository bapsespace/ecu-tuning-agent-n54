//! The tuning rules, the hard limits and the review of logs: pure functions, no files, no clock.
//! What each does and where its numbers come from: `docs/RULES.md`.
#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod context;
mod data;
mod fuel;
mod judge;
mod limits;
mod load_target;
mod refit;
mod review;
mod tables;
mod timing;
mod types;
mod wgdc;

pub use types::*;

use tune_core::CellEdit;

static RULES: [RuleInfo; 4] = [
    RuleInfo {
        id: "timing",
        title: "Knock: take timing out",
        changes: "Takes 1 to 2 degrees out of the cells where knock retard repeats. Never adds timing.",
        tables: &["Timing (Main)", "Timing (Map 2)", "Timing (Map 3)", "Timing (Map 4)"],
        channels: &[
            "rpm",
            "load_actual",
            "accel_ped_pos",
            "cyl1_timing_cor",
            "cyl2_timing_cor",
            "cyl3_timing_cor",
            "cyl4_timing_cor",
            "cyl5_timing_cor",
            "cyl6_timing_cor",
        ],
        order: 1,
    },
    RuleInfo {
        id: "fuel",
        title: "Fuel correction from the fuel trims",
        changes: "Moves Fuel Scalar so that the short-term fuel trims go toward zero.",
        tables: &[
            "Fuel Scalar",
            "Fuel Scalar (Map 2)",
            "Fuel Scalar (Map 3)",
            "Fuel Scalar (Map 4)",
        ],
        channels: &[
            "rpm",
            "load_actual",
            "stft_b1",
            "stft_b2",
            "lambda_b1",
            "lambda_b2",
            "rail_pressure",
            "accel_ped_pos",
        ],
        order: 2,
    },
    RuleInfo {
        id: "wgdc",
        title: "Wastegate base duty",
        changes: "Fits WGDC (Base) to the duty that held the boost target in steady driving.",
        tables: &["WGDC (Base)"],
        channels: &[
            "rpm",
            "boost",
            "boost_target",
            "accel_ped_pos",
            "throttle",
            "wgdc_after_pid",
            "wgdc_base",
            "maf_req_wgdc",
        ],
        order: 3,
    },
    RuleInfo {
        id: "load_target",
        title: "Load target (the person's wish)",
        changes: "Scales one map's load target to the peak the person asks for, inside the limits.",
        tables: &[
            "Load Target per Gear",
            "Load Target per Gear (Map 2)",
            "Load Target per Gear (Map 3)",
            "Load Target per Gear (Map 4)",
        ],
        channels: &[
            "rpm",
            "load_actual",
            "load_req",
            "boost",
            "boost_target",
            "accel_ped_pos",
            "rail_pressure",
        ],
        order: 4,
    },
];

/// The rules, in the order in which they are applied.
pub fn rules() -> &'static [RuleInfo] {
    &RULES
}

/// Looks at the logs. No edits.
pub fn review(input: &Input) -> Review {
    review::review(input)
}

/// Runs one rule.
pub fn run(rule_id: &str, input: &Input) -> Result<Outcome> {
    let rule = RULES
        .iter()
        .find(|r| r.id == rule_id)
        .ok_or_else(|| RuleError::UnknownRule(rule_id.into()))?;
    let mut ctx = context::Context::new(input, rule);
    Ok(match rule.id {
        "timing" => timing::run(&mut ctx),
        "fuel" => fuel::run(&mut ctx),
        "wgdc" => wgdc::run(&mut ctx),
        _ => load_target::run(&mut ctx),
    })
}

/// The hard limits, checked on the values as they would be stored. Empty = allowed.
pub fn check_limits(input: &Input, edits: &[CellEdit]) -> Vec<Violation> {
    limits::check_limits(input, edits)
}

/// How the change from `before.bin` to `after.bin` turned out, from the logs of each.
pub fn judge(before: &Input, after: &Input) -> Verdict {
    judge::judge(before, after)
}
