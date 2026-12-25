//! What differs between Linux, macOS and Windows. The decisions are functions of the system and its environment
//! values, so the tests check all three on any of them.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A system this program runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    /// Linux and other Unix systems.
    Linux,
    /// macOS.
    Mac,
    /// Windows 10 and later.
    Windows,
}

/// The system this program was built for.
pub const HERE: Os = if cfg!(windows) {
    Os::Windows
} else if cfg!(target_os = "macos") {
    Os::Mac
} else {
    Os::Linux
};

/// An environment value; an empty one counts as not set.
pub fn env(name: &str) -> Option<OsString> {
    std::env::var_os(name).filter(|v| !v.is_empty())
}

/// The variable that names the person's own folder.
fn home_name(os: Os) -> &'static str {
    if os == Os::Windows { "USERPROFILE" } else { "HOME" }
}

/// Where the projects are kept, or why there is no place for them.
/// On Windows not in AppData: a program from the store gets a private copy of that, so others would not see the projects.
pub fn store_folder(os: Os, env: impl Fn(&str) -> Option<OsString>) -> Result<PathBuf, String> {
    if let Some(own) = env("N54TUNE_HOME") {
        return Ok(PathBuf::from(own));
    }
    let name = home_name(os);
    let home = env(name).ok_or_else(|| format!("neither N54TUNE_HOME nor {name} is set, so there is no place for the projects"))?;
    Ok(PathBuf::from(home).join(if os == Os::Windows { ".n54tune" } else { ".local/share/n54tune" }))
}

/// A path as it was typed or pasted, without what does not belong to it. "Copy as path" on Windows puts it in quotes, and
/// `"C:\My folder\"` in a command line leaves one at the end. No file name on Windows holds a quote; elsewhere one may.
pub fn unquoted(os: Os, text: &str) -> &str {
    if os == Os::Windows { text.trim().trim_matches('"').trim() } else { text }
}

/// What follows `~/` (on Windows also `~\`).
pub fn below_home(os: Os, text: &str) -> Option<&str> {
    text.strip_prefix("~/").or_else(|| text.strip_prefix("~\\").filter(|_| os == Os::Windows))
}

/// `~/x` and full paths; `None` for anything else, which depends on where the program was started.
pub fn full_path(os: Os, text: &str, env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let text = unquoted(os, text.trim());
    let path = match (below_home(os, text), env(home_name(os))) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => PathBuf::from(text),
    };
    is_full(os, &path.to_string_lossy()).then_some(path)
}

fn is_full(os: Os, path: &str) -> bool {
    match (os, path.as_bytes()) {
        // `C:x` and `\x` depend on the current folder and drive
        (Os::Windows, [drive, b':', b'\\' | b'/', ..]) => drive.is_ascii_alphabetic(),
        // nor `\\server\x`: opening one contacts that server and may hand it the person's login, and an LLM may name the path
        (Os::Windows, _) => false,
        (_, bytes) => bytes.first() == Some(&b'/'),
    }
}

/// How a full path starts here, for messages.
pub fn full_path_hint(os: Os) -> &'static str {
    if os == Os::Windows { r"starting with a drive like C:\ or with ~\; a network folder needs a drive letter first" } else { "starting with / or ~/" }
}

/// Windows' answer to "the real path" starts with `\\?\`. Without it people and other programs know the path again.
/// It stays where the path needs it: too long, or a name Windows would otherwise read as something else.
pub fn without_prefix(path: &str) -> String {
    let short = match path.strip_prefix(r"\\?\") {
        Some(rest) if rest.starts_with(r"UNC\") => format!(r"\\{}", &rest[4..]),
        Some(rest) if is_full(Os::Windows, rest) => rest.to_string(),
        _ => return path.into(),
    };
    let plain = |part: &str| !part.ends_with(['.', ' ']) && !is_device(part);
    if short.len() < 240 && short.split('\\').all(plain) { short } else { path.into() }
}

/// Does Windows take this name, with any ending, for a device?
pub fn is_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end().to_ascii_uppercase();
    let port = |s: &str| {
        let mut n = s.chars();
        matches!((n.next(), n.next()), (Some('0'..='9' | '¹' | '²' | '³'), None))
    };
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT")).is_some_and(port)
}

/// Why a new file can't have this name. The same everywhere: the bin may be flashed from a Windows computer, and there
/// `a:b.bin` would be written into the file `a`.
pub fn bad_file_name(name: &str) -> Option<&'static str> {
    if name.starts_with('.') || name.contains(['/', '\\', '\n']) {
        return Some("give a plain file name, without a folder");
    }
    if name.contains([':', '*', '?', '"', '<', '>', '|']) || name.ends_with(['.', ' ']) {
        return Some("this file name does not work on Windows: leave out : * ? \" < > | and a dot or space at the end");
    }
    is_device(name).then_some("Windows keeps this name for itself (like CON, NUL, COM1); choose another file name")
}

/// Does a terminal here show colours? The old Windows console prints the codes as rubbish; newer ones say who they are.
pub fn shows_colours(os: Os, env: impl Fn(&str) -> Option<OsString>) -> bool {
    os != Os::Windows || env("WT_SESSION").is_some() || env("TERM").is_some_and(|t| t != "dumb") || env("ConEmuANSI").is_some_and(|v| v == "ON")
}

/// A program that belongs to Windows, by its full path, so that one of the same name lying elsewhere is never started.
fn of_windows(name: &str, env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    env("SystemRoot").map(|root| PathBuf::from(root).join("System32").join(name))
}

/// The curl to run.
fn curl_program(os: Os, env: impl Fn(&str) -> Option<OsString>, is_there: impl Fn(&Path) -> bool) -> PathBuf {
    let own = if os == Os::Windows { of_windows("curl.exe", env).filter(|p| is_there(p)) } else { None };
    own.unwrap_or_else(|| "curl".into())
}

/// The program that opens an address in the browser, and what comes before the address.
fn browser_program(os: Os, env: impl Fn(&str) -> Option<OsString>) -> (PathBuf, &'static [&'static str]) {
    match os {
        Os::Linux => ("xdg-open".into(), &[]),
        Os::Mac => ("open".into(), &[]),
        Os::Windows => (of_windows("rundll32.exe", env).unwrap_or_else(|| "rundll32".into()), &["url.dll,FileProtocolHandler"]),
    }
}

/// curl, without a window of its own.
pub fn curl() -> Command {
    quiet(stand_in("curl").unwrap_or_else(|| curl_program(HERE, env, Path::is_file)))
}

/// Opens the address that is added to it in the person's browser.
pub fn browser() -> Command {
    if let Some(program) = stand_in("browser") {
        return quiet(program);
    }
    let (program, first) = browser_program(HERE, env);
    let mut c = quiet(program);
    c.args(first);
    c
}

/// Started by a desktop app, this program has no console, and Windows would open one for each program it runs.
fn quiet(program: PathBuf) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

// The integration tests on Windows need programs of their own in place of curl and the browser; elsewhere PATH does it.
// Whoever names the browser gets the viewer's address, so this must never be in a program that people use.
#[cfg(all(feature = "stand-ins", not(debug_assertions)))]
compile_error!("the feature `stand-ins` is for tests only, never for a release build");

/// `<name>.cmd` in the folder `N54TUNE_TEST_STAND_INS`; only in a debug build with the feature `stand-ins`.
#[cfg(all(windows, feature = "stand-ins"))]
fn stand_in(name: &str) -> Option<PathBuf> {
    let path = PathBuf::from(env("N54TUNE_TEST_STAND_INS")?).join(format!("{name}.cmd"));
    path.is_file().then_some(path)
}

#[cfg(not(all(windows, feature = "stand-ins")))]
fn stand_in(_: &str) -> Option<PathBuf> {
    None
}

/// Renames. On Windows a virus scanner or the search index may hold a new file for a moment: waits up to two seconds.
pub fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    // access denied, sharing violation, lock violation
    let held = |e: &std::io::Error| HERE == Os::Windows && matches!(e.raw_os_error(), Some(5 | 32 | 33)) && !to.is_dir();
    for _ in 0..40 {
        match std::fs::rename(from, to) {
            Err(e) if held(&e) => std::thread::sleep(std::time::Duration::from_millis(50)),
            done => return done,
        }
    }
    std::fs::rename(from, to)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set<'a>(all: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        |name| all.iter().find(|(n, _)| *n == name).map(|(_, v)| v.into())
    }

    /// `join` writes the separator of the system the test runs on.
    fn text(p: &Path) -> String {
        p.to_string_lossy().replace('\\', "/")
    }

    #[test]
    fn the_store() {
        let at = |os, vars: &[(&str, &str)]| store_folder(os, set(vars)).map(|p| text(&p));
        for os in [Os::Linux, Os::Mac] {
            assert_eq!(at(os, &[("HOME", "/home/a")]).unwrap(), "/home/a/.local/share/n54tune");
            assert!(at(os, &[("USERPROFILE", "/x")]).unwrap_err().contains("HOME"));
        }
        // HOME on Windows is Git Bash's and may be another place: never used
        let vars = [("HOME", "/c/a"), ("LOCALAPPDATA", r"C:\Users\a\AppData\Local"), ("USERPROFILE", r"C:\Users\a")];
        assert_eq!(at(Os::Windows, &vars).unwrap(), "C:/Users/a/.n54tune");
        assert!(at(Os::Windows, &vars[..2]).unwrap_err().contains("USERPROFILE"));
        for os in [Os::Linux, Os::Mac, Os::Windows] {
            assert_eq!(at(os, &[("N54TUNE_HOME", "/s"), ("HOME", "/h"), ("USERPROFILE", "/u")]).unwrap(), "/s");
        }
    }

    #[test]
    fn full_paths() {
        let vars = [("HOME", "/home/a"), ("USERPROFILE", r"C:\Users\a")];
        let at = |os, t: &str| full_path(os, t, set(&vars)).map(|p| text(&p));
        for (typed, want) in [
            (r"C:\x\y.csv", Some("C:/x/y.csv")),
            ("c:/x/y.csv", Some("c:/x/y.csv")),
            (r#" "C:\My logs\y.csv" "#, Some("C:/My logs/y.csv")),
            (r#"C:\My logs""#, Some("C:/My logs")),
            (r"~\Desktop\y.csv", Some("C:/Users/a/Desktop/y.csv")),
            ("~/Desktop/y.csv", Some("C:/Users/a/Desktop/y.csv")),
            (r#""~\y.csv""#, Some("C:/Users/a/y.csv")),
            (r"\\nas\logs\y.csv", None),
            ("//nas/logs/y.csv", None),
            (r"\\?\UNC\nas\logs\y.csv", None),
            (r"\\.\pipe\x", None),
            (r"C:y.csv", None),
            (r"\y.csv", None),
            ("/etc/passwd", None),
            ("y.csv", None),
            ("1:/x", None),
            ("", None),
            ("\"", None),
        ] {
            assert_eq!(at(Os::Windows, typed).as_deref(), want, "{typed}");
        }
        for os in [Os::Linux, Os::Mac] {
            assert_eq!(at(os, " ~/y.csv ").unwrap(), "/home/a/y.csv");
            assert_eq!(at(os, "/x/a\"").unwrap(), "/x/a\"");
            for no in [r"C:\x", r"~\x", "\"/x\"", "x", ""] {
                assert_eq!(at(os, no), None, "{no}");
            }
            assert_eq!(full_path(os, "~/x", set(&[])), None);
        }
    }

    #[test]
    fn real_paths_are_shown_plainly() {
        for (from, to) in [
            (r"\\?\C:\logs\a.csv", r"C:\logs\a.csv"),
            (r"\\?\UNC\nas\logs\a.csv", r"\\nas\logs\a.csv"),
            (r"C:\logs\a.csv", r"C:\logs\a.csv"),
            ("/logs/a.csv", "/logs/a.csv"),
            (r"\\?\C:\logs.\a.csv", r"\\?\C:\logs.\a.csv"),
            (r"\\?\C:\aux\a.csv", r"\\?\C:\aux\a.csv"),
            (r"\\?\Volume{1}\a.csv", r"\\?\Volume{1}\a.csv"),
        ] {
            assert_eq!(without_prefix(from), to);
        }
        let long = format!(r"\\?\C:\{}\a.csv", "x".repeat(250));
        assert_eq!(without_prefix(&long), long);
    }

    #[test]
    fn file_names() {
        for good in ["IKM0S_car_r1.bin", "My tune, stage 1.bin", "console.bin", "com10.bin", "common.bin", "é.bin"] {
            assert_eq!(bad_file_name(good), None, "{good}");
        }
        for bad in [
            "../x.bin", r"a\b.bin", ".x", "a:b.bin", "a*.bin", "a?.bin", "\"a\".bin", "<a>.bin", "a|b.bin", "a.bin.", "a.bin ", "CON.bin",
            "con", "nul.x.bin", "Com1.bin", "LPT9.bin", "COM¹.bin", "aux .bin", "CONIN$.bin",
        ] {
            assert!(bad_file_name(bad).is_some(), "{bad}");
        }
    }

    #[test]
    fn programs() {
        let vars = [("SystemRoot", r"C:\Windows")];
        let curl = |os, there| text(&curl_program(os, set(&vars), |_| there));
        assert_eq!(curl(Os::Windows, true), "C:/Windows/System32/curl.exe");
        assert_eq!(curl(Os::Windows, false), "curl");
        assert_eq!((curl(Os::Linux, true), curl(Os::Mac, true)), ("curl".into(), "curl".into()));
        let browser = |os| (text(&browser_program(os, set(&vars)).0), browser_program(os, set(&vars)).1.len());
        assert_eq!(browser(Os::Windows), ("C:/Windows/System32/rundll32.exe".into(), 1));
        assert_eq!(browser(Os::Mac), ("open".into(), 0));
        assert_eq!(browser(Os::Linux), ("xdg-open".into(), 0));
    }

    #[test]
    fn colours() {
        assert!(shows_colours(Os::Linux, set(&[])) && shows_colours(Os::Mac, set(&[])));
        assert!(!shows_colours(Os::Windows, set(&[])));
        assert!(shows_colours(Os::Windows, set(&[("WT_SESSION", "x")])) && shows_colours(Os::Windows, set(&[("TERM", "xterm")])));
    }
}
