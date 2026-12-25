# ECU Tuning Agent N54 (`n54tune`)

An LLM tuning service for the BMW N54 (MHD logs, TunerPro XDF), in Rust: an MCP server and a local viewer. The repo is called
"ECU Tuning Agent N54"; the binary, the main crate and the MCP server are called `n54tune`.

Read `docs/DESIGN.md` first (what it is, the safety rules, the parts), then `docs/STATUS.md` (what is done, known gaps).
The tuning rules and where each number comes from: `docs/RULES.md`. For the LLM that uses the server: `docs/LLM_GUIDE.md`,
the skill `.claude/skills/n54tune` and `llms-install.md`. The README stays short: details go into `docs/REFERENCE.md`.

It runs on Windows, macOS and Linux. The install commands are in `llms-install.md` only; the names of the downloads and the places of the program,
skill and projects are also in `README.md`, `docs/REFERENCE.md` and `docs/USER_GUIDE.md`: change them together.

- Before a change is done: `cargo test --workspace --locked` and `cargo clippy --workspace --all-targets --locked`, both clean.
- Bins, XDFs, logs and anything with a VIN never go into git. Checks against real files read them through environment variables
  (`docs/DESIGN.md`, "Checking against real files"), never write there, and skip, saying so, when they are absent.
- Tuning decisions are code in `tune-rules`, never left to the LLM. A changed limit or rule needs its reason in `docs/RULES.md`.
- No MCP tool may approve, reject, export, confirm or change a limit.
- Working on this repo as an LLM: never run `n54tune approve`, `reject`, `export` or anything with `--override-limits` on a person's
  project. Try things out on a throwaway store: set `N54TUNE_HOME` to an empty folder.
