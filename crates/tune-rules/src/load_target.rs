//! Rule 5 (RULES.md section 5): the person's wish for more or less load.

use crate::context::Context;
use crate::data::median;
use crate::review::load_limit;
use crate::tables;
use crate::types::*;

const LOWEST: f64 = 100.0;
const STEP_UP: f64 = 2.0;
/// Highest load ever logged plus the raise may not exceed this: above it the rail collapses.
const HIGHEST_PEAK: f64 = 198.0;
const MIN_PULLS: usize = 3;

pub(crate) fn run(ctx: &mut Context) -> Outcome {
    match propose(ctx) {
        Ok(o) => o,
        Err(why) => ctx.refuse(why),
    }
}

/// The load the ECU asked for when it aimed at this boost near 5000 rpm, from the logs.
fn load_for(ctx: &mut Context, psi: f64) -> Result<f64, String> {
    let (mut loads, mut ambient) = (Vec::new(), Vec::new());
    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
    for f in &ctx.frames {
        let (Some(rpm), Some(pedal), Some(request), Some(target)) = (
            f.get("rpm"),
            f.get("accel_ped_pos"),
            f.get("load_req"),
            f.get("boost_target"),
        ) else {
            continue;
        };
        for i in 0..f.t.len() {
            if pedal[i] < 95.0 || (rpm[i] - 5000.0).abs() > 250.0 || request[i].is_nan() || target[i].is_nan() {
                continue;
            }
            if pedal[i].is_nan() || rpm[i].is_nan() {
                continue;
            }
            low = low.min(target[i]);
            high = high.max(target[i]);
            if (target[i] - psi).abs() <= 0.5 {
                loads.push(request[i]);
                ambient.extend(f.get("amb_pressure").map(|a| a[i]));
            }
        }
    }
    let inside = (low..=high).contains(&psi);
    match median(loads.clone()).filter(|_| inside && loads.len() >= 5) {
        Some(load) => {
            let air = median(ambient).map_or(String::new(), |a| format!(" at {a:.1} psi ambient pressure"));
            ctx.notes.push(format!(
                "{psi} psi near 5000 rpm was load {load:.0} in your logs{air}; on another day it differs"
            ));
            // whole points, never more than was measured
            Ok(load.floor())
        }
        None => Err(format!(
            "the logs do not show which load gives {psi} psi (full throttle near 5000 rpm); say the load instead"
        )),
    }
}

fn propose(ctx: &mut Context) -> Result<Outcome, String> {
    ctx.gate(false)?;
    let input = ctx.input;
    let wish = input.wish.ok_or("say which map and which peak load you want")?;
    let slot = tables::slot_index(wish.slot).ok_or("the map slot is 1 to 4")?;
    let table = tables::load_target(input.xdf, input.bin, slot)?;
    let peak = table.cells.iter().flatten().copied().fold(f64::MIN, f64::max);
    let asked = match (wish.peak_load, wish.boost_psi) {
        (Some(l), None) => l,
        (None, Some(p)) => load_for(ctx, p)?,
        _ => return Err("give either a peak load or a boost pressure, not both".into()),
    };
    if !asked.is_finite() || asked < LOWEST || peak <= 0.0 {
        return Err(format!("the peak load must be {LOWEST} or more"));
    }
    let limit = load_limit(input.car);
    let mut new_peak = asked;
    if asked > peak {
        let shown = pulls_so_far(ctx, wish.slot);
        if asked > limit {
            return Err(format!(
                "{limit:.0} is the highest load target this program allows for these parts (measured on one other car){}",
                shown.text
            ));
        }
        if input.car.map_sensor != MapSensor::Bar35 {
            return Err("no more load with the stock (or an unknown) boost sensor: it cannot read the pressure".into());
        }
        if matches!(input.car.fuel, Fuel::EthanolBlend | Fuel::Other) {
            return Err("the load limits hold for petrol only".into());
        }
        if let Some(why) = ctx.stopped_by(Block::RaiseLoad) {
            return Err(why);
        }
        if shown.pulls < MIN_PULLS {
            return Err(format!(
                "{} full-throttle pulls in map {} on this very revision; {MIN_PULLS} are needed before a raise",
                shown.pulls, wish.slot
            ));
        }
        new_peak = asked.min(peak + STEP_UP);
        if shown.highest + (new_peak - peak) > HIGHEST_PEAK {
            return Err(format!(
                "the raise would bring the peaks from {:.1} to more than {HIGHEST_PEAK}, where the rail pressure collapses",
                shown.highest
            ));
        }
        if new_peak < asked {
            ctx.notes.push(format!(
                "at most +{STEP_UP} per revision: {new_peak:.1} now, then drive and judge before the next step to {asked}"
            ));
        }
    } else if new_peak > limit {
        ctx.notes
            .push(format!("this is still above the limit of {limit:.0} for this car"));
    }
    if asked == peak {
        return Ok(ctx.answer(Vec::new(), "the map already asks for that load"));
    }
    let mut reasons = Vec::new();
    for (row, cells) in table.cells.iter().enumerate() {
        for (col, &old) in cells.iter().enumerate() {
            let mut limited_by = (new_peak < asked).then(|| format!("at most +{STEP_UP} per revision"));
            let mut new = old * new_peak / peak;
            if new < LOWEST && new < old {
                new = LOWEST.min(old);
                limited_by = Some(format!("a load target is never set below {LOWEST}"));
            }
            if new != old {
                new = ctx.storable((&table.id, row, col), old, new, |v| {
                    if new > old {
                        v - old <= STEP_UP && v <= limit
                    } else {
                        v >= LOWEST.min(old)
                    }
                });
            }
            reasons.push(CellReason {
                table: table.id.clone(),
                title: table.title.clone(),
                row,
                col,
                x: table.x.values[col],
                y: row as f64 + 1.0,
                old,
                new,
                wish: old * asked / peak,
                samples: 0.0,
                logs: 0,
                events: 0,
                limited_by,
                mirrored: false,
            });
        }
    }
    Ok(ctx.answer(reasons, "the map already asks for that load"))
}

struct Shown {
    pulls: usize,
    /// Highest load logged at all, also at part throttle: there the request is often the full one too.
    highest: f64,
    text: String,
}

/// What the pulls in this map on this revision reached.
fn pulls_so_far(ctx: &Context, slot: u8) -> Shown {
    let (mut pulls, mut peak, mut highest, mut rail) = (0, f64::NEG_INFINITY, f64::NEG_INFINITY, f64::INFINITY);
    let here = usize::from(slot) - 1;
    for f in ctx.frames.iter().filter(|f| f.current && f.maybe.contains(&here)) {
        let (Some(load), Some(psi), Some(pedal)) =
            (f.get("load_actual"), f.get("rail_pressure"), f.get("accel_ped_pos"))
        else {
            continue;
        };
        // a pull counts for the raise only when it was surely in this map; its load and rail count anyway
        for r in f.pulls() {
            pulls += usize::from(f.slot == Some(slot));
            peak = load[r].iter().copied().fold(peak, f64::max);
        }
        for i in (0..f.t.len()).filter(|&i| load[i] >= 140.0 && (pedal[i].is_nan() || pedal[i] >= 50.0)) {
            highest = highest.max(load[i]);
            rail = rail.min(psi[i]);
        }
    }
    let text = if pulls > 0 {
        format!("; your pulls already peak at {peak:.1} and the rail fell to {rail:.0} psi")
    } else {
        String::new()
    };
    Shown { pulls, highest, text }
}
