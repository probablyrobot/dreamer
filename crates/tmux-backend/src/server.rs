//! Isolated tmux servers for tests and fixtures.
//!
//! Every server uses its own `-L` socket name and `-f /dev/null`, runs with a
//! minimal environment, and is killed on drop. Nothing here can reach the
//! developer's own tmux server or configuration.

use std::io;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

static NEXT: AtomicU32 = AtomicU32::new(0);

/// The tmux executable: `DREAMER_TMUX`, or `tmux` on `PATH`.
pub fn tmux_program() -> PathBuf {
    std::env::var_os("DREAMER_TMUX")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("tmux"))
}

#[derive(Debug)]
pub struct TmuxServer {
    socket: String,
}

impl TmuxServer {
    /// Start a server with one detached session `main` running `command`
    /// in a `cols` x `rows` window with manual sizing.
    pub fn start(cols: u16, rows: u16, command: &str) -> io::Result<Self> {
        let socket = format!(
            "dreamer-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let server = Self { socket };
        server.run_checked(&[
            "new-session",
            "-d",
            "-s",
            "main",
            "-x",
            &cols.to_string(),
            "-y",
            &rows.to_string(),
            command,
        ])?;
        // Keep the window at the requested size regardless of which clients
        // attach. This is an isolated server; no user option is touched.
        server.run_checked(&["set-option", "-g", "window-size", "manual"])?;
        server.run_checked(&["set-option", "-g", "history-limit", "50000"])?;
        Ok(server)
    }

    pub fn socket(&self) -> &str {
        &self.socket
    }

    /// A `tmux` command preconfigured for this server.
    pub fn command(&self) -> Command {
        let mut cmd = Command::new(tmux_program());
        cmd.env_clear()
            .env("PATH", "/usr/bin:/bin:/usr/local/bin:/opt/homebrew/bin")
            .env("HOME", std::env::temp_dir())
            .env("TERM", "xterm-256color")
            .env("LANG", "C.UTF-8")
            .args(["-L", &self.socket, "-f", "/dev/null"]);
        cmd
    }

    /// Run a one-shot tmux command and return stdout.
    pub fn run(&self, args: &[&str]) -> io::Result<Output> {
        self.command().args(args).stdin(Stdio::null()).output()
    }

    pub fn run_checked(&self, args: &[&str]) -> io::Result<String> {
        let out = self.run(args)?;
        if !out.status.success() {
            return Err(io::Error::other(format!(
                "tmux {}: {}",
                args.join(" "),
                String::from_utf8_lossy(&out.stderr).trim()
            )));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// What tmux shows in `target`'s visible screen, wrapped lines joined.
    fn screen(&self, target: &str) -> io::Result<String> {
        self.run_checked(&["capture-pane", "-p", "-J", "-t", target])
    }

    /// Wait until the shell in `target` is at its prompt: the last line
    /// tmux shows with anything on it ends in `$` or `#`.
    ///
    /// A terminal echoes what is typed the moment it is typed, wherever
    /// the cursor is. Typed before the shell's first prompt, a command's
    /// output lands on the prompt's line (`$ MARK`); typed while the shell
    /// is still writing the last command's output, its echo can land
    /// between that output and its newline (`MARKecho ...`). Either way no
    /// line is the marker any more, in tmux or in a mirror, and a test
    /// that waits for that line fails. At the prompt the shell has written
    /// everything and waits to read.
    ///
    /// Call this before typing into a shell by any other way than
    /// [`Self::type_line`] (through a daemon, say). It is for a shell
    /// only: a program that reads its input without a prompt never
    /// satisfies it. A last line of output or of typed text that itself
    /// ends in `$` or `#` looks like a prompt, so do not end one that way.
    pub fn wait_prompt(&self, target: &str) -> io::Result<()> {
        self.wait_prompt_for(target, PROMPT_WAIT)
    }

    /// [`Self::wait_prompt`] with a wait other than the usual one.
    pub fn wait_prompt_for(&self, target: &str, wait: Duration) -> io::Result<()> {
        self.at_prompt(target, wait).map(drop)
    }

    /// The screen once the shell in `target` is at its prompt.
    fn at_prompt(&self, target: &str, wait: Duration) -> io::Result<String> {
        self.wait_screen(target, wait, "the shell never came to its prompt", |s| {
            prompt(s).is_some()
        })
    }

    /// Type a command line into the shell in `target`, once the shell
    /// waits for one, and press Enter.
    ///
    /// Enter is pressed only after tmux shows the typed text, so the
    /// prompt is no longer the screen's last line when this returns, and
    /// a [`Self::wait_prompt`] that follows waits for the next prompt, not
    /// the one this line was typed at.
    pub fn type_line(&self, target: &str, line: &str) -> io::Result<()> {
        let before = self.at_prompt(target, PROMPT_WAIT)?;
        if !line.trim().is_empty() {
            self.run_checked(&["send-keys", "-t", target, "-l", line])?;
            self.wait_screen(target, PROMPT_WAIT, "the typed line never showed", |s| {
                last_line(s) != last_line(&before)
            })?;
        }
        self.run_checked(&["send-keys", "-t", target, "Enter"])?;
        Ok(())
    }

    fn wait_screen(
        &self,
        target: &str,
        wait: Duration,
        what: &str,
        done: impl Fn(&str) -> bool,
    ) -> io::Result<String> {
        let deadline = Instant::now() + wait;
        loop {
            let screen = self.screen(target)?;
            if done(&screen) {
                return Ok(screen);
            }
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("{what} in {target} within {wait:?}; tmux shows:\n{screen}"),
                ));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// `display-message -p` for a target, trimmed.
    pub fn format(&self, target: &str, format: &str) -> io::Result<String> {
        Ok(self
            .run_checked(&["display-message", "-p", "-t", target, format])?
            .trim_end()
            .to_owned())
    }
}

/// How long a shell may take to come to its prompt, or to show what was
/// typed. Generous: a loaded machine can take seconds to start a shell.
const PROMPT_WAIT: Duration = Duration::from_secs(30);

/// The last line of a screen with anything on it, without trailing spaces.
fn last_line(screen: &str) -> Option<&str> {
    screen.lines().map(str::trim_end).rfind(|l| !l.is_empty())
}

/// The screen's last line, if it is a shell's prompt with nothing typed
/// after it.
fn prompt(screen: &str) -> Option<&str> {
    last_line(screen).filter(|l| l.ends_with('$') || l.ends_with('#'))
}

impl Drop for TmuxServer {
    fn drop(&mut self) {
        // tmux leaves a killed server's socket file where it was, in the
        // directory the developer's own socket is in; ask where it is
        // while the server can still say.
        let socket = self
            .run(&["display-message", "-p", "#{socket_path}"])
            .ok()
            .filter(|out| out.status.success())
            .map(|out| PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()));
        let _ = self.run(&["kill-server"]);
        if let Some(socket) = socket.filter(|s| s.ends_with(&self.socket)) {
            let _ = std::fs::remove_file(socket);
        }
    }
}
