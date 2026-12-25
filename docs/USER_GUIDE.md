# User guide

**Experimental, at your own risk. A wrong tune can destroy an engine.**
More in the [reference](REFERENCE.md#read-this-first).

ECU Tuning Agent N54 (the program is called `n54tune`) looks at your MHD logs, works out one careful change to your tune, shows it to you, and writes a new bin when you say yes. You talk to Claude; Claude uses this program. The numbers come from
fixed rules in the program, not from Claude.

You need: the bin that is in the car now, an XDF that fits it, MHD logs (CSV), and your usual flash tool.

**No bin or XDF?** Give Claude one MHD log. The program finds your ECU version and downloads the right files. You then flash the base bin it names, before anything else. Only for cars with the original turbos, injectors and
boost sensor. More: [Starting from a log](REFERENCE.md#starting-from-a-log).

## Install
It runs on Windows, macOS and Linux. Paste this to Claude Code, and it does the rest with you:
```
Read https://raw.githubusercontent.com/bapsespace/ecu-tuning-agent-n54/main/llms-install.md and install it for me, step by step.
```
By hand: [Install](REFERENCE.md#install). If your computer warns about the program: [what to do](REFERENCE.md#if-windows-or-macos-warns). To update, paste the same line again.

## Connect it to Claude
**Claude Code:** the line above does this too. Start a new session and type `/n54tune` to start or continue a round.

**Claude Desktop:** Settings, Developer, Edit Config, then restart it. What to write there: [Connect it to Claude](REFERENCE.md#connect-it-to-claude).

## One full round
1. **Start.** "Start a project for my car. The XDF is ..., the bin in the car is ..." Both are copied; your files are never changed.
2. **Your car.** Claude asks about turbos, pumps, injectors, fuel and so on. "Don't know" counts as original.
   **Do fill in the injectors and the fuel:** unknown injectors count as stock and unknown fuel as 95 RON, and the fuel rule still runs. Enter 17T turbos or a built bottom end only if the car has them: 17T allows more wastegate duty (up to 54 points), both together
   a load of up to 195. Every other car gets load 158 and no added duty.
3. **Logs.** "Add the logs in ~/mhd-logs." On Windows, for example: "in C:\Users\you\mhd-logs." Best are two or three drives with normal cruising and at least three full pulls each.
4. **Confirm.** Claude opens the viewer in your browser. Check the car, and say which revision was in the car. The logs are grouped by the bin name in them: one answer per group, single logs under *One by one*.
   Choose *Leave out* for logs of a bin that is not in this project, and for logs that name no ECU. Until every log has an answer, nothing new is proposed, approved or exported, except less load and the way back.
   Be exact: a log tied to the wrong revision gives a wrong result. If a log you leave out shows a danger, or logs of different bins would land on one revision, the viewer asks first; what you left out stays visible on later revisions.
5. **What the logs say.** *Stop* means: no full throttle until it is understood. *Watch* means: look at it.
6. **A change.** Claude runs the rules in a fixed order: knock (takes timing out, never adds any), fuel, wastegate. If you want more or less power, say so. Often the answer is "no change". That is good news.
7. **Look at it.** The viewer shows what changes and why, each table before, after and as a difference, and a 3D graph you can turn. Changed cells are outlined; click one for its evidence. Below is a pull from the logs behind it.
8. **Approve or reject.** Only you can. If you reject, write why; Claude sees it.
9. **Export.** Choose a folder. A new file is written; an existing one is never replaced. Its checksums are corrected. If that isn't possible for your bin, the program says so, and your flash tool has to do it.
10. **Flash** with your own tool. This program doesn't. If your tool corrects checksums too, let it.
11. **Drive, log, repeat.** Add the new logs and ask how it went. If it got worse, the first offer is the way back.

## Without Claude
In a terminal (on Windows: PowerShell). If `n54tune` is not found, type its full path or add its folder to your `PATH`: [Install](REFERENCE.md#install).
```
n54tune project new "My 335i" --xdf car.xdf --bin current.bin
n54tune logs add mhd-logs                   n54tune review
n54tune run timing                          n54tune run load_target --slot 2 --peak-load 150
n54tune view                                n54tune project status
n54tune show t314                           n54tune diff 0 1
n54tune approve 1                           n54tune export 1 --to .
```
`approve`, `reject` and `export` ask you to type a sentence. With several projects add `-p name`.

**The way back.** `n54tune rollback 0` proposes the values of an earlier revision. If that adds timing, boost or load, a limit forbids it. You can switch the limits off for that one revision with `--override-limits`, for `rollback` and again
for `approve`. It stays marked in red for good.
Such an override covers only what you were shown: if a later log finds something, or more of the same, it needs a new one.

## What it will not do
- Flash, or change the boot part of a bin.
- Add ignition timing. Go above the limits in `docs/RULES.md` for your parts.
- Change more than one kind of thing at a time, or go on before the last change was judged (you can say in the viewer that a revision was never driven).
- Change a cell without enough data.
- See everything: MHD writes about 10 rows a second. A misfire on one cylinder can be missing. No finding is no proof of a healthy engine.
- Work for other engines, or with ethanol.

## Good to know
- **Where it is kept:** `~/.local/share/n54tune` on macOS and Linux, `%USERPROFILE%\.n54tune` on Windows (or the folder in `N54TUNE_HOME`). Copy that folder for a backup. Nothing in it is deleted or rewritten. If a file there was changed from outside, the program says so and stops.
- **Logs stay where they are.** If a confirmed one is moved or changed, nothing new goes on until you put it back, add the same file from its new place (`n54tune logs add`), or leave it out in the viewer. VINs are removed when a log is read. A bin is copied as it is: if it holds a VIN, so do the stored copy and the exported bin.
- **What leaves your computer:** the program itself sends nothing about you or the car (starting from a log downloads two files from GitHub). But what its tools answer (table values, log values, file names, your car's parts) goes to the LLM you use, and so to its provider.
- **The viewer** runs only on your computer and works as long as Claude, or `n54tune view`, runs. The page can only be opened by the program itself.
- **How safe is "only you can approve"?** Claude has no tool for it. But a Claude that may also run commands on your computer, or click in your browser, could do what you can do. Read what it asks to run, and don't allow `n54tune approve`,
  `export` or `--override-limits`. A Claude Desktop without such tools has no way to it.
