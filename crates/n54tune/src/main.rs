//! n54tune: tunes a BMW N54 from its bin, XDF and logs. One program: the MCP server, the viewer and a small CLI.
//! See `docs/DESIGN.md`; how a person uses it: `docs/USER_GUIDE.md`; how an LLM does: `docs/LLM_GUIDE.md`.
#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod base;
mod cli;
mod error;
mod logs;
mod mcp;
mod service;
mod store;
mod system;
mod view;

fn main() -> std::process::ExitCode {
    match cli::main() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("n54tune: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}
