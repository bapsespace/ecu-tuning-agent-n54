//! Runs one rule (or `review`) on files and prints the result as JSON, for `tools/rules_compare.py`:
//! `outcomes RULE XDF BIN SLOT LOG=BIN...`. The car is a fully known, modified car. Reads only.

use std::error::Error;
use std::path::Path;
use tune_core::{Bin, Xdf};
use tune_logs::Log;
use tune_rules::*;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [rule, xdf, bin, slot, logs @ ..] = args.as_slice() else {
        return Err("usage: outcomes RULE XDF BIN SLOT LOG=BIN...".into());
    };
    let (xdf, bin) = (Xdf::load(Path::new(xdf))?, Bin::load(Path::new(bin))?);
    let mut loaded = Vec::new();
    for pair in logs {
        let (log, ran_on) = pair.rsplit_once('=').ok_or("a log is given as LOG=BIN")?;
        loaded.push((Log::load(Path::new(log))?, Bin::load(Path::new(ran_on))?));
    }
    let sources: Vec<LogSource> = loaded
        .iter()
        .map(|(log, bin)| LogSource { log, bin: Some(bin) })
        .collect();
    let car = CarProfile {
        turbo: Turbo::T17,
        lpfp: Part::Upgraded,
        map_sensor: MapSensor::Bar35,
        bottom_end: BottomEnd::Built,
        gearbox: Gearbox::Manual,
        slot: Some(slot.parse()?),
        cats: Cats::Yes,
        ..CarProfile::default()
    };
    let input = Input {
        xdf: &xdf,
        bin: &bin,
        sources: &sources,
        car: &car,
        wish: None,
        approved: None,
        timing_taken: &[],
    };
    if rule == "review" {
        println!("{}", serde_json::to_string(&review(&input))?);
    } else {
        println!("{}", serde_json::to_string(&run(rule, &input)?)?);
    }
    Ok(())
}
