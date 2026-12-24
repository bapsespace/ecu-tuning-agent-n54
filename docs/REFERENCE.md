# Reference

Everything about ECU Tuning Agent N54 in one page, for people and LLMs. The short version is the [README](../README.md); installing step by step: [llms-install.md](../llms-install.md).

An MCP server and a local viewer for tuning the BMW N54 (MSD80/81) from its bin, a TunerPro XDF and MHD logs. An LLM such as Claude talks with you, picks the tools and
explains. Fixed rules in Rust compute every number. You look at each change in the viewer and approve or reject it.

The program, its main crate and the MCP server are called `n54tune`.

## Read this first

**This is experimental. A wrong tune can destroy an engine.**

- **The limits depend on the parts you enter,** so enter them right:
  - 17T turbos and a built bottom end: a load limit of 195.
  - 17T turbos, with any bottom end: also more wastegate duty, up to 54 points.
  - Everything else: a load limit of 158 and no added wastegate duty.
- **Fill in the injectors and the fuel.** If you leave them out they count as stock injectors and 95 RON, and the fuel rule still runs.
- **It does not correct checksums and does not flash.** Your own flash tool must do both.
- **It can miss danger.** MHD logs have about 10 rows a second. A single-cylinder misfire or short knock may not be in them. "No finding" does not mean the engine is healthy.
- **You are responsible** for what you flash and drive. Check every change yourself, or have someone check it who knows this engine. Keep a bin you know is good, and a way to flash it.
- **The law differs from place to place.** A changed tune can break emissions rules, end the car's road approval or affect insurance and warranty. Finding out is up to you.

**Never let an LLM run `n54tune approve`, `n54tune export` or anything with `--override-limits`.** The MCP server has no tool for these. But an LLM that can also run commands on your computer, or
click in your browser, could do what you can do. Read what it asks to run, and say no to those.

## What it does

- Reads MHD CSV logs and reports knock, lean running, rail pressure collapse, boost errors and other findings, and says what each one blocks.
- Computes one kind of change at a time, only in cells with enough data:
  - `timing`: takes ignition timing out where knock repeats. It never adds any.
  - `fuel`: corrects the Fuel Scalar from the fuel trims.
  - `wgdc`: refits the wastegate base duty.
- Scales the load target of one map slot, for more or less power, only when you ask for it.
- Shows each change in a viewer in your browser: tables before, after and as a difference, a 3D graph, the evidence behind each cell.
- Writes an approved revision as a new bin. It never changes or replaces an existing file.
- Compares the next logs with the ones before, says whether the change helped, and can propose the way back.

"No change" and refusals are common and normal answers.

## What it does not do

- Flash, correct checksums, or read from the car.
- Let the LLM write table values, approve, export or change a limit.
- Tune other engines or ethanol blends, or edit tables freely.
- Contain any bins, XDFs or logs. **Best you bring your own:** the bin that is in the car now, an XDF that fits it, and MHD logs. Without a bin and XDF, see [Starting from a log](#starting-from-a-log). The rules find tables by exact title (listed in [docs/RULES.md](RULES.md), section 0.1)
  and refuse when one is missing or has another shape.

## How it works

1. The XDF and bin become a project, as copies. The bin is revision 0.
2. You add logs, and confirm in the viewer what the car is and which revision each log ran on.
3. The rules review the logs, then compute a change or say why not. The result is a proposal: a new revision nobody has approved yet.
4. Hard limits in code check the proposal when it is made, and again when it is exported. Only a person can switch them off for one revision, in a terminal with a typed confirmation. The revision stays marked for good.
5. You approve and export, correct the checksum and flash with your own tool, drive and log. Then it starts again at the logs.

The parts and the safety rules are described in [docs/DESIGN.md](DESIGN.md). Every number in the rules and its source is in [docs/RULES.md](RULES.md).

## Build

You need a current stable [Rust](https://rustup.rs). It is made for Linux.

```
git clone https://github.com/bapsespace/ecu-tuning-agent-n54
cd ecu-tuning-agent-n54
cargo build --release
```

The program is then `target/release/n54tune`.

## Connect it to Claude

**Claude Code.** Build first, then start `claude` in the top folder of the repo (from a subfolder the server does not start). It reads `.mcp.json` and asks whether to use the server. To have it in every folder:

```
claude mcp add --scope user n54tune -- /full/path/to/ecu-tuning-agent-n54/target/release/n54tune mcp
```

**Claude Desktop.** Settings, Developer, Edit Config, add this and restart:

```json
{
  "mcpServers": {
    "n54tune": {
      "command": "/full/path/to/ecu-tuning-agent-n54/target/release/n54tune",
      "args": ["mcp"]
    }
  }
}
```

Other MCP clients that start a server over stdio work the same way with `n54tune mcp`.

## A first session

In Claude Code type `/n54tune`, or just say:

1. "Start a project for my 335i. The XDF is `/path/car.xdf`, the bin in the car is `/path/current.bin`."
2. Answer the questions about turbos, pumps, injectors, fuel and so on. "Don't know" counts as stock, so do find out the injectors and the fuel.
3. "Add the logs in `/path/logs`." Best are two or three drives, each with normal cruising and at least three full pulls.
4. The viewer opens. Confirm the car, and which revision each group of logs ran on. Be exact: a log tied to the wrong revision gives a wrong result.
5. "What do the logs say?" A *stop* finding means no full throttle until it is understood.
6. "Is there anything to change?" If a rule proposes something, look at it in the viewer and approve or reject it.
7. Export there. **Correct the checksum**, then flash with your own tool.

The full round is in the [user guide](USER_GUIDE.md).

## Starting from a log

For a person without a bin and XDF. `create_project_from_log` (or `n54tune project from-log "My 335i" log.csv`) reads the ECU version from one MHD log, downloads the matching XDF and the bin
`<ECU>_MapSwitchBase.bin` from [dmacpro91/BMW-XDFs](https://github.com/dmacpro91/BMW-XDFs), and starts a project with them. It knows I8A0S, IJE0S, IKM0S and INA0S, always takes the same state of that repo, and throws away a file that is not byte for byte the expected one.

- **The base bin is not the tune that is in the car.** It has to be flashed first; only logs from after that count.
- **Only for original turbos, injectors and boost sensor, and petrol without added ethanol.** With other or unknown parts the program says not to flash it, and the rules refuse.
- In the base bins of I8A0S, IJE0S and IKM0S the `Fuel Scalar` axes are empty, so the rule `fuel` refuses there. Timing, load and wastegate tables can be read in all four.

## The skill

`/n54tune` in Claude Code starts or continues a round: it finds the project, does the steps that are Claude's and stops at yours. It is in `.claude/skills/n54tune`, so it is there when `claude` runs in the repo.
For every folder, link it once, from the top folder of the repo (and add the server with `--scope user`, as above):

```
mkdir -p ~/.claude/skills && ln -s "$PWD/.claude/skills/n54tune" ~/.claude/skills/n54tune
```

## The MCP tools

| Tool | What it does |
|---|---|
| `list_projects` | all projects, each with its next step |
| `create_project` | starts a project from copies of an XDF and a bin |
| `create_project_from_log` | starts one from a single MHD log: downloads the matching XDF and base bin |
| `project_status` | profile, logs, revisions and the next step |
| `propose_car_profile` | suggests the car's parts and fuel; counts once you confirm it |
| `add_logs` | adds MHD or N54Logger CSV logs |
| `review_logs` | the safety check of the logs |
| `list_pulls` | full-throttle pulls: rpm, gear, boost against target, worst knock |
| `find_tables` | searches the XDF by title |
| `show_table` | the values of one table |
| `run_rule` | runs `timing`, `fuel` or `wgdc`: a proposal, or why not |
| `set_load_target` | your wish for more or less power in one map slot: a proposal, or why not |
| `propose_rollback` | proposes going back to an earlier approved revision |
| `explain` | why a revision changes what it changes, down to one cell |
| `diff_revisions` | what differs between two revisions |
| `judge_last_revision` | whether the last approved revision helped |
| `open_viewer` | opens the viewer in your browser |

None of them approves, rejects, exports, confirms or changes a limit. The guide for the LLM is [docs/LLM_GUIDE.md](LLM_GUIDE.md).

## Command line

`n54tune help` lists all commands, `n54tune <command> --help` the options. The car profile and the logs' revisions are confirmed in the viewer.

| Command | |
|---|---|
| `n54tune project new "My 335i" --xdf car.xdf --bin current.bin` | start a project |
| `n54tune project from-log "My 335i" log.csv` | start from a log alone |
| `n54tune project list`, `n54tune project status` | projects, the next step |
| `n54tune logs add <files or folder>` | add logs |
| `n54tune review` | what the logs say |
| `n54tune run timing` (or `fuel`, `wgdc`) | run a rule |
| `n54tune run load_target --slot 2 --peak-load 150` | ask for a load target |
| `n54tune rollback 0` | propose the way back |
| `n54tune show t314`, `n54tune diff 0 1` | a table, a difference |
| `n54tune view` | the viewer |
| `n54tune approve 1`, `n54tune reject 1`, `n54tune export 1 --to <folder>` | **for a person only**; each asks for a typed sentence in a terminal |
| `n54tune mcp` | the MCP server on stdin/stdout |

With several projects add `-p <name>` (`view` and `project status` take the name directly).

## Where your data is

Projects are in `~/.local/share/n54tune`, or in `$N54TUNE_HOME` if that is set. The XDF and bins are copied there. Logs stay where they are.

The viewer runs on your computer only, and the program itself sends nothing about you or the car anywhere. Its only use of the network: starting from a log downloads two files from GitHub, with `curl`. But what the tools answer (table values, log values, file names, your car's parts) goes to the LLM you use, and so to its provider.

VINs are removed when a log is read. A bin is copied as it is: if it holds a VIN, so do the stored copy and the exported bin. Don't attach bins, XDFs or logs to issues or pull requests.

## Repo layout

| Path | |
|---|---|
| `crates/tune-core` | XDF, tables of a bin, edits, diff, writing a new file |
| `crates/tune-logs` | log reader, filters, pulls |
| `crates/tune-rules` | the rules, hard limits, log review |
| `crates/n54tune` | the program: project store, MCP server, viewer, command line |
| `.claude/skills/n54tune` | the skill `/n54tune` |
| `docs/` | [design](DESIGN.md), [rules](RULES.md), [status](STATUS.md), [user guide](USER_GUIDE.md), [LLM guide](LLM_GUIDE.md) |
| `tools/` | comparisons with real files, pictures of the viewer and the README |

## Tests

```
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked
```

Most run on made-up data. Some checks need private files and skip without them: [docs/DESIGN.md](DESIGN.md), "Checking against real files". What is done: [docs/STATUS.md](STATUS.md).

## Licence

Copyright (C) 2026 bapsespace. GNU General Public License, version 3 only ([LICENSE](../LICENSE)): you may use, change and share it. If you distribute it, changed or not, you must pass on its source under the same licence.
It comes without any warranty.

Not affiliated with BMW, MHD or TunerPro. Their names are used only to say what the program works with.
