//! Reopening Dreamer after it ended without being asked to.
//!
//! Chromium's main part runs in this process, so when it fails, the window
//! goes with it. tmux and the daemon are untouched and every pane comes
//! back when Dreamer opens, so a small process waits for this one and opens
//! Dreamer again when it ends without having said it would.
//!
//! - It is started with Chromium, so a Dreamer that never showed a web
//!   page has none.
//! - It learns of a quit through its standard input: the desktop writes a
//!   byte before it quits. The input closing without that byte is an end
//!   nobody asked for: a crash, or a forced quit.
//! - It reopens Dreamer at most once in [`EVERY`]. A Dreamer that ends
//!   again sooner stays closed, so nothing can loop. (Pages that keep
//!   ending it are also held back at the next start:
//!   `workspace_config::browser::hold_pages`.)
//! - `DREAMER_NO_REOPEN` set to anything but `0` turns it off, and no
//!   smoke or benchmark run has one.

use std::io::{Read as _, Write as _};
use std::process::{Command, ExitCode, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The watcher's first argument; the desktop's own arguments follow.
pub(crate) const ARG: &str = "--reopen-if-ended";

/// Dreamer is reopened at most once in this long.
pub(crate) const EVERY: Duration = Duration::from_secs(600);

/// When Dreamer was last reopened, in seconds since the epoch, in the
/// desktop's state directory.
const STAMP: &str = "reopened";

/// The arguments this desktop was started with, when it may be reopened.
#[cfg_attr(not(feature = "web"), allow(dead_code))]
static ARGS: OnceLock<Vec<String>> = OnceLock::new();
/// The watcher's standard input, once it runs.
#[cfg_attr(not(feature = "web"), allow(dead_code))]
static TELL: Mutex<Option<std::process::ChildStdin>> = Mutex::new(None);

/// This desktop, started with `args`, may be reopened if it ends
/// unexpectedly: not a smoke or benchmark run, and not turned off.
pub(crate) fn allow(args: &[String]) {
    let off = std::env::var_os("DREAMER_NO_REOPEN").is_some_and(|v| v != "0");
    let test = args
        .iter()
        .any(|a| a.starts_with("--smoke") || a.starts_with("--bench") || a == "--fixture");
    if !off && !test {
        let _ = ARGS.set(args.to_vec());
    }
}

/// Whether this desktop is one that may be reopened ([`allow`]): a
/// person's, not a test's.
#[cfg_attr(not(feature = "web"), allow(dead_code))]
pub(crate) fn allowed() -> bool {
    ARGS.get().is_some()
}

/// Start the watcher, once. A failure is only logged: Dreamer runs
/// without one.
#[cfg_attr(not(feature = "web"), allow(dead_code))]
pub(crate) fn watch() {
    let Some(args) = ARGS.get() else { return };
    let Ok(mut tell) = TELL.lock() else { return };
    if tell.is_some() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let mut c = Command::new(exe);
    c.arg(ARG)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null());
    // A group of its own: what ends this process's group leaves it.
    std::os::unix::process::CommandExt::process_group(&mut c, 0);
    match c.spawn() {
        Ok(mut child) => *tell = child.stdin.take(),
        Err(e) => eprintln!("dreamer: nothing will reopen Dreamer if it ends unexpectedly: {e}"),
    }
}

/// Dreamer quits because it was asked to: the watcher ends too.
#[cfg_attr(not(feature = "web"), allow(dead_code))]
pub(crate) fn quitting() {
    if let Ok(mut tell) = TELL.lock()
        && let Some(mut pipe) = tell.take()
    {
        let _ = pipe.write_all(b"q");
    }
}

/// Whether Dreamer, last reopened at `last` (seconds since the epoch), may
/// be reopened at `now`.
fn may_reopen(last: Option<u64>, now: u64) -> bool {
    last.is_none_or(|t| now.saturating_sub(t) >= EVERY.as_secs())
}

/// How to start Dreamer again from `exe` with `args`: through the system,
/// as its app, when it is one (macOS); else the program itself.
fn again(exe: &std::path::Path, args: &[String]) -> Command {
    let bundle = exe
        .ancestors()
        .find(|p| p.extension().is_some_and(|e| e == "app"))
        .filter(|_| cfg!(target_os = "macos"));
    match bundle {
        Some(app) => {
            let mut c = Command::new("/usr/bin/open");
            c.arg("-n").arg(app);
            if !args.is_empty() {
                c.arg("--args").args(args);
            }
            c
        }
        None => {
            let mut c = Command::new(exe);
            c.args(args);
            c
        }
    }
}

/// The watcher (`dreamer --reopen-if-ended ARGS...`): wait for the
/// desktop that started it, and open Dreamer again if it ended without
/// saying it would.
pub(crate) fn run(args: &[String]) -> ExitCode {
    let mut said = Vec::new();
    let _ = std::io::stdin().read_to_end(&mut said);
    if said.contains(&b'q') {
        return ExitCode::SUCCESS;
    }
    let Some(dir) = workspace_config::desktop_state::state_dir() else {
        return ExitCode::FAILURE;
    };
    let stamp = dir.join(STAMP);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let last = std::fs::read_to_string(&stamp)
        .ok()
        .and_then(|s| s.trim().parse().ok());
    if !may_reopen(last, now) {
        eprintln!(
            "dreamer: ended unexpectedly again within {} minutes; not reopened",
            EVERY.as_secs() / 60
        );
        return ExitCode::SUCCESS;
    }
    let _ = std::fs::create_dir_all(&dir);
    if let Err(e) = std::fs::write(&stamp, format!("{now}\n")) {
        // Without the record nothing would stop a loop.
        eprintln!(
            "dreamer: ended unexpectedly; not reopened ({}: {e})",
            stamp.display()
        );
        return ExitCode::FAILURE;
    }
    // What the ended process held (Chromium's profile) is let go first.
    std::thread::sleep(Duration::from_millis(700));
    let Ok(exe) = std::env::current_exe() else {
        return ExitCode::FAILURE;
    };
    let mut c = again(&exe, args);
    c.stdin(Stdio::null()).stdout(Stdio::null());
    std::os::unix::process::CommandExt::process_group(&mut c, 0);
    match c.spawn() {
        Ok(_) => {
            eprintln!("dreamer: ended unexpectedly; opened again");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("dreamer: ended unexpectedly, and could not be opened again: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dreamer_is_reopened_at_most_once_in_ten_minutes() {
        assert!(may_reopen(None, 1_000));
        assert!(!may_reopen(Some(1_000), 1_000));
        assert!(!may_reopen(Some(1_000), 1_599));
        assert!(may_reopen(Some(1_000), 1_600));
        // A clock set back never reopens early.
        assert!(!may_reopen(Some(2_000), 1_000));
    }

    #[test]
    fn an_app_is_opened_through_the_system_and_a_plain_program_run_again() {
        let args = vec!["--host".to_owned(), "devbox".to_owned()];
        let c = again(
            std::path::Path::new("/Applications/Dreamer.app/Contents/MacOS/dreamer"),
            &args,
        );
        let said: Vec<_> = std::iter::once(c.get_program())
            .chain(c.get_args())
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        if cfg!(target_os = "macos") {
            assert_eq!(
                said,
                [
                    "/usr/bin/open",
                    "-n",
                    "/Applications/Dreamer.app",
                    "--args",
                    "--host",
                    "devbox"
                ]
            );
        } else {
            assert_eq!(
                said,
                [
                    "/Applications/Dreamer.app/Contents/MacOS/dreamer",
                    "--host",
                    "devbox"
                ]
            );
        }
        let c = again(std::path::Path::new("/usr/bin/dreamer"), &[]);
        assert_eq!(c.get_program(), "/usr/bin/dreamer");
        assert_eq!(c.get_args().count(), 0);
    }
}
