//! A macOS guest that shows the gate's on-screen stages.
//!
//! The on-screen stages need their windows drawn and in front, which a
//! Mac with a locked screen, or with its owner at work on it, does not
//! give them. With a guest configured, the gate still builds everything
//! on the host, then runs the part of each on-screen stage that opens
//! windows inside a virtual Mac, over SSH, from the host's build.
//!
//! The guest is a `tart` virtual machine named by `DREAMER_GATE_GUEST`,
//! or by `git config dreamer.gate-guest` (the variable wins; set but
//! empty, it turns the guest off). `dreamer.gate-guest-user` names its
//! account when that is not the host user's name, and
//! `dreamer.gate-guest-tmux` its tmux when that is not `tmux`.
//!
//! The host shares `target/gate` with the guest, read and write, and the
//! guest sees it at the host's own path through a link the gate makes:
//! the executables and `xtask` carry that path.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Where a macOS guest mounts what its host shares.
const SHARED: &str = "/Volumes/My Shared Files";
/// The share's name, so `SHARED/gate` in the guest.
const SHARE: &str = "gate";
/// How long a guest may take to start and log its user in.
const START_WAIT: Duration = Duration::from_secs(240);

pub struct Guest {
    name: String,
    user: String,
    tmux: String,
    /// The host's `target/gate`.
    gate: PathBuf,
    /// Its macOS version, once it has been reached.
    version: Option<String>,
    /// This run started it, so this run stops it.
    started_here: bool,
    /// Held while this run uses the guest.
    lock: Option<PathBuf>,
    /// The stages it has shown.
    shown: Vec<String>,
}

impl Guest {
    /// The configured guest, if any. Nothing is started yet.
    pub fn configured(root: &Path) -> Result<Option<Self>, String> {
        if !cfg!(target_os = "macos") {
            return Ok(None);
        }
        let setting = |key: &str| {
            let out = crate::gate::clean_git_env(Command::new("git"))
                .args(["config", "--get", key])
                .current_dir(root)
                .output()
                .ok()?;
            let value = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            (out.status.success() && !value.is_empty()).then_some(value)
        };
        let name = match std::env::var("DREAMER_GATE_GUEST") {
            Ok(name) => name.trim().to_owned(),
            Err(_) => setting("dreamer.gate-guest").unwrap_or_default(),
        };
        if name.is_empty() {
            return Ok(None);
        }
        let user = setting("dreamer.gate-guest-user")
            .or_else(|| std::env::var("USER").ok())
            .ok_or("cannot tell the guest's account: set git config dreamer.gate-guest-user")?;
        for (what, value) in [("guest", &name), ("guest's account", &user)] {
            if !value
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
            {
                return Err(format!("the {what}'s name `{value}` is not a plain name"));
            }
        }
        Ok(Some(Self {
            name,
            user,
            tmux: setting("dreamer.gate-guest-tmux").unwrap_or_else(|| "tmux".into()),
            gate: root.join("target").join("gate"),
            version: None,
            started_here: false,
            lock: None,
            shown: Vec::new(),
        }))
    }

    /// What a report says about where a stage's windows were.
    pub fn label(&self) -> String {
        match &self.version {
            Some(v) => format!("guest {}, macOS {v}", self.name),
            None => format!("guest {}", self.name),
        }
    }

    /// Whether this guest showed `stage`.
    pub fn ran(&self, stage: &str) -> bool {
        self.shown.iter().any(|s| s == stage)
    }

    /// Show the on-screen part of `stage` from what the host built in
    /// `worktree`. `false` when the stage could not be judged (not run).
    pub fn show(&mut self, stage: &str, worktree: &Path) -> Result<bool, String> {
        self.ready()?;
        println!(
            "gate:   {stage}: built here; its windows open in {}",
            self.label()
        );
        let target = worktree.join("target");
        let made = [
            self.gate.clone(),
            worktree.to_path_buf(),
            target.clone(),
            target.join("debug"),
            target.join("gate-bundle"),
            target.join("web-bundle"),
            target.join("package"),
            target.join("gate"),
        ];
        let shown = self.stage(stage, worktree, &made);
        self.shown.push(stage.to_owned());
        shown
    }

    /// The web smoke on a signed app and its component, as a release
    /// packaged them: copied into the share, and drawn in the guest.
    /// `false` when nothing was drawn (not run). The captures are left in
    /// `captures`.
    pub fn show_packaged(
        &mut self,
        app: &Path,
        component: &Path,
        captures: &Path,
    ) -> Result<bool, String> {
        self.ready()?;
        let shared = self.gate.join("guest/package");
        let _ = std::fs::remove_dir_all(&shared);
        std::fs::create_dir_all(&shared).map_err(|e| format!("{}: {e}", shared.display()))?;
        let (app_there, component_there) = crate::web::packaged_in(&shared);
        for (from, to) in [(app, &app_there), (component, &component_there)] {
            let copied = Command::new("ditto")
                .arg(from)
                .arg(to)
                .status()
                .map_err(|e| format!("ditto: {e}"))?;
            if !copied.success() {
                return Err(format!("cannot copy {} for the guest", from.display()));
            }
        }
        crate::web::keep_wasm_example(&app_there)?;
        println!("web: the packages' windows open in {}", self.label());
        let made = [self.gate.join("guest"), shared.clone()];
        let shown = self.stage("web-packaged", &shared, &made);
        let _ = std::fs::remove_dir_all(captures);
        let _ = std::fs::rename(shared.join("web-smoke"), captures);
        let _ = std::fs::remove_dir_all(&shared);
        shown
    }

    /// `xtask gate-stage NAME DIR` in the guest, from `dir` there. `made`
    /// are the folders the host makes things in, outermost first.
    fn stage(&self, name: &str, dir: &Path, made: &[PathBuf]) -> Result<bool, String> {
        let xtask = quoted(&self.gate.join("guest/xtask"));
        let dir = quoted(dir);
        let fresh = format!("{}{}", fresh(made), seen(&built(made)));
        // A covered web page waits 400 ms for its snapshot, and Chromium's
        // capture on the guest's virtual display sometimes takes longer
        // (2 of 8 runs), so the checks there allow it 3 s.
        // Two things run beside the stage. The guest's screen saver would
        // cover the windows as the host's does, so its user is declared
        // active (each declaration holds for a few seconds). And a guest
        // with no window on the host stops refreshing its display when
        // nothing reads it: windows then stop repainting a few seconds
        // into a stage. Capturing the screen a few times a second keeps
        // it refreshing; the whole screen, since capturing a corner of it
        // (or recording it) does not do so reliably.
        let script = format!(
            "{fresh}cd {dir} || exit 97\n\
             export PATH=\"$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:$PATH\"\n\
             export DREAMER_TMUX={tmux}\n\
             export DREAMER_TEST_SNAPSHOT_WAIT_MS=3000\n\
             (while :; do caffeinate -d -u -t 20; done) >/dev/null 2>&1 &\n\
             awake=$!\n\
             (while :; do screencapture -x -t jpg \"${{TMPDIR:-/tmp}}/dreamer-gate-refresh.jpg\"; \
             sleep 0.25; done) >/dev/null 2>&1 &\n\
             refresh=$!\n\
             {xtask} gate-stage {name} {dir}\n\
             code=$?\n\
             kill $awake $refresh 2>/dev/null\n\
             exit $code\n",
            tmux = quoted(Path::new(&self.tmux)),
        );
        let mut ssh = self.ssh()?;
        ssh.arg(script).stdin(Stdio::null());
        // What the stage wrote there is passed on as it comes; its last
        // lines say why it failed, and go into the stage's result here.
        let (status, last) =
            crate::gate::run_keeping_tail(ssh, 12).map_err(|e| format!("ssh: {e}"))?;
        match status.code() {
            Some(0) => Ok(true),
            Some(5) => Ok(false),
            Some(255) => Err(format!(
                "the connection to {} was lost during `{name}`",
                self.label()
            )),
            _ => Err(stage_failure(name, &self.label(), status, &last)),
        }
    }

    /// Start the guest if it is not running with this checkout's share,
    /// wait for its user's session, and make the host's path there.
    fn ready(&mut self) -> Result<(), String> {
        if self.version.is_some() {
            return Ok(());
        }
        if crate::util::which("tart").is_none() {
            return Err(format!(
                "the gate's guest `{}` is a tart virtual machine, and tart is not installed",
                self.name
            ));
        }
        self.take_lock()?;
        let ours = self.gate.join("guest");
        std::fs::create_dir_all(&ours).map_err(|e| format!("{}: {e}", ours.display()))?;
        // What tells this checkout's share from another's.
        let mark = format!("{}-{}", std::process::id(), unix_nanos());
        std::fs::write(ours.join("mark"), &mark).map_err(|e| format!("{}: {e}", ours.display()))?;
        let me = std::env::current_exe().map_err(|e| format!("cannot find xtask: {e}"))?;
        let _ = std::fs::remove_file(ours.join("xtask"));
        std::fs::copy(&me, ours.join("xtask"))
            .map_err(|e| format!("cannot copy xtask for the guest: {e}"))?;

        let sees_mark = |guest: &Self| {
            guest
                .run(&format!(
                    "cat {}",
                    quoted(Path::new(&format!("{SHARED}/{SHARE}/guest/mark")))
                ))
                .is_ok_and(|seen| seen.trim() == mark)
        };
        if self.running() && !sees_mark(self) {
            if self.run("true").is_ok() {
                println!(
                    "gate: guest {} is running without this checkout's target/gate; restarting it",
                    self.name
                );
            }
            self.stop();
        }
        if !self.running() {
            self.start()?;
        }
        let deadline = Instant::now() + START_WAIT;
        // Reachable, the share mounted, and the account logged in at the
        // console: windows open in that session.
        let logged_in = format!("test \"$(stat -f %Su /dev/console)\" = {}", self.user);
        loop {
            if sees_mark(self) && self.run(&logged_in).is_ok() {
                break;
            }
            if Instant::now() > deadline {
                let why = match self.run("true") {
                    Err(e) => format!("it cannot be reached over SSH as {}: {e}", self.user),
                    Ok(_) if !sees_mark(self) => {
                        format!("it does not show the host's target/gate at {SHARED}/{SHARE}")
                    }
                    Ok(_) => format!(
                        "{} is not logged in at its console (set automatic login)",
                        self.user
                    ),
                };
                return Err(format!(
                    "guest {} was not ready within {} s: {why}",
                    self.name,
                    START_WAIT.as_secs()
                ));
            }
            std::thread::sleep(Duration::from_secs(2));
        }
        // The host's own path to target/gate, in the guest.
        let gate = quoted(&self.gate);
        let parent = quoted(self.gate.parent().unwrap_or(Path::new("/")));
        let link = format!(
            "mkdir -p {parent} && {{ [ -L {gate} ] || rmdir {gate} 2>/dev/null; \
             ln -sfn {shared} {gate}; }} && \
             {{ : > {gate}/guest/.dreamer-gate-guest; rm -f {gate}/guest/.dreamer-gate-guest; \
             test -x {gate}/guest/xtask; }}",
            shared = quoted(Path::new(&format!("{SHARED}/{SHARE}"))),
        );
        self.run(&link).map_err(|e| {
            format!(
                "guest {} cannot have {} point at its share: {e}\n  \
                 its account needs the host user's name, or that path made by hand",
                self.name,
                self.gate.display()
            )
        })?;
        let tmux = format!(
            "PATH=\"$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:$PATH\" command -v {}",
            quoted(Path::new(&self.tmux))
        );
        self.run(&tmux).map_err(|_| {
            format!(
                "guest {} has no `{}` (looked in ~/.local/bin, /opt/homebrew/bin, /usr/local/bin and its PATH)",
                self.name, self.tmux
            )
        })?;
        // A locked guest draws nothing either.
        if self
            .run("ioreg -n Root -d1 -a | grep -A1 CGSSessionScreenIsLocked | grep -q true")
            .is_ok()
        {
            return Err(format!(
                "guest {}'s screen is locked: set it never to ask for the password",
                self.name
            ));
        }
        let version = self.run("sw_vers -productVersion")?;
        self.version = Some(version.trim().to_owned());
        Ok(())
    }

    fn start(&mut self) -> Result<(), String> {
        use std::os::unix::process::CommandExt as _;
        println!("gate: starting guest {} (no window)", self.name);
        let share = format!("--dir={SHARE}:{}", self.gate.display());
        // Its own process group: it is stopped when the gate is done with
        // it, not by a signal meant for the gate.
        Command::new("tart")
            .args(["run", &self.name, "--no-graphics", &share])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .map_err(|e| format!("tart run {}: {e}", self.name))?;
        self.started_here = true;
        Ok(())
    }

    fn stop(&mut self) {
        let _ = Command::new("tart")
            .args(["stop", &self.name])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let deadline = Instant::now() + Duration::from_secs(60);
        while self.running() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_secs(1));
        }
    }

    /// Whether tart has the guest running. Its address says nothing of
    /// that: tart still gives a stopped guest's last one.
    fn running(&self) -> bool {
        Command::new("tart")
            .args(["get", &self.name, "--format", "json"])
            .stderr(Stdio::null())
            .output()
            .ok()
            .and_then(|o| serde_json::from_slice::<serde_json::Value>(&o.stdout).ok())
            .is_some_and(|v| v["Running"] == true)
    }

    /// The guest's address, when it is running.
    fn address(&self) -> Option<String> {
        if !self.running() {
            return None;
        }
        let out = Command::new("tart")
            .args(["ip", &self.name])
            .stderr(Stdio::null())
            .output()
            .ok()?;
        let ip = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        (out.status.success() && !ip.is_empty()).then_some(ip)
    }

    /// `ssh` to the guest, taking the command as its next argument. The
    /// guest's host key is kept apart from the user's known hosts: guests
    /// share a few addresses of a private network, so a new guest's key
    /// replaces the one kept for its address.
    fn ssh(&self) -> Result<Command, String> {
        let ip = self
            .address()
            .ok_or_else(|| format!("guest {} is not running", self.name))?;
        let known = self.gate.join("guest/known_hosts");
        let mut cmd = Command::new("ssh");
        cmd.args([
            "-o",
            "BatchMode=yes",
            "-o",
            "StrictHostKeyChecking=accept-new",
            "-o",
            "ConnectTimeout=8",
            "-o",
            "ServerAliveInterval=15",
            "-o",
            "LogLevel=ERROR",
            "-o",
        ])
        .arg(format!("UserKnownHostsFile={}", known.display()))
        .arg(format!("{}@{ip}", self.user));
        Ok(cmd)
    }

    /// Run a short command in the guest; its output, or why it failed.
    fn run(&self, script: &str) -> Result<String, String> {
        let attempt = || {
            self.ssh()?
                .arg(script)
                .stdin(Stdio::null())
                .output()
                .map_err(|e| format!("ssh: {e}"))
        };
        let mut out = attempt()?;
        if String::from_utf8_lossy(&out.stderr).contains("HOST IDENTIFICATION HAS CHANGED") {
            let _ = std::fs::remove_file(self.gate.join("guest/known_hosts"));
            out = attempt()?;
        }
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
        }
    }

    /// One gate at a time uses a guest: it shows one checkout's share.
    fn take_lock(&mut self) -> Result<(), String> {
        use std::io::Write as _;
        let path = std::env::temp_dir().join(format!("dreamer-gate-guest-{}.lock", self.name));
        let deadline = Instant::now() + Duration::from_secs(3600);
        let mut said = false;
        loop {
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(mut f) => {
                    let _ = write!(f, "{}", std::process::id());
                    self.lock = Some(path);
                    return Ok(());
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    let holder = std::fs::read_to_string(&path).unwrap_or_default();
                    let alive = !holder.trim().is_empty()
                        && Command::new("kill")
                            .args(["-0", holder.trim()])
                            .stderr(Stdio::null())
                            .status()
                            .is_ok_and(|s| s.success());
                    if !alive {
                        let _ = std::fs::remove_file(&path);
                        continue;
                    }
                    if Instant::now() > deadline {
                        return Err(format!(
                            "guest {} has been in use by another gate run (pid {}) for an hour",
                            self.name,
                            holder.trim()
                        ));
                    }
                    if !said {
                        println!(
                            "gate: guest {} is in use by another gate run (pid {}); waiting",
                            self.name,
                            holder.trim()
                        );
                        said = true;
                    }
                    std::thread::sleep(Duration::from_secs(3));
                }
                Err(e) => return Err(format!("{}: {e}", path.display())),
            }
        }
    }
}

impl Drop for Guest {
    fn drop(&mut self) {
        if self.started_here {
            println!("gate: stopping guest {}", self.name);
            self.stop();
        }
        if let Some(lock) = self.lock.take() {
            let _ = std::fs::remove_file(lock);
        }
    }
}

/// Shell lines that make the guest look again at what is in each of the
/// folders `made`, outermost first. The guest remembers that a name was
/// not in a shared folder and goes on saying so after the host has made
/// it; writing in the folder from the guest makes it look again.
fn fresh(made: &[PathBuf]) -> String {
    made.iter()
        .map(|dir| {
            let poke = quoted(&dir.join(".dreamer-gate-guest"));
            format!(
                "[ -d {dir} ] && {{ : > {poke}; rm -f {poke}; }}\n",
                dir = quoted(dir)
            )
        })
        .collect()
}

/// The programs the host has built in the folders `made`: the ones a
/// stage starts in the guest.
fn built(made: &[PathBuf]) -> Vec<PathBuf> {
    const PROGRAMS: [&str; 4] = ["dreamer", "dreamerd", "dream", "dreamer-termapp"];
    made.iter()
        .filter(|dir| dir.ends_with("target/debug"))
        .flat_map(|dir| PROGRAMS.iter().map(move |p| dir.join(p)))
        .filter(|p| p.is_file())
        .collect()
}

/// Shell lines that wait until the guest sees each of `programs`, which
/// the host has. A build on the host puts a program in place of the one
/// the guest started a moment ago (the stages build different sets of
/// packages, and cargo links the program anew for each), and the guest
/// goes on for a while answering for the file that was there: starting
/// the program then fails with "No such file or directory". The guest
/// has to read the file: asking whether it is there is answered from
/// what the guest remembers, and was "yes" before a start that failed.
/// Each wait is at most 10 s, and says so when it was needed.
fn seen(programs: &[PathBuf]) -> String {
    programs
        .iter()
        .map(|program| {
            let dir = program.parent().unwrap_or(Path::new("."));
            let poke = quoted(&dir.join(".dreamer-gate-guest"));
            format!(
                "n=0; while ! head -c 4 {program} >/dev/null 2>&1 && [ $n -lt 50 ]; do \
                 : > {poke}; rm -f {poke}; sleep 0.2; n=$((n+1)); done; \
                 [ $n -gt 0 ] && echo \"gate:   the guest saw {name} after $n looks\"\n",
                program = quoted(program),
                name = program
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            )
        })
        .collect()
}

/// Why `name` failed in the guest `label`: how it exited there and the
/// last lines it wrote.
fn stage_failure(
    name: &str,
    label: &str,
    status: std::process::ExitStatus,
    last: &[String],
) -> String {
    let mut message = format!("`{name}` failed in {label} ({status})");
    if last.is_empty() {
        message.push_str(", and it wrote nothing");
    } else {
        message.push_str("; its output ended:\n");
        message.push_str(&last.join("\n"));
    }
    message
}

/// `path` as one word of a POSIX shell command.
fn quoted(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"))
}

fn unix_nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::{quoted, seen, stage_failure};
    use std::path::{Path, PathBuf};

    /// The wait is real shell: it ends at once for a program that is
    /// there, and gives up on one that is not.
    #[test]
    fn the_wait_for_a_program_ends_when_it_is_there() {
        let dir = std::env::temp_dir().join(format!("dreamer-guest-seen-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let there = dir.join("there");
        std::fs::write(&there, "#!/bin/sh\n").expect("program");
        let mut mode = std::fs::metadata(&there).expect("meta").permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut mode, 0o755);
        std::fs::set_permissions(&there, mode).expect("mode");
        let run = |programs: &[PathBuf]| {
            let script = seen(programs).replace("-lt 50", "-lt 2");
            let out = std::process::Command::new("sh")
                .args(["-c", &script])
                .output()
                .expect("sh");
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        assert_eq!(run(std::slice::from_ref(&there)), "");
        assert_eq!(
            run(&[dir.join("missing")]),
            "gate:   the guest saw missing after 2 looks\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stage_that_failed_in_the_guest_says_what_it_wrote_last() {
        let status = std::process::Command::new("/bin/sh")
            .args(["-c", "exit 1"])
            .status()
            .expect("sh runs");
        let last = [
            "gate:   smoke: typed".to_owned(),
            "error: input smoke failed (exit status: 2):".to_owned(),
            "smoke: stopped after 20s, still waiting for the prompt".to_owned(),
        ];
        assert_eq!(
            stage_failure("input", "guest `gate`", status, &last),
            "`input` failed in guest `gate` (exit status: 1); its output ended:\n\
             gate:   smoke: typed\n\
             error: input smoke failed (exit status: 2):\n\
             smoke: stopped after 20s, still waiting for the prompt"
        );
    }

    #[test]
    fn a_path_is_one_shell_word_whatever_it_holds() {
        assert_eq!(quoted(Path::new("/a b/c")), "'/a b/c'");
        assert_eq!(quoted(Path::new("/it's")), "'/it'\\''s'");
    }
}
