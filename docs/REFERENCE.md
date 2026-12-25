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
- **It does not flash.** You do that with your own tool. The export corrects the checksums of the bins it knows ([which ones](#checksums)); for any other it says so, and your flash tool must do it.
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

- Flash, or read from the car.
- Let the LLM write table values, approve, export or change a limit.
- Tune other engines or ethanol blends, or edit tables freely.
- Contain any bins, XDFs or logs. **Best you bring your own:** the bin that is in the car now, an XDF that fits it, and MHD logs. Without a bin and XDF, see [Starting from a log](#starting-from-a-log). The rules find tables by exact title (listed in [docs/RULES.md](RULES.md), section 0.1)
  and refuse when one is missing or has another shape.

## How it works

1. The XDF and bin become a project, as copies. The bin is revision 0.
2. You add logs, and confirm in the viewer what the car is and which revision each log ran on.
3. The rules review the logs, then compute a change or say why not. The result is a proposal: a new revision nobody has approved yet.
4. Hard limits in code check the proposal when it is made, and again when it is exported. Only a person can switch them off for one revision, in a terminal with a typed confirmation. The revision stays marked for good.
5. You approve and export; the exported file gets its checksums corrected. You flash with your own tool, drive and log. Then it starts again at the logs.

The parts and the safety rules are described in [docs/DESIGN.md](DESIGN.md). Every number in the rules and its source is in [docs/RULES.md](RULES.md).

## Install

It runs on Windows, macOS and Linux. **The easy way:** let Claude Code do it, with the line in the [README](../README.md#get-started).

**By hand:** open a terminal (on Windows: PowerShell, from the Start menu) and paste the block for [Windows](../llms-install.md#windows), [macOS](../llms-install.md#macos) or [Linux](../llms-install.md#linux). It downloads the program, checks that the file is the published one, and puts everything in its place. Then [connect it](#connect-it-to-claude).

If you download with your browser instead:

1. Take the file for your computer, and [SHA256SUMS.txt](https://github.com/bapsespace/ecu-tuning-agent-n54/releases/latest/download/SHA256SUMS.txt):

   | Your computer | File |
   |---|---|
   | Windows | [n54tune-windows-x86_64.zip](https://github.com/bapsespace/ecu-tuning-agent-n54/releases/latest/download/n54tune-windows-x86_64.zip) |
   | Mac with Apple silicon (M1 or newer) | [n54tune-macos-arm64.tar.gz](https://github.com/bapsespace/ecu-tuning-agent-n54/releases/latest/download/n54tune-macos-arm64.tar.gz) |
   | Mac with an Intel processor | [n54tune-macos-x86_64.tar.gz](https://github.com/bapsespace/ecu-tuning-agent-n54/releases/latest/download/n54tune-macos-x86_64.tar.gz) |
   | Linux (x86_64) | [n54tune-linux-x86_64.tar.gz](https://github.com/bapsespace/ecu-tuning-agent-n54/releases/latest/download/n54tune-linux-x86_64.tar.gz) |

2. In a terminal, in the folder with the download, work out its checksum. It must be the same as in the line for your file in `SHA256SUMS.txt` (big or small letters don't matter). If it differs, delete the file.
   - Windows: `Get-FileHash n54tune-windows-x86_64.zip`
   - macOS: `shasum -a 256 n54tune-macos-arm64.tar.gz` (or the Intel file)
   - Linux: `sha256sum n54tune-linux-x86_64.tar.gz`
3. Unpack it and copy two files to these places. Make the folders if they are missing.

   | | Windows | macOS and Linux |
   |---|---|---|
   | The program | `%USERPROFILE%\.local\bin\n54tune.exe` | `~/.local/bin/n54tune` |
   | The skill (`skills/n54tune/SKILL.md`) | `%USERPROFILE%\.claude\skills\n54tune\SKILL.md` | `~/.claude/skills/n54tune/SKILL.md` |

**To update,** do the same again: replace the program and the skill, then restart Claude. Your projects stay.

**To use it in a terminal,** type its full path, as in the table (in PowerShell: `& "$env:USERPROFILE\.local\bin\n54tune.exe" help`). For the short name `n54tune`, add its folder to your `PATH`. On Windows: search the Start menu for "environment variables", open the ones for your account, and add `%USERPROFILE%\.local\bin` to `Path`. Many Linux systems have `~/.local/bin` there already.

## If Windows or macOS warns

The programs for Windows and macOS are not signed. So the system may warn, mostly about files you downloaded with a browser. Whether you trust this file is your decision. First check that the file came from this repo and that its checksum is right. Then allow this one file. **Leave SmartScreen, Gatekeeper and your antivirus switched on.**

**Windows,** "Windows protected your PC": click *More info*, then *Run anyway*.

If *Smart App Control* blocks it (Windows 11), there is no way to allow a single program. Leave it switched on, and use `n54tune` on another computer.

**macOS,** a message that Apple could not check the program, or that the developer is unknown:

1. Close the message. Don't move the file to the Bin.
2. Open *System Settings*, *Privacy & Security*, and scroll down to *Security*.
3. Click *Open Anyway* beside `n54tune`. The button is there for about an hour after you tried to open it.
4. Enter your login password, and start the program again.

On a computer from work or school, these buttons may be missing. Then ask the people who look after it.

## Build it yourself

You need [git](https://git-scm.com), a current stable [Rust](https://rustup.rs) and your system's build tools:

- **Windows:** the Visual C++ build tools and a Windows SDK. The Rust installer offers to install them if they are missing. In the Visual Studio installer they are called "Desktop development with C++".
- **macOS:** the Xcode command line tools: `xcode-select --install`.
- **Linux:** a C compiler and linker, for example the package `build-essential` on Debian, Ubuntu and Mint.

Then the same three lines everywhere:

```
git clone https://github.com/bapsespace/ecu-tuning-agent-n54
cd ecu-tuning-agent-n54
cargo build --release --locked
```

The program is then `target/release/n54tune` (Windows: `target\release\n54tune.exe`). Copy it and `.claude/skills/n54tune/SKILL.md` to the places in the table [above](#install), or use it from the repo folder:

- **macOS and Linux:** start `claude` in the top folder of the repo. It reads `.mcp.json` and asks whether to use the server. From a subfolder the server does not start.
- **Windows:** `.mcp.json` names the program without `.exe`. Give Claude Code the full name instead, once, in PowerShell in the top folder of the repo. In this folder it then comes before the entry in `.mcp.json`:
  ```powershell
  claude mcp add --scope local n54tune '--' "$PWD\target\release\n54tune.exe" mcp
  ```

On Windows, close Claude and the viewer before you build again: a running program can't be replaced.

## Connect it to Claude

**Claude Code,** for every folder. On macOS and Linux:

```bash
claude mcp add --scope user n54tune -- "$HOME/.local/bin/n54tune" mcp
```

On Windows, in PowerShell:

```powershell
claude mcp add --scope user n54tune '--' "$env:USERPROFILE\.local\bin\n54tune.exe" mcp
```

**Claude Desktop.** Settings, Developer, Edit Config, add this with the real full path, and restart:

```json
{
  "mcpServers": {
    "n54tune": {
      "command": "/home/NAME/.local/bin/n54tune",
      "args": ["mcp"]
    }
  }
}
```

On a Mac the path starts with `/Users/NAME/`. On Windows it is `"C:\\Users\\NAME\\.local\\bin\\n54tune.exe"`, with every backslash written twice.

Other MCP clients that start a server over stdio work the same way with `n54tune mcp`.

## A first session

In Claude Code type `/n54tune`, or just say:

1. "Start a project for my 335i. The XDF is `/path/car.xdf`, the bin in the car is `/path/current.bin`." On Windows a path looks like `C:\Users\you\car.xdf`.
2. Answer the questions about turbos, pumps, injectors, fuel and so on. "Don't know" counts as stock, so do find out the injectors and the fuel.
3. "Add the logs in `/path/logs`." Best are two or three drives, each with normal cruising and at least three full pulls.
4. The viewer opens. Confirm the car, and which revision each group of logs ran on. Be exact: a log tied to the wrong revision gives a wrong result.
5. "What do the logs say?" A *stop* finding means no full throttle until it is understood.
6. "Is there anything to change?" If a rule proposes something, look at it in the viewer and approve or reject it.
7. Export there. Read what it says about the checksums, then flash with your own tool.

The full round is in the [user guide](USER_GUIDE.md).

## Starting from a log

For a person without a bin and XDF. `create_project_from_log` (or `n54tune project from-log "My 335i" log.csv`) reads the ECU version from one MHD log, downloads the matching XDF and the bin
`<ECU>_MapSwitchBase.bin` from [dmacpro91/BMW-XDFs](https://github.com/dmacpro91/BMW-XDFs), and starts a project with them. It knows I8A0S, IJE0S, IKM0S and INA0S, always takes the same state of that repo, and throws away a file that is not byte for byte the expected one.

- **The base bin is not the tune that is in the car.** It has to be flashed first; only logs from after that count.
- **Only for original turbos, injectors and boost sensor, and petrol without added ethanol.** With other or unknown parts the program says not to flash it, and the rules refuse.
- In the base bins of I8A0S, IJE0S and IKM0S the `Fuel Scalar` axes are empty, so the rule `fuel` refuses there. Timing, load and wastegate tables can be read in all four.

## Checksums

An ECU bin holds checksums over its own contents, and an edited table makes some of them wrong. The export corrects those of the map and the program: a CRC and a sum in each.

- **Which bins:** full 2 MB bins of IKM0S, IJE0S, INA0S and I8A0S. For anything else the file is written as you approved it, and the program tells you that your flash tool must correct the checksums.
- **The boot part** is only checked, never changed. If one of its checksums is wrong, the program corrects nothing and tells you: the bin may be damaged. Some bins come without a boot part; then it says that this part was not checked.
- **The revision you approve stays as it is.** Only the exported file has the corrected checksums.
- **It does not look at signatures,** and right checksums say nothing about whether the tune is good.

## The skill

`/n54tune` in Claude Code starts or continues a round: it finds the project, does the steps that are Claude's and stops at yours. [Installing](#install) puts a copy at `~/.claude/skills/n54tune/SKILL.md` (Windows: `%USERPROFILE%\.claude\skills\n54tune\SKILL.md`), so it is there in every folder. Replace it when you update the program.

It is also in the repo, in `.claude/skills/n54tune`, so it is there when `claude` runs in the repo folder.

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

`n54tune help` lists all commands, `n54tune <command> --help` the options. If the short name is not found, see [Install](#install). The car profile and the logs' revisions are confirmed in the viewer.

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

| | Projects are in |
|---|---|
| Windows | `%USERPROFILE%\.n54tune` |
| macOS and Linux | `~/.local/share/n54tune` |

If the environment variable `N54TUNE_HOME` is set, they are in that folder instead. The XDF and bins are copied there. Logs stay where they are.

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
