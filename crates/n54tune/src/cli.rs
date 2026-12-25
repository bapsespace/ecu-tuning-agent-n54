//! The command line. What only a person may do asks for a typed confirmation on a real terminal.

use std::io::{IsTerminal, Write};
use std::sync::Arc;

use clap::{Parser, Subcommand};
use serde_json::json;
use tune_logs::scrub;
use tune_rules::{Status, Violation, Wish};

use crate::error::{refuse, Error, Result};
use crate::logs::left_out;
use crate::mcp;
use crate::service::{grouped, next_step, Broken, Person, Proposed, Service};
use crate::store::{Actor, Override, Project, Store};
use crate::system::{self, HERE};
use crate::view::{Opened, Viewer};

/// Tunes a BMW N54 (MSD80/81) from its bin, XDF and MHD logs. It does not flash.
#[derive(Parser)]
#[command(name = "n54tune", version)]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// The MCP server on stdin/stdout, for Claude and other LLM programs
    Mcp,
    /// Open the viewer in the browser: look at changes, approve, export
    View {
        /// Project id or name
        project: Option<String>,
    },
    /// Projects
    #[command(subcommand)]
    Project(ProjectCommand),
    /// Logs
    #[command(subcommand)]
    Logs(LogsCommand),
    /// What the logs say: knock, lean, rail pressure and so on
    Review {
        /// Project id or name
        #[arg(short, long)]
        project: Option<String>,
    },
    /// Run a rule on the current revision; it makes a proposal or says why not
    Run {
        /// timing, fuel, wgdc or load_target
        rule: String,
        /// load_target: map slot, 1 to 4
        #[arg(long)]
        slot: Option<u8>,
        /// load_target: highest load in %
        #[arg(long)]
        peak_load: Option<f64>,
        /// load_target: the same as gauge boost
        #[arg(long)]
        boost_psi: Option<f64>,
        /// Project id or name
        #[arg(short, long)]
        project: Option<String>,
    },
    /// Propose to go back to an earlier approved revision
    Rollback {
        /// Revision to go back to (0 = the first bin)
        to: u32,
        /// Propose it even if it breaks hard limits; asks for a typed confirmation
        #[arg(long)]
        override_limits: bool,
        /// Project id or name
        #[arg(short, long)]
        project: Option<String>,
    },
    /// Show a table
    Show {
        /// Id (t314) or exact title
        table: String,
        /// Revision (default: the current one)
        #[arg(short, long)]
        revision: Option<u32>,
        /// Rows, like 3-8
        #[arg(long)]
        rows: Option<String>,
        /// Columns, like 0-5
        #[arg(long)]
        cols: Option<String>,
        /// Project id or name
        #[arg(short, long)]
        project: Option<String>,
    },
    /// What differs between two revisions
    Diff {
        /// Revision before
        from: u32,
        /// Revision after
        to: u32,
        /// Project id or name
        #[arg(short, long)]
        project: Option<String>,
    },
    /// Approve a proposal (asks for a typed confirmation)
    Approve {
        /// Revision
        revision: u32,
        /// Approve although it breaks hard limits; stays marked on the revision for good
        #[arg(long)]
        override_limits: bool,
        /// Project id or name
        #[arg(short, long)]
        project: Option<String>,
    },
    /// Turn a proposal down (asks for a typed confirmation)
    Reject {
        /// Revision
        revision: u32,
        /// Why
        #[arg(long, default_value = "")]
        note: String,
        /// Project id or name
        #[arg(short, long)]
        project: Option<String>,
    },
    /// Write the approved revision as a new bin (asks for a typed confirmation)
    Export {
        /// Revision
        revision: u32,
        /// Folder to write into
        #[arg(long)]
        to: String,
        /// File name (default: made from the project)
        #[arg(long)]
        name: Option<String>,
        /// Export although it breaks hard limits; stays marked on the revision for good
        #[arg(long)]
        override_limits: bool,
        /// Project id or name
        #[arg(short, long)]
        project: Option<String>,
    },
}

#[derive(Subcommand)]
enum ProjectCommand {
    /// Start a project
    New {
        /// Short name
        name: String,
        /// The XDF
        #[arg(long)]
        xdf: String,
        /// The bin that is in the car now
        #[arg(long)]
        bin: String,
    },
    /// Start a project from one MHD log: fetches the matching XDF and base bin
    FromLog {
        /// Short name
        name: String,
        /// An MHD log (CSV) of this car
        log: String,
    },
    /// All projects
    List,
    /// One project and its next step
    Status {
        /// Project id or name
        project: Option<String>,
    },
}

#[derive(Subcommand)]
enum LogsCommand {
    /// Add CSV files, or a folder of them
    Add {
        /// Files or folders
        #[arg(required = true)]
        paths: Vec<String>,
        /// The revision they ran on; confirm it in the viewer
        #[arg(short, long)]
        revision: Option<u32>,
        /// Project id or name
        #[arg(short, long)]
        project: Option<String>,
    },
}

fn say(text: &str) {
    // a closed pipe (`| head`) is no error
    let _ = writeln!(std::io::stdout(), "{}", scrub(text).trim_end());
}

fn red(text: &str) -> String {
    if std::io::stdout().is_terminal() && system::shows_colours(HERE, system::env) {
        format!("\x1b[1;31m{text}\x1b[0m")
    } else {
        text.into()
    }
}

/// Shows what is about to happen and waits for the exact words. The only way to a `Person` on the command line.
fn confirm(what: &str, words: &str) -> Result<Person> {
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return refuse("this needs a person at a terminal: run it there yourself, without a pipe, or use the viewer (`n54tune view`)");
    }
    say(what);
    let _ = write!(std::io::stdout(), "Type \"{words}\" to go on: ");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).map_err(|e| Error::Io("can't read the terminal".into(), e))?;
    if line.trim() != words {
        return refuse("not confirmed, nothing was done");
    }
    Ok(Person::in_terminal())
}

/// A terminal path as the user means it: relative to where they are.
fn here(path: &str) -> Result<String> {
    let path = system::unquoted(HERE, path);
    if system::below_home(HERE, path).is_some() {
        return Ok(path.into());
    }
    let full = std::path::absolute(path).map_err(|e| Error::Io("can't use this path".into(), e))?;
    Ok(full.to_string_lossy().into_owned())
}

fn broken_text(all: &[Broken]) -> String {
    limits_text(all.iter().map(|b| &b.limit))
}

fn limits_text<'a>(all: impl Iterator<Item = &'a Violation>) -> String {
    grouped(all.map(|v| v.what.as_str()), 20).iter().map(|l| red(&format!("  ! {l}")) + "\n").collect()
}

fn over_text(o: &Override) -> String {
    grouped(o.what.iter().map(String::as_str), 10).join("; ")
}

fn status_text(p: &Project) -> String {
    let mut s = format!(
        "{} ({}), ECU {}, current revision r{}, {} log(s), car profile {}\n",
        p.name,
        p.id,
        p.ecu.as_deref().unwrap_or("unknown"),
        p.head,
        p.logs.len(),
        match (&p.profile, &p.profile_suggested) {
            (_, Some(_)) => "to be confirmed",
            (Some(_), _) => "confirmed",
            _ => "unknown (counts as stock)",
        }
    );
    for r in &p.revisions {
        s += &format!("  r{} {}: {}\n", r.proposal.rev, r.state.word(), r.proposal.summary);
        if let Some(o) = &r.over {
            s += &(red(&format!("     LIMITS SWITCHED OFF by a person: {}", over_text(o))) + "\n");
        }
    }
    s + &format!("Next: {}", next_step(p).for_person)
}

fn proposed_text(p: &Proposed) -> String {
    let mut s = match (p.revision, p.status) {
        (Some(r), _) => format!("r{r} proposed ({} cells). {}\n", p.cells, p.summary),
        (None, Status::NoChange) => format!("Nothing to change. {}\n", p.summary),
        (None, _) => format!("Not proposed. {}\n", p.summary),
    };
    s += &limits_text(p.violations.iter());
    for n in &p.notes {
        s += &format!("  - {n}\n");
    }
    if p.revision.is_some() {
        s += "Look at it and decide in the viewer: n54tune view";
    }
    s
}

fn runtime() -> Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|e| Error::Io("can't start".into(), e))
}

fn view(service: Arc<Service>, project: Option<String>) -> Result<()> {
    let page = match project {
        Some(p) => format!("#/p/{}", service.store.find(Some(&p))?.id),
        None => String::new(),
    };
    runtime()?.block_on(async {
        let viewer = Viewer::start(service).await?;
        // the address opens the session, so it only ever goes to a person's terminal
        let terminal = std::io::stdout().is_terminal();
        match viewer.open(&page)? {
            Opened::Yes => say("The viewer is open in your browser. Keep this running; Ctrl+C ends it."),
            _ if terminal => {
                let address = viewer.start_address(&page)?;
                let _ = writeln!(
                    std::io::stdout(),
                    "Open this in your browser (works once, for 2 minutes):\n{address}\nKeep this running; Ctrl+C ends it."
                );
            }
            _ => say("The viewer runs, but no browser was opened. Its address is shown on a terminal only."),
        }
        std::future::pending::<()>().await;
        Ok(())
    })
}

/// The program.
pub fn main() -> Result<()> {
    let args = Args::parse();
    let service = Arc::new(Service::new(Store::open_default()?));
    let s = &service;
    match args.command {
        Command::Mcp => return runtime()?.block_on(mcp::serve(service)),
        Command::View { project } => return view(service, project),
        Command::Project(ProjectCommand::New { name, xdf, bin }) => {
            let (p, notes) = s.create(&name, &here(&xdf)?, &here(&bin)?)?;
            for n in notes {
                say(&format!("Note: {n}"));
            }
            say(&status_text(&p));
        }
        Command::Project(ProjectCommand::FromLog { name, log }) => {
            let (p, notes, ecu, bin) = s.create_from_log(&name, &here(&log)?)?;
            say(&format!("ECU {ecu}. Files from {}", crate::base::SOURCE));
            for n in notes {
                say(&format!("Note: {n}"));
            }
            say(&format!("Base bin to flash first, only with the original turbos, injectors and boost sensor: {}", bin.display()));
            say(&status_text(&p));
        }
        Command::Project(ProjectCommand::List) => {
            for id in s.store.ids()? {
                match s.store.load(&id) {
                    Ok(p) => say(&format!("{id}: {} (r{}, {} logs). Next: {}", p.name, p.head, p.logs.len(), next_step(&p).for_person)),
                    Err(e) => say(&red(&format!("{id}: {e}"))),
                }
            }
        }
        Command::Project(ProjectCommand::Status { project }) => say(&status_text(&s.store.find(project.as_deref())?)),
        Command::Logs(LogsCommand::Add { paths, revision, project }) => {
            let paths = paths.iter().map(|p| here(p)).collect::<Result<Vec<_>>>()?;
            let a = s.add_logs(project.as_deref(), &paths, revision, Actor::Cli)?;
            say(&a.lines.join("\n"));
            if a.lines.len() > 20 && !a.special.is_empty() {
                say(&format!("Worth a look:\n{}", a.special.join("\n")));
            }
            say(&format!("Next: {}", next_step(&a.project).for_person));
        }
        Command::Review { project } => say(&mcp::text(s, "review_logs", json!({ "project": project }))?),
        Command::Run { rule, slot, peak_load, boost_psi, project } => {
            let wish = match (slot, peak_load, boost_psi) {
                (None, None, None) => None,
                (Some(slot @ 1..=4), load, boost) if load.is_some() != boost.is_some() => Some(Wish { slot, peak_load, boost_psi }),
                _ => return refuse("a wish is --slot 1 to 4 and one of --peak-load and --boost-psi"),
            };
            say(&proposed_text(&s.run_rule(project.as_deref(), &rule, wish, Actor::Cli)?));
        }
        Command::Rollback { to, override_limits, project } => {
            let first = s.rollback(project.as_deref(), to, Actor::Cli, None)?;
            if first.violations.is_empty() || !override_limits {
                say(&proposed_text(&first));
            } else {
                let what = format!("Going back to r{to} breaks these limits:\n{}", limits_text(first.violations.iter()));
                let who = confirm(&what, &format!("propose r{to} against the limits"))?;
                say(&proposed_text(&s.rollback(project.as_deref(), to, Actor::Cli, Some(who))?));
            }
        }
        Command::Show { table, revision, rows, cols, project } => say(&mcp::text(
            s,
            "show_table",
            json!({ "project": project, "table": table, "revision": revision, "rows": rows, "cols": cols }),
        )?),
        Command::Diff { from, to, project } => {
            say(&mcp::text(s, "diff_revisions", json!({ "project": project, "from": from, "to": to }))?);
        }
        Command::Approve { revision, override_limits, project } => {
            let l = s.load(project.as_deref())?;
            let r = l.p.revision(revision)?;
            if let Some(why) = l.logs_first(revision)? {
                return refuse(format!("not approved, first the logs: {why}"));
            }
            let broken = l.left(revision)?;
            let mut what = format!("{} r{revision}: {}\n{} cell(s) change.\n", l.p.name, r.proposal.summary, r.proposal.edits.len());
            if !broken.is_empty() {
                what += &format!("It breaks {} hard limit(s):\n{}", broken.len(), broken_text(&broken));
                if !override_limits {
                    say(&what);
                    return refuse("not approved. A person can switch the limits off for this revision with --override-limits; that stays marked for good");
                }
            }
            for x in left_out(&l.p) {
                what += &(red(&format!("Left out by a person although it blocks something: {x}")) + "\n");
            }
            let (id, bin) = (l.p.id.clone(), r.proposal.bin.clone());
            let words = if broken.is_empty() { format!("approve r{revision}") } else { format!("approve r{revision} against the limits") };
            let who = confirm(&what, &words)?;
            let p = s.approve(who, &id, revision, &bin, Service::override_of(&broken))?;
            say(&status_text(&p));
        }
        Command::Reject { revision, note, project } => {
            let p = s.store.find(project.as_deref())?;
            let r = p.revision(revision)?;
            let who = confirm(&format!("{} r{revision}: {}", p.name, r.proposal.summary), &format!("reject r{revision}"))?;
            say(&status_text(&s.reject(who, &p.id, revision, &note)?));
        }
        Command::Export { revision, to, name, override_limits, project } => {
            let l = s.load(project.as_deref())?;
            let r = l.p.revision(revision)?;
            if let Some(why) = l.logs_first(revision)? {
                return refuse(format!("not exported, first the logs: {why}"));
            }
            let broken = l.left(revision)?;
            let checksums = l.for_export(revision)?.1;
            let mut what = format!("Write {} r{revision} into {to}.\n", l.p.name);
            what += &(if checksums.ok { checksums.text } else { red(&checksums.text) } + "\n");
            if let Some(o) = &r.over {
                what += &(red(&format!("LIMITS WERE SWITCHED OFF for it: {}", over_text(o))) + "\n");
            }
            if !broken.is_empty() {
                what += &format!("It breaks {} hard limit(s):\n{}", broken.len(), broken_text(&broken));
                if !override_limits {
                    say(&what);
                    return refuse("not exported. A person can switch the limits off with --override-limits; that stays marked for good");
                }
            }
            let words = if broken.is_empty() { format!("export r{revision}") } else { format!("export r{revision} against the limits") };
            let who = confirm(&what, &words)?;
            let (path, checksums) = s.export(who, &l.p.id, revision, &here(&to)?, name.as_deref(), Service::override_of(&broken))?;
            say(&format!("Written: {}\n{}", path.display(), checksums.text));
        }
    }
    Ok(())
}
