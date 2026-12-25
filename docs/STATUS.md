# Status

**Version 0.2.0 works end to end.**

| Part | State | How it was checked |
|---|---|---|
| XDF and bin engine | done | against the author's earlier Python program (not published): every table of 3 XDFs in 7 bins, 6,000 edits, 63 diffs, 0 differences (`tools/core_compare.py`) |
| Log reader | done | against the same program: 56 real logs, 3.7 million values, 0 differences (`tools/logs_compare.py`) |
| Rules: timing, fuel, WGDC, load target; review; judge; limits | done | recomputed in independent Python (`tools/rules_compare.py`), property test over random cars |
| Project store, MCP server (17 tools), viewer, CLI | done | live attack tests; one session with a real Claude (Haiku) that set up a project and stopped at the approval |
| Start from a log (fetches XDF and base bin) | built | the real files of all four ECU versions fetched and opened; wrong files, no network and unknown ECUs refused. Built after the safety review, so not part of it |
| Safety review | done | a separate review found 8 groups of holes; all closed, its attacks repeated as tests (`crates/tune-rules/tests/blind.rs`, `crates/n54tune/tests/attack.rs`) |

The comparisons with real files need private files, so only the author can repeat them. The other tests run anywhere, on made-up data.

## Good to know
- Checksums: corrected at export for IKM0S, IJE0S, INA0S and I8A0S, compared with real bins on a computer. Any other bin is left to the flash tool, and the program says so.
- The limits depend on the parts entered:
  - A car entered with 17T turbos **and** a built bottom end gets a load limit of 195.
  - Any car entered with 17T turbos may also get more wastegate duty, up to 54 points.
  - Every other car gets a load limit of 158 and no added duty.
  - Unknown injectors count as stock and unknown fuel as 95 RON, and the fuel rule still runs. A wrong or missing entry there is not noticed.
- N54Logger logs open, but lack the channels most rules need.
- There are downloads for Windows, macOS (Apple silicon and Intel) and Linux. The ones for Windows and macOS are not signed, so the system may warn: [what to do](REFERENCE.md#if-windows-or-macos-warns).
- A misfire counter isn't in MHD logs: its absence is not reported.

## Known gaps
- No rule covers load overshoot at the end of spool, which can set off a rail pressure collapse.
- `docs/RULES.md` section 9 lists the open questions. Until one is answered, its careful default applies.

## Not carried over from the Python program
A2L, the free-hand editor window, raw bin tools, live control, XDF flags and patches, generic CSV logs.
