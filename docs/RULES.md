# The tuning rules

What `tune-rules` computes, with the source of every number. Implementers: a changed number needs its reason here first.

**Sources.** `[N]` the author's private tuning notes and `[CL]` tune changelog, neither published. `[T]` a proven script or recipe
from the author's earlier work, also not published. `[M]` measured for this document on 48 MHD logs of **one modified car**
(91,836 rows, 10 Hz) and the bins they ran on, called R1 (oldest) to R11 (newest) here. Nobody has checked these numbers on another car.
**The code.** `crates/tune-rules` implements this text. The examples below were computed on that car's files; `tools/rules_compare.py` recomputes the rules in Python.
`[C]` a **conservative choice**: no source gives the number; it may be tightened freely, loosened only with evidence written here.

**Signs and units.** Boost psi gauge. Boost error = `boost - boost_target` (negative: short). STFT %, positive = the ECU adds fuel. Knock correction degrees
crank, 0 or negative (retard). Lambda = AFR / 14.7. Rail pressure psi (t503 is MPa: x 145.038). WGDC points = percentage points. Load = % cylinder fill.

## 0. Common to all rules

### 0.1 Tables
Find a table by exact title and check its shape; the id is for people (ids are the order in the XDF used here, for IKM0S). A missing title, another shape or an ambiguous title: refuse.

| What | Map 1 | Map 2 | Map 3 | Map 4 | Shape (rows x cols) | Used by |
|---|---|---|---|---|---|---|
| `Fuel Scalar` | t418 | t536 `(Map 2)` | t539 `(Map 3)` | t542 `(Map 4)` | 16 rpm x 16 load | rule 2 writes |
| `WGDC (Base)` | t314, one for all maps | | | | 20 setpoint x 16 MAF req g/s | rule 3 writes |
| `Timing (Main)` | t362 | t565 `Timing (Map 2)` | t568 `(Map 3)` | t571 `(Map 4)` | 20 rpm x 16 load | rule 4 writes |
| `Load Target per Gear` | t507 | t600 `(Map 2)` | t602 `(Map 3)` | t604 `(Map 4)` | 6 gear x 16 rpm | rule 5 writes |
| `Fuel (Main)` (lambda, the unit label "AFR" is stale [N]) | t411 | t524 `Fuel (Map 2)` | t527 `(Map 3)` | t530 `(Map 4)` | 18 rpm x 17 load | read only |

Read only as well: t299 `WGDC to WGDC Position`, t296 `WGDC Position back to WGDC`, t327 `WGDC Limit`, t503 `Fuel Pressure Target (Homo)` (its two axis labels are
swapped in the XDF: the 1000..7008 axis is rpm, the 24..135 axis is load [N]), t127 `Rev Limit by Gear Ceiling (MT)`, t478 `Boost Ceiling`.

**Never written** by any rule: everything not marked "writes" (section 6.1 is an allow list). In particular t310 / t311 `WGDC (Pre-Control A)` (and Sport) and t122 `Engine Speed - Load
Threshold for Fast Fuel Cut-off` (square maps shown with swapped axes in this XDF), and all `(E85)` tables: t533 `Fuel Scalar (E85)` sits on the address the ECU's own description gives to the *bank 2* correction.

**Axis check.** Refuse a table whose axis is not strictly rising. This is real: in the MHD base and stock bins the `Fuel Scalar` axes are mostly zeros [M], so those bins need a base tune first.

**Mirrored maps.** Many tunes keep the same timing or fuel table in several slots [N]. When a rule changes a cell, it makes the same change in each other
slot's table that was *the same before*: timing equal in every stored cell; fuel scalar within 0.01 everywhere [M].
The change is a factor (fuel) or a difference (timing), so a small existing difference stays. Load targets are never mirrored: they are what makes the maps different.

### 0.2 Which logs count
1. **ECU:** the log's ECU id must equal the bin's (5 characters at 0x1FC07 [T pairing.json]). Unequal or unknown: the log is left out, finding `wrong_ecu`.
2. **Bin:** a log belongs to the revision that was in the car. The stamp's name is a hint, not a proof; the project store (or the person) says which revision a log ran on.
   Unknown: the log is left out, and `unknown_bin` (like `wrong_ecu`) blocks every rule until someone confirms or removes that log.
3. **Pooling older revisions:** a rule may use logs of an earlier revision only if the tables listed under that rule as "must be equal" are byte-identical in both bins. This matters: a second or third log day is
   often needed to reach the evidence, and mixing in logs of another table is what broke earlier refits (double counting, [N]).
4. **Which map:** median of `load_req` where pedal >= 97 % for at least 10 rows, against each slot's Load Target at that rpm (all gears): the one slot within 3 points. Several or none: `slot unknown`. The
   rule's own map is the CarProfile's, else the one all clear logs agree on. If the profile and the logs disagree: refuse. Example: R11 logs show 195 to 196, slot 2 holds 195, slot 3 holds 200, slot 1 at most 158: Map 2 [M].
5. **Map per log:** the profile says which map to change, not which one a log was driven in. Rules 2 and 4 (and their judging) use a log only if *every* map it may have been driven in (the clear one; those that fit; all four when it
   doesn't show) holds the same bytes in that rule's tables as the map being changed. The others are left out and named. So a log known to be from Map 3 still counts when Map 3 holds the same tables.
   The review's dangers count from all logs, whatever the map.
6. **What was not logged, or can't be decided, is never "no danger"**: finding `cannot_see_danger` (section 1).

### 0.3 Common filters
Windows are trailing in *time* (with 0.05 s slack for the clock's jitter), never across a gap (> 0.25 s between rows), and "over the last 1 s" needs a full second. NaN never passes a filter that makes a sample usable, and never ends or excuses a danger.
- `lambda ok`: both banks AFR 8 to 30 [T valid-lambda]. `lift`: pedal fell by more than 20 points in the last 0.5 s [C].
- `rail ok`: rail >= 0.75 x the ECU target from t503 at (rpm, load) [C]. A fixed 1000 psi would throw away healthy cruise rows, where the target is only 725 psi (5 MPa).
- `pull`: pedal >= 95 %, unbroken, at least 1.5 s, load >= 150, rpm >= 3000 [C on top of T wot].
- `gear change`: the gear channel went from one known value to another in the last 0.8 s [C]. A gap in the channel is no change. Without the gear, `lean_at_load` and `cylinder_cut` stay on and say that a gear change can't be ruled out.
- `boost pull` (for `under_boost`, `wgdc_hunting` and judging): pedal >= 95, rpm >= 4000, target > 8 psi, unbroken, at least 15 rows [M].
- A channel in a unit the code does not know counts as missing.

### 0.4 Order, and one kind of change per revision
One thing is changed at a time, because bundles could not be judged: R4 changed nine tables against the last good map and ran badly; R10's two changes could not be separated. A revision therefore holds the output of
**one** rule. If several rules want something, offer the first in this order and name the others as "next":

1. Review. A `stop` finding is shown before anything else.
2. **Knock / timing**: it removes risk.
3. **Fuel correction**: lambda and rail must be right before boost is judged.
4. **WGDC base**: boost must reach its target before the target is moved.
5. **Load target**: the customer's wish comes last. A *lower* load target is allowed at any time.

The next revision is offered only after the last one was judged (section 7), or when the person says it was never driven.

### 0.5 Result
Every changed cell carries: old, new, evidence (samples, pulls or logs), the raw wish of the data, and which limit cut it. Every refusal names what is missing and how to log it. "No change" is a normal, good result.
New values are rounded by the table's storage; all limits are checked on the *stored* value, with 0.01 tolerance for monotony and steps (the running table holds steps of 6.001 [M]).

## 1. Log review

No edits. A finding has a severity, the log, the seconds, the values and what it blocks.
`stop` = also tell the person not to drive full throttle on this revision; `warn`; `info`.

| Finding | Definition | Severity | Blocks |
|---|---|---|---|
| `wrong_ecu`, `unknown_bin` | 0.2 | stop | every rule (these logs are left out) |
| `missing_channel` | no log has all the channels a rule needs; the closest log's gaps are named (a single log without them is only left out) | info | that rule |
| `too_little_data` | fewer than 3 pulls (for rules 3 and 5), or under a rule's own minimum | info | that rule |
| `cannot_see_danger` | a log that counts lacks a channel, or has rows without a value in it, where a danger could show (below). One complete log does not make up for another. Named: the log and the channels | warn | adding boost, load or timing; taking fuel out at load >= 145 |
| `bad_change_date` | `changed_on` is not a date that exists | stop | every rule; lowering a load target stays free |
| `rail_collapse` | rail < 1000 psi with load >= 140, pedal >= 50, rpm >= 2500 [N]. Rows less than 1 s apart are one event | stop if >= 2 events, else warn | adding boost, load or timing; fuel change at load >= 145 |
| `rail_low` | the same with 1000 to 1500 psi [N] | warn | raising load |
| `lean_at_load` | one bank's lambda / target lambda (0.1 fuel table, bilinear; the richest of the maps the log may be from) > 1.08 for >= 3 rows in a row (0.3 s); load >= 140, pedal >= 80 for the last 0.5 s, no gear change | stop | adding boost, load or timing; taking fuel out |
| `cylinder_cut` | torque falls by > 25 % between two rows, pedal >= 95 for 0.5 s, load >= 150, no gear change [N]. At rpm >= the rev limit (t127; not believed below 6000) - 250: report as `rev_limiter`, info | stop | as `lean_at_load` |
| `knock_repeats` | a cell that passes rule 4's conditions in all logs together or in the worst of them (healthy driving in the same cell does not dilute it). Which logs: below | warn; stop if load >= 151 and mean correction <= -3 [C] | adding boost, load or timing |
| `knock_single` | one onset <= -4 deg that did not repeat | info | nothing |
| `over_boost` | boost error > +1.5 psi for >= 0.5 s, target > 8 | warn; stop if boost > 24 psi (the relative ceiling, t672) | adding boost or load |
| `under_boost` | median error of one log's pulls (rpm >= 4500) < -1.5 psi | info | raising load |
| `load_overshoot` | load over request by > 3 points in a pull | warn | raising load; raising WGDC |
| `wgdc_hunting` | >= 3 pulls in all, and in one log the median over its pulls of the sd of (`wgdc_after_pid` - its 1.1 s centred mean) >= 5 points | warn | rule 3 |
| `low_side_pressure` | `fuel_low_pressure` < 50 psi with load >= 140 [T old AutoTune] | warn | rule 2 |
| `banks_differ` | in one log, median of STFT 1 - STFT 2 (>= 10 rows) beyond +-6 % at load >= 100 | warn: leak, injector or sensor | rule 2 |
| `misfires` | the counter `ctr_mis_det` rises (N54Logger only) | warn | adding boost, load or timing |

**`cannot_see_danger`**: every row in these ranges needs a real value (a row whose load or rpm is not known is in every range; an AFR below 8 is no reading, one far above 30 is) [C]:
- load >= 35 and rpm >= 1000 (where knock is judged): load_actual, rpm, accel_ped_pos, the six corrections;
- load >= 100: boost, boost_target;
- load >= 140: rail_pressure, lambda_b1, lambda_b2, torque_actual, load_req; also most of these rows closer than 0.25 s to the next, and a readable target lambda in the log's bin;
- only against taking fuel out at load >= 145: stft_b1, stft_b2 (load >= 100), fuel_low_pressure (load >= 140).

Lowering load or duty stays free. The misfire counter is not asked for (MHD does not log it). On the real logs only R1 and R4 have gaps (no torque; also no gear) [M].

**Which knock counts against a raise.** All of it, from every map and also from a log without a date. Only knock that is *surely* from before the last change (dated before `changed_on`, or driven on timing that was changed since) ends to count, and only when there are
>= 3 pulls (rule 5's number) in logs from after it. For rule 4 itself a log without a date is no evidence while `changed_on` is set.

"Too little data" and "no log has the channels" are cured by more logs; no other finding ever is. Fewer channels never make a raise possible (`tests/property.rs`).

Limits behind the table, checked on the logs [M]:
- `lean_at_load` finds the known cuts of R5 (2), R6 (1) and R7 (2) and gives none on R8 to R11. It also fires once on R1 and once on R4 (at the limiter). One known cut in R5 is missed, so
  "no finding" is not proof: a 10 Hz log cannot see a single-cylinder misfire. The report always says so.
- `over_boost`: never fires on any of the 48 logs. `wgdc_hunting`: R4 median 7.7, worst log 9.8 (the known oscillation), R1 2.4, R5 to R11 at most 1.1; only R4 is found.
- `low_side_pressure`: R8, R10 and R11 have one event each, and so rule 2 is blocked on all of them. All three are a single row (33 to 41 psi) at 6966 to 7020 rpm with both STFT
  exactly 0: the rev limiter cutting the fuel, not a weak pump (question 9).
- Rail events < 1000 psi: R5 9, R6 4, R7 5, R8 to R10 5 each, R11 1. The R11 one is at 66 % pedal, hence the pedal limit of 50 and not 95.

**Example** (R9, one 3rd-gear pull near 4900 rpm): load overshot a request of 195 by 7; the rail fell from about 2100 to about 500 psi in one row and was back above 1600 after 0.3 s.
Findings: `rail_collapse` (one of 5 in these logs: stop), `load_overshoot` +7.2. Blocked: more boost, load or timing.

## 2. Fuel correction

**Table: `Fuel Scalar`, not `Fuel (Main)`.** `Fuel (Main)` is the lambda the driver *wants* (a target). STFT is how far the *pre-control* missed that target. Correcting the target would move lambda and leave the error in
place. The ECU's own description calls t418 a pre-control correction for bank 1, a factor over rpm and load.

Two doubts were settled on the logs [M] (2,378 steady rows, STFT against the table's cell-to-cell bumps with smooth load and rpm terms removed):
- **Sign:** STFT falls by 70 points per +1.0 of scalar (89 at load > 100; about 87 expected for a pure factor near 1.15). More scalar = more fuel. So a positive STFT asks for a *higher* scalar.
- **Bank 2:** the ECU has a second map for bank 2 (the XDF's `Fuel Scalar (E85)`). It is not what bank 2 runs on: bank 2's STFT follows t418 just as well (-72 against -69). Both banks use the table of the slot, so the mean of the banks is used.

**Channels:** rpm, load_actual, stft_b1, stft_b2, lambda_b1, lambda_b2, rail_pressure, accel_ped_pos; fuel_low_pressure and coolant if logged.
**Must be equal for pooling:** the slot's Fuel Scalar and Fuel table, in every map the log may be from (0.2).

**Filter**, in this order: rpm 1500 to 6900 [T recipe; C: below the limiter]; load >= the table's first load; `lambda ok`; not both STFT exactly 0 (trim off); `rail ok`; low side >= 50 psi if logged; coolant >= 80 C if logged [C];
steady: over the last 1 s load moved <= 10 and rpm <= 400 [C]; mean lambda within +-4 % of the target from the slot's fuel table [C: 90 % of steady rows are within 3 to 4 %, M]; |STFT 1 - STFT 2| <= 6 [C].
The lambda condition is what makes STFT usable: only when the controller has reached its target does the trim equal the whole error.

**Formula.** z = (stft_b1 + stft_b2) / 2. Per cell c = sum(w z) / sum(w), w = the bilinear weights. `new = old x (1 + k / 100)`, k = c limited by the step. No constant is added (the old AutoTune's +1 % enrichment bias is dropped).
**LTFT** is shown when logged, never used: no log in the collection has it, so its sign and effect are unproven (question 4).

**Evidence:** sum(w) >= 10 (1 s of driving), samples from >= 2 logs (a log counts with one sample of weight > 0.25) [C; the recipe used 5 samples]. |c| < 2 %: leave the cell [C].
**Step per revision:** +-5 % of the old value; at load >= 145 at most -3 % [C: taking fuel out under load goes slowly]. **Absolute:** 0.85 to 1.50 (a little wider than the table of the car measured [M, C]).
**Smoothing:** none. The table is rough on purpose (made from logs, [N]) and unhit cells stay as they are.
**Blocked by:** `wrong_ecu`, `unknown_bin`, `banks_differ`, `low_side_pressure`; taking fuel out by `lean_at_load` / `cylinder_cut`, at load >= 145 also by `cannot_see_danger`; load >= 145 by `rail_collapse` (a collapsed rail falsifies the trims there). Fuel other than petrol: refuse.

**Example** (Map 2, the driven one). On that car Maps 2 and 3 hold the same fuel tables, Map 1 does not: a log that does not show its map (too little full throttle) is left out. R11 alone: one of the two logs is left, 268 samples: nothing passes (2 logs are needed).
R8 to R11 pooled (scalar and fuel tables unchanged): 10 of 16 logs, 3,419 samples: 32 cells. The 5 % step cuts some at low load, the 3 % step cuts fuel taken out at high load.
Those at load >= 145 are shown but **not** proposed: these logs hold rail collapses.
As the rules stand, `low_side_pressure` blocks both runs altogether: the answer is "refused", with these wishes shown (question 9).

## 3. Boost / wastegate base

**Table:** `WGDC (Base)` t314. x = `maf_req_wgdc` (g/s), y = boost setpoint (absolute target / ambient). It holds the duty that should hold a target; the PID does the rest.
**Method:** `wgdc_base_refit.py` (v3) [N]. Not the two rejected ones: the error formula (0.3 per psi short, -5 over) punished normal ramps; the first steady-state version wrote logged duty as a table value, 10 points too high.

**The unit trap.** `wgdc_base` in the log is not the table value: `logged base = T + back(pos(T, MAF))`, T = the bilinear table value, pos = t299, back = t296. 93 to 94 % of steady rows agree within 1 point [N].
`invert(duty, MAF)` finds T by bisection on 0..100.

**Channels:** rpm, boost, boost_target, accel_ped_pos, throttle, wgdc_after_pid, wgdc_base, maf_req_wgdc; `boost_setpoint` and `maf` if logged.
Without those two (every log since R5): maf = maf_req_wgdc, and the setpoint is recovered as the y at which the running table gives invert(wgdc_base) (the mean y of a flat stretch, |difference| < 0.05). Good to 0.05 for 79 % of rows above
setpoint 2.6, unreliable below [N]: then only full-throttle samples with setpoint >= 2.6 count. Do **not** use setpoint = 1.127 x (target + ambient) / ambient to fill it in.
**Must be equal for pooling:** t314, t299, t296, t305 and the PID tables t303, t307, t320, t323, t326.

**Samples** [T], all numbers from the script:
- *Settled* (only with a logged setpoint): target > 3.0 psi, no row-to-row target change > 0.3 psi for >= 1.0 s, |error| <= 2.5 psi, sd of after-PID < 2.0 points over the last 1 s (at least 5 rows), not (pedal > 60 and throttle < 81).
- *Full throttle:* pedal >= 95, throttle >= 78, rpm > 4000, target > 8; over an 11-row centred window target range < 0.5 psi and mean error > -5 psi. Use window means; keep every 3rd row.
- Both: drop samples with after-PID within 1 point of `WGDC Limit` (saturated) [C]. Spool mode (rpm <= 2600, t330) runs on another table: settled samples need rpm > 2600 [C, from N s13].

**Formula.** Per sample: `target value = invert(after_pid, maf) - 2.5 x error` (2.5 points per psi short [N]; error negative adds duty). Then, prior = the **running** table and only logs that ran on it (never older data: that counts it twice [N]):
1. Least squares over all 320 cells: bilinear misfit at the samples (weight 1) + 0.5 x squared differences of the *change* between neighbours + 0.3 x squared change.
2. Weighted isotonic projection, rising with setpoint and with MAF (alternating PAVA, weight 1 + 50 x min(evidence, 20) / 20).
3. Cells with evidence < 5 (sum of bilinear weights [T]) or from fewer than 2 pulls go back to the old value (safety rule 4).
4. Limit the change to +-3.0 points per revision [C; the one refit that went well, R6, moved at most 2.6].
5. Shrink changes toward 0 until the table still rises both ways and no step between neighbours exceeds max(6.0, the old step). A change is never enlarged and never changes sign. |change| < 0.3: drop [C].

**Evidence:** >= 30 samples from >= 3 pulls [C]. **Absolute:** 0 to 54 points on the car measured (highest value road-tested after the unit fix: 53.7 in R5 [N]; the 55 to 58 plateau of R4 was judged an overboost risk).
**Blocked by:** `wgdc_hunting`; raising by `cannot_see_danger`, `rail_collapse`, `lean_at_load`, `cylinder_cut`, `knock_repeats`, `over_boost`, `load_overshoot`, `misfires`. Lowering is not blocked.
**Reason for that block:** the refit asks for more duty just where spool ends (setpoint 2.43 to 2.65, MAF 394 to 464), and it was left out because overshoot there triggers the rail collapse [N].

**What step 3 costs.** The original lets cells without data move along (194 of 320 cells), because a rising table with one lifted cell must lift its neighbours. The strict form cannot, and in the full-throttle area the running table is already at
the 6-point step everywhere. So on that car the strict rule mostly answers "the data wants +2.7 here, blocked by its neighbour" (question 1). On a table with smaller steps it works normally.

**Example.** R11 alone: 17 samples, mean error -0.54 psi: refused, too few. R9 (78 samples, 2 logs, mean error -0.47): 7 cells have evidence; the fit wants about 2.7 points more in two of them.
Both stand 6 points above the row below, so after step 5 they stay. Result: "no change", with the wish shown. Raising is blocked anyway by 5 rail collapses.
The Rust solver gives the archived script's numbers on the same samples (largest difference 1e-14), before the script's last loop, which raises cells without data and is left out here.

## 4. Knock / timing

**Only ever takes timing out.** No log, wish or finding makes this rule add a degree (the old AutoTune's "+2 below load 100, +0.5 in boost" is dropped).
**Table:** the slot's timing table, mirrored to equal slots. **Channels:** rpm, load_actual, cyl1..cyl6_timing_cor, accel_ped_pos. **Must be equal for pooling:** the slot's timing table, in every map the log may be from (0.2).

**What the log shows** [M]. A knock event drops one cylinder's correction in one row, nearly always by 2 deg (1,089 of about 1,250 drops) and up to 6; then it creeps back by 0.3 to 0.4 deg at a time and can take 2 s or more. During that time the engine crosses many
cells. On R11 (37.8 s) one event at 3700 rpm / load 88 leaves cylinder 2 retarded up to 4300 rpm / load 124. A cell with many retarded *rows* may therefore never have knocked. So the row rule [N] is kept, and each cell must also show **onsets**.

**Definitions.** `w` = the lowest of the six corrections. *Onset* = any cylinder's correction falls by >= 1 deg from the row before; counted in the cell (nearest rpm, nearest load) of that row. Onsets less than 2 s apart in the same cell are one.
**Filter:** rpm >= 1000, load >= 35 [N], no `lift`.

**A cell is changed only if all hold:**
1. >= 15 rows, >= 15 % of them with w <= -1, mean w <= -0.6 [N];
2. >= 3 onsets, from >= 2 different logs [C]. That separates "it repeats" from one bad moment, one gear change or one hot day.

**Pull** [N]: mean w above -1.0: 1.0 deg; above -1.5: 1.5 deg; else 2.0 deg. At load >= 174 at most 1.5. In steps of 0.5 (storage X/2).
**Step per revision:** 2.0 deg. **Absolute:** never below 0 deg at load >= 151 and rpm >= 3000 [C; now 3.0 or more up to load 197]. **Total** taken out of a cell across revisions: 4 deg [C]; after that refuse: "timing is not the cause; check plugs, coil, fuel, intake
temperature". The same message goes with any finding where one cylinder has > 60 % of the onsets: a table acts on all six (cylinder 5 had the widest plug gap [N]).
**Smoothing:** none; neighbours without evidence stay (question 1). **Blocked by:** only wrong or unknown logs.

**Example.** R11 alone (2 logs): 15 cells pass the row rule, none repeats as required: no change. One cell looks bad (46 % of rows, mean -1.94) but is mostly the tail of events that began at lower load.
R8 to R11 pooled (same timing table, 16 logs, 26,512 rows): 38 cells pass the row rule, 13 also repeat; each of those loses 1.0 to 1.5 deg. At 5500 / 174: 85 rows, 56 % retarded, mean -1.53, 3 onsets in 3 logs: 2.0 deg, cut to 1.5.
A hardware change, such as new plugs, makes older logs unusable for this rule: it starts again with logs after that date (CarProfile `changed_on`).

## 5. Load target (the customer's wish)

**Table:** the slot's `Load Target per Gear`. It is the ceiling for load and also the pedal scale: 100 % pedal = 100 % of the value at that rpm [N]. So the shape is kept and all six gears change alike.
**The wish:** `slot` and `peak_load`. A wish in psi is turned into load only from this car's logs (5000 rpm +-250, pedal >= 95: the median `load_req` of the rows whose `boost_target` is within 0.5 psi, rounded down, inside the logged range); else refuse and ask for load. Say the ambient pressure with it: at load 195 and
5000 rpm the target is 21.9 psi at 12.5 psi ambient, 20.2 at 14.5 [M].

**Formula:** `new = old x peak_load / max(old)`. **Step up:** at most +2 points per cell and revision ([N]: "raise in steps of 2"). **Step down:** free.
**Absolute** (section 6): 195 for 17T turbos and a built bottom end, with the stock high-pressure pump; never below 100 (Map 4, the "never boost" map [N]).

**Why 195.** The stock HPFP cannot follow above load ~200: the rail falls from ~2000 to 500 to 900 psi in 0.1 s, then lean cylinders and cuts. The load overshoots the request at the end of spool, so the *peak* counts. All 58 pulls with a request of 185 to 202 [M]:

| Highest load in the pull | Pulls | Rail < 1000 psi |
|---|---|---|
| up to 195 | 22 | 0 |
| 195 to 198 | 20 | 2 |
| 198 to 200 | 10 | 6 |
| above 200 | 6 | 1 |

Overshoot over the request: median 0.5, 90 % of pulls within 3.9, worst 7.2. The lambda and pump-current changes since R8 did not move the edge: 5 of 5 pulls at 198 to 200 still collapsed. This is newer than Map 3's setting of 200, which is above the limit (question 2).

**To raise, all must hold:** the current revision is judged; >= 3 pulls surely in that slot; no `cannot_see_danger`; highest logged load of the logs that may be from that slot (pedal >= 50, so also at part throttle, where R11 reached 204.7) + the raise <= 198; no `rail_collapse`, `rail_low`, `lean_at_load`, `cylinder_cut`, `load_overshoot`, `misfires`; no `knock_repeats`;
no `under_boost` (a target that is not reached now is not reached by asking for more).
**A value already above the limit** is not changed by itself, but may only go down (Map 3: 200 -> 197 is allowed, with a remark). Lowering a curve stops at 100 cell by cell.
**Channels:** rpm, load_actual, load_req, boost, boost_target, accel_ped_pos, rail_pressure, both lambdas, six corrections. To lower: none.

**Example.** R11, Map 2 at 195, wish 200: refused, "195 is the highest this program allows; your pulls already peak at 197.5 and the rail fell to 829 psi once at load 198.8".
Wish 190: allowed, 96 cells 195 -> 190, about -2.6 % air. If the logs show >= 2 collapses the review *suggests* a lower wish of 195 - 3.9, rounded: 191. It is never applied unasked.

## 6. Hard limits

### 6.1 The table
`check_limits` runs on every proposal and again on export, whatever made the edit. **An edit to a table that is not in this list is a violation.** "Per revision" compares with the last *approved* revision.

| Table | Absolute, 17T and built | Per revision | Other checks | From the profile? |
|---|---|---|---|---|
| `Fuel Scalar`, `(Map 2..4)` | 0.85 to 1.50 [C] | +5 / -5 %, -3 % at load >= 145 [C] | - | injectors |
| `WGDC (Base)` | 0 to 54 points [N] | +-3.0 [C] | rises both ways; step <= max(6.0, old step) | turbo |
| `Timing (Main)`, `(Map 2..4)` | >= 0 deg at load >= 151, rpm >= 3000 [C] | -2.0, at load >= 174 -1.5 [N]; **+0** | -4 in total per cell [C] | no: never raised on any car |
| `Load Target per Gear`, `(Map 2..4)` | 100 to 195 [M, N] | +2 [N], down free | gears alike; no neighbour step larger than before (when raising: than the same curve scaled up) | HPFP, turbo |

Whole revision: one rule's tables only; axes are never edited; no edit while a finding that blocks it stands. The *whole* new bin is compared with the approved one, not only the edited cells, and any other difference is a violation.
More load, more duty or less fuel without a single usable log is a violation (`no_evidence`). A value outside its range may only move toward it.
The rules refuse while the bin differs from the approved one: finish or drop the open change first.
Reference values the review compares with; no rule writes them: boost 24 psi (t672), `Boost Ceiling` 26 psi (its unit label says bar), airflow request 568.8 g/s (a 16-bit limit in the ECU [N]), rev limit 6982 rpm (not to be lowered), `WGDC Limit` 80 %.
Not offered: D-factor changes (tried twice on the car measured, both reverted), HPFP current, `WGDC Ceiling (Adder)`, throttle mapping.

### 6.2 CarProfile
Values that differ between N54s come from here, never from the logs or the LLM. A person fills it in. **Unknown is treated as stock, which is not always the safe assumption**: with unknown injectors or fuel the fuel rule still runs. Fill these in.

| Field | Values | If unknown, or another value than the limits were made for |
|---|---|---|
| `turbo` | stock, 17T, other | as stock: load limit 158, the peak of the MHD base's own curve [M]; `WGDC (Base)` may go down but no cell above its present value |
| `hpfp` | stock, upgraded | as stock. `upgraded`: still 195, until a source for a higher number exists |
| `lpfp` | stock, upgraded | as stock: the stock one caused misfires when rich [N]; `low_side_pressure` becomes stop |
| `injectors` | stock, other | as stock. `other`: fuel rule refuses |
| `fuel` | 95, 98 RON, ethanol blend, other | as 95. Ethanol or other: rules 2, 4 and a raise of load refuse |
| `map_sensor` | stock 2.5 bar, 3.5 bar (N20) | as stock: samples above 2.3 bar absolute are not trusted [C] (ambient pressure not logged: 15.3 psi, the highest at sea level) and no raise of load |
| `bottom_end` | stock, built | as stock: load limit 158 [C] |
| `gearbox` | manual, automatic | rev limit check uses the lower of the two tables |
| `slot` | 1 to 4 | from the logs (0.2); not clear: refuse |
| `cats` | yes, no | yes: `lean_at_load` and `misfires` text warns of cat damage |
| `mods` | intake, exhaust, intercooler, coils, plugs ... each with a date | text only; changes no number |
| `changed_on` | date of the last hardware change | logs before it, or without a date, do not count for rule 4; their knock still blocks raises (section 1). A date that does not exist: refuse |

The load limit is the lowest that any field gives. A profile is part of a revision's record; changing it needs a person, like a limit.

**What the limits were made for:** a car with 17T turbos and a built bottom end. A car entered as both gets that car's load limit (195), and one entered as 17T may also get more wastegate duty, up to 54 points. These are unproven on any other car. All others get load 158 and no added duty.

## 7. How the next logs judge the last revision

Compare the logs of revision N with those of N-1 (same slot, same filters). First: any **new** `stop` finding: verdict `worse`, whatever else improved. New logs with `cannot_see_danger`: more load is never judged `better` from them (too little data), and other verdicts carry the gap as a note.
**Comparable** only if the median intake temperature at pedal >= 95 differs by <= 10 C and ambient pressure by <= 0.5 psi [C]. Otherwise (also when one of the two is not logged) the verdict is `not comparable`, numbers shown (a cold drive against a warm one).

| Last change | Measure | Needs | better / worse |
|---|---|---|---|
| Timing | in the changed cells: onsets per 10 s, mean w | >= 15 rows per cell in >= half of them | mean w up by >= 0.3 / down by >= 0.3 |
| Fuel | in the changed cells: mean STFT, abs | sum(w) >= 10 in >= half of them | abs falls by >= 1 % / rises by >= 1 % |
| WGDC | median of the pulls' median boost error (rpm >= 4000), hunting | >= 3 pulls | abs falls by >= 0.3 psi / grows by >= 0.5 psi, or hunting |
| Load up | rail minimum and peak load per pull, knock at load >= 151 | >= 3 pulls | no blocking finding / any |
| Load down | rail events per pull | >= 3 pulls | fewer / more |

All thresholds [C]; the WGDC ones are checked below. Between the two columns: `unchanged`. **Worse:** offer the revert (the old values, as a normal proposal the person approves) before anything else. A revert that puts back timing, boost or load is
still refused while a finding blocks adding it, and timing is never put back by a proposal: then the person goes back to the previous bin. The same holds for a change no rule makes (R10): it is judged by the boost error. **Unchanged:** do not repeat the same step a third time; say what the logs do not explain. **Better:** the same rule may run again, or the next in the order. "Too little data" gives no verdict and no next revision.

**Example** [M]. R9 -> R10 -> R11, median boost error of the pulls: -0.3, -1.15, -0.3 psi (11, 6, 6 pulls). R10 is worse by 0.85: revert. That was done, and R11 came back to -0.3.
By the strict rule R10 -> R11 is `not comparable` (the ambient pressure differs by more than 0.5 psi): then the person decides.

## 8. Notes on the code

- Interface: `DESIGN.md` and `crates/tune-rules/src/lib.rs`. Channel names as in the Python pack (`cyl1_timing_cor`, `load_actual`, `maf_req_wgdc` ...).
- The limits (`limits.rs`) repeat their numbers and titles on purpose and share no clamping with the rules.
- N54Logger files driven at load >= 100 carry `cannot_see_danger` (their boost is absolute, so it counts as missing) and never support a raise. They use other names and units (hPa absolute, MPa, lambda) and have no STFT and no WGDC base: with them only the review and rule 4 can run, after conversion. Their boost is absolute (and `Pvdkds` may stop at 2560 hPa
  [N]), so boost is not judged from them. No such log is among the tests.
- Rule 3's solver: 320 unknowns, symmetric positive definite, plain Cholesky; no crate.
- A new value is rounded by the table's storage and then moved back toward the old one until the *stored* value is inside every limit.

## 9. Open questions

Until answered, the careful default applies.
1. **May cells without data move along with their neighbours?** (WGDC: to keep the table rising; timing: half a pull next to a changed cell, to avoid dents.) *Default: no.* The original refit did, and safety rule 4 forbids it. With "no", rule 3 can hardly raise anything on the car measured.
2. **Map 3 stands at 200, above the limit of 195 found here. Lower it?** *Default: report it, change nothing, never raise it.*
3. **Rail collapses still come with a request of 195. Is about 191 the better limit, or should the end of spool be worked on first?** *Default: only suggest it.*
4. **Does LTFT exist and act on this ECU as in the textbook (added to STFT, same sign)?** A log with both would settle it. *Default: shown, not used.*
5. **What load may a car with an upgraded high-pressure pump ask for?** *Default: 195, like stock.*
6. **Which Fuel Scalar does the ECU use in Map 2: its own (t536) or t418?** The two are too alike for the logs to tell. *Default: change all that were the same, equally.*
7. **Timing floor of 0 deg under load and 4 deg in total: right for 95 RON?** *Default: as written.*
8. **Is there a log of a stock-turbo or other N54 to check these numbers on?** All measurements here come from one car. *Default: the limits of 6.2, which are unproven elsewhere.*
9. **Should the low-pressure dip at the rev limiter count?** Every such event since R8 is one row at about 7000 rpm while the limiter cuts the fuel, and it blocks the fuel rule. *Default: yes, it blocks.* Leaving out rows from 250 rpm below the limit, as `cylinder_cut` does, would free the rule on these logs.
