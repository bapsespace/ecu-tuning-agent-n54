# Status

**Version 0.1.0 works end to end on the author's files. No bin made by it has been flashed or driven.**

| Part | State | How it was checked |
|---|---|---|
| XDF and bin engine | done | against the author's earlier Python program (not published): every table of 3 XDFs in 7 bins, 6,000 edits, 63 diffs, 0 differences (`tools/core_compare.py`) |
| Log reader | done | against the same program: 56 real logs, 3.7 million values, 0 differences (`tools/logs_compare.py`) |
| Rules: timing, fuel, WGDC, load target; review; judge; limits | done | recomputed in independent Python (`tools/rules_compare.py`), property test over random cars |
| Project store, MCP server (16 tools), viewer, CLI | done | live attack tests; one session with a real Claude (Haiku) that set up a project and stopped at the approval |
| Safety review | done | a separate review found 8 groups of holes; all closed, its attacks repeated as tests (`crates/tune-rules/tests/blind.rs`, `crates/n54tune/tests/attack.rs`) |

The comparisons with real files need private files, so only the author can repeat them. The other tests run anywhere, on made-up data.

## Not proven
- Nothing was flashed or driven. Checksums are the flash tool's job.
- Every threshold comes from one modified car, and none was tried on another:
  - A car entered with 17T turbos **and** a built bottom end gets that car's load limit, 195.
  - Any car entered with 17T turbos may also get more wastegate duty, up to 54 points.
  - Every other car gets a load limit of 158 and no added duty.
  - Unknown injectors count as stock and unknown fuel as 95 RON, and the fuel rule still runs. A wrong or missing entry there is not noticed.
- N54Logger logs open, but lack the channels most rules need. No real one is among the tests.
- Not tried in Claude Desktop. The way through the viewer was tried by scripts, not yet by a person in a real tuning round.
- Used on Linux only. The code to open a browser on macOS and Windows exists, but nobody has run it there.
- A misfire counter isn't in MHD logs: its absence is not reported.

## Known gaps
- No rule covers load overshoot at the end of spool, which can set off a rail pressure collapse.
- `docs/RULES.md` section 9 lists the open questions. Until one is answered, its careful default applies.

## Not carried over from the Python program
A2L, the free-hand editor window, raw bin tools, live control, XDF flags and patches, generic CSV logs.
