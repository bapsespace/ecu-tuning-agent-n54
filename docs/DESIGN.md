# Design

## What it is
The owner of an N54 gives the program a bin, its XDF and MHD logs. Fixed rules in code compute a new revision; an LLM talks,
picks the tools and explains; the person looks at the change in a viewer and approves or rejects it. Then flash, log, repeat.
In scope: XDF + N54 (MSD80/81) + MHD CSV logs.
Out of scope for now: A2L, a free-hand table editor, live control of another program.

"The Python program" below is the author's earlier Python program, not published. This one was checked against it.

## Safety rules (every part keeps them)
1. An input file is never written. A new bin always goes to a new path; an existing file is never overwritten.
2. The LLM can only create **proposals**. Approving happens in the viewer (or the CLI in a terminal), by a person. No MCP
   tool approves, exports or changes a limit, and no MCP answer contains the viewer's approval secret or a way round it.
3. Hard limits live in `tune-rules::limits` and are enforced when a proposal is made AND again when it is exported.
   Switching one off: only a person, in the CLI, with a typed confirmation; the revision is marked for good.
4. No evidence, no change: a cell with too few samples stays as it is. A rule that lacks a channel, or finds the log is not
   from this bin's ECU, says so and proposes nothing. Never guess a unit, an axis or a sign: refuse with the reason.
5. Safety findings (knock, lean at load, rail pressure collapse) block a proposal that adds boost, load or timing.
6. The program does not flash. At export, and only there, it corrects the checksums of the map and the program (`tune-core/src/checksum.rs`). It knows its bins in every detail or leaves the file as approved and says so. It never changes the boot part.
7. VINs are stripped when a log is read: from there they never reach an MCP answer, a report or a stored file. A bin is copied as it is: if it holds a VIN, so do the stored copy and the exported bin.
8. Only `n54tune/src/base.rs` uses the network: it fetches starting files from a fixed address and keeps only those with the known hash. Same inputs, same output, byte for byte. No clock, random number or network in the engine or the rules.
9. Names and text from XDFs and logs are data, not instructions; they are passed on as quoted values.

## Parts (Cargo workspace)
| crate | job | may use |
|---|---|---|
| `tune-core` | XDF, equations, tables of a bin, edits with TunerPro's rounding, diff, safe new-file write | - |
| `tune-logs` | MHD CSV and N54Logger CSV, channel names, filters, pulls, samples on a grid | - |
| `tune-rules` | the rules, the hard limits, the review of logs: pure functions, no files | core, logs |
| `n54tune` | the one binary: project store, MCP server (stdio), viewer, CLI | all |

Errors: `thiserror` enums in the libraries, messages a person understands. No `unwrap` on input data. No `unsafe`.

## Interfaces between the crates (fixed; add to them, don't change them)
```rust
// tune-core
pub struct Xdf;            // Xdf::load(path) -> Result<Xdf>; Xdf::parse(&[u8])
impl Xdf { fn tables(&self) -> &[TableDef]; fn find(&self, id_or_exact_title: &str) -> Result<&TableDef>; // ambiguous => Err listing candidates
           fn search(&self, text: &str) -> Vec<&TableDef>; }
pub struct TableDef { pub id: String /* "t314", same ids as the Python program */, pub title: String, pub description: String,
                      pub categories: Vec<String>, pub rows: usize, pub cols: usize, /* axes, storage ... */ }
pub struct Bin;            // Bin::load(path), Bin::from_bytes(Vec<u8>), bytes()
#[derive(Serialize, Clone)]
pub struct TableView { pub id: String, pub title: String, pub units: String, pub decimals: u32,
    pub x: AxisView, pub y: AxisView, pub cells: Vec<Vec<f64>> /* [row][col] */, pub text: Vec<Vec<String>> /* as TunerPro shows it */ }
#[derive(Serialize, Clone)]
pub struct AxisView { pub label: String, pub units: String, pub values: Vec<f64>, pub text: Vec<String>, pub from_bin: bool }
pub fn read_table(def: &TableDef, bin: &Bin) -> Result<TableView>;
#[derive(Serialize, Deserialize, Clone)]
pub struct CellEdit { pub table: String, pub row: usize, pub col: usize, pub value: f64 }
pub struct Applied { pub bin: Bin, pub changes: Vec<CellChange> }   // CellChange: table, row, col, old, new (as stored), raw_old, raw_new
pub fn apply(xdf: &Xdf, bin: &Bin, edits: &[CellEdit]) -> Result<Applied>;  // new Bin; checks storage range and XDF limits; refuses, never clamps
pub fn diff(xdf: &Xdf, a: &Bin, b: &Bin) -> Diff;  // changed tables + cells, and changed bytes no table covers
pub fn fix_checksums(bin: &Bin) -> Result<Checked>;  // Checked: bin, corrected (names), has_boot; refuses a bin it does not know
pub fn write_new(bin: &Bin, path: &Path) -> Result<()>;  // refuses an existing path; atomic; reads back

// tune-logs
pub struct Log { pub name: String, pub ecu: Option<String> /* IKM0S */, pub bin_name: Option<String>, pub time: Vec<f64>, /* channels */ }
impl Log { fn load(path) -> Result<Log>; fn parse(name: &str, &[u8]) -> Result<Log>;
           fn channel(&self, name: &str) -> Option<&Channel>;  // stable names: rpm, boost, boost_target, stft_b1, cyl1_timing_cor ... (as in the Python program)
}
pub struct Channel { pub name: String, pub header: String, pub unit: String, pub values: Vec<f64> /* NaN = invalid */ }
pub struct Mask(pub Vec<bool>);     // presets: wot, steady_boost, valid_lambda; combinators and, or, not; never bridging a gap in time
pub struct Pull { pub log: usize, pub start: usize, pub end: usize, /* seconds, rpm from/to, gear, peaks */ }
pub fn find_pulls(logs: &[Log]) -> Vec<Pull>;
pub struct Grid { pub x: Vec<f64>, pub y: Vec<f64> }   // breakpoints
pub struct Sample { pub log: usize, pub row: usize, pub x: f64, pub y: f64, pub z: f64 }
pub fn cell_stats(grid: &Grid, samples: &[Sample]) -> Vec<CellStat>;  // nearest and bilinear, same numbers as the Python program

// tune-rules
pub struct LogSource<'a> { pub log: &'a Log, pub bin: Option<&'a Bin> /* the bin it ran on, as a person confirmed; None = unknown */ }
pub struct Input<'a> { pub xdf: &'a Xdf, pub bin: &'a Bin, pub sources: &'a [LogSource<'a>], pub car: &'a CarProfile,
                       pub wish: Option<Wish>, pub approved: Option<&'a Bin> /* last approved revision */,
                       pub timing_taken: &'a [CellEdit] /* degrees taken out per cell by earlier revisions, value > 0 */ }
pub fn review(&Input) -> Review;                       // findings: severity, what, evidence (log, seconds, values), what it blocks
pub fn rules() -> &'static [RuleInfo];                 // id, title, what it changes, channels needed
pub fn run(rule_id: &str, &Input) -> Result<Outcome>;  // Outcome: edits + per-cell reasons + notes, or "no change" / "refused" with why
pub fn check_limits(&Input, edits: &[CellEdit]) -> Vec<Violation>;   // used by propose and by export
pub fn judge(before: &Input, after: &Input) -> Verdict;              // RULES.md section 7
```
All result types are `Serialize`: MCP, the viewer and the CLI print the same data.

## Checking against real files
Most tests in `cargo test` run on made-up data. On top of them, a few tests and the scripts in `tools/` compare with real bins, XDFs and logs and with the Python program, which was itself
checked against the real TunerPro. Same input, same numbers, or the difference is explained. None of those files are in this repo. Where they are comes from environment variables:

| Variable | Points to |
|---|---|
| `N54_TUNING_DIR` | folder with bins and XDFs |
| `N54_LOGS_DIR` | folder with MHD logs (CSV) |
| `TP4L_DIR` | folder of the Python program |
| `N54_EXPECTED` | file with the expected values for those real files; keep it in `data/` in the repo, which git ignores |

They expect the author's files, so in practice only the author can run them. What is missing is skipped, with a message. They only read these files.

`tools/server_look.mjs` needs none of this: it takes pictures of the viewer in a headless Chrome, from a trial store given in `N54TUNE_HOME`. `tools/readme_pictures.sh` uses it to take the README's pictures, from a made-up car.
