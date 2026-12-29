//! `cargo xtask gate <mac|linux> [--staged|--full]`: the local verification gate.
//!
//! `--staged` (pre-commit) tests exactly what is staged: the index is written
//! to a tree and checked out into a persistent gate worktree with its own warm
//! target directory, so unstaged edits can neither break nor rescue a commit.
//! `--full` (pre-push) tests `HEAD` and runs every stage regardless of paths,
//! except that stages a passing `--staged` run of the same tree passed are
//! reused when the gate worktree is still on that tree (see
//! [`reusable_stages`]).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use crate::util::repo_root;

/// Environment variables git sets for hooks. They must not leak into git
/// commands aimed at the gate worktree, or those commands would act on the
/// main repository's index instead.
const GIT_HOOK_ENV: &[&str] = &[
    "GIT_DIR",
    "GIT_INDEX_FILE",
    "GIT_WORK_TREE",
    "GIT_PREFIX",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
];

/// The on-screen stages a configured guest runs (see [`crate::guest`]):
/// each opens windows, and needs them drawn and in front.
const GUEST_STAGES: &[&str] = &[
    "bundle",
    "matrix",
    "cache",
    "live",
    "input",
    "workspace",
    "clipboard",
    "screens",
    "preview",
    "remote",
    "web",
    "package",
];

/// Which part of an on-screen stage this process does. With a guest, a
/// stage is done in two parts: what it builds and checks without a screen,
/// on the host, up to the point where it asks for one; then what it shows,
/// in the guest, from what the host built.
static PART: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(WHOLE);
const WHOLE: u8 = 0;
const BUILDS: u8 = 1;
const SHOWS: u8 = 2;

/// Set when a stage doing only its builds reached the point where it
/// needs a screen, which is where the guest takes over.
static ASKED_FOR_SCREEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn part() -> u8 {
    PART.load(std::sync::atomic::Ordering::Relaxed)
}

/// This process shows what another machine built: it must build nothing,
/// and check nothing that needs the build's tools.
pub(crate) fn prebuilt() -> bool {
    part() == SHOWS
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Platform {
    Mac,
    Linux,
}

impl Platform {
    fn name(self) -> &'static str {
        match self {
            Platform::Mac => "mac",
            Platform::Linux => "linux",
        }
    }

    fn host() -> Option<Self> {
        match std::env::consts::OS {
            "macos" => Some(Platform::Mac),
            "linux" => Some(Platform::Linux),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Staged,
    Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    /// Only documentation changed: skip build and test stages.
    Docs,
    /// Anything else: run every stage.
    Code,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Passed,
    Failed,
    Skipped,
    /// The stage could not run on this machine; recorded, not a pass.
    NotRun,
    /// `--full` only: passed in a `--staged` run of the same tree.
    Reused,
}

impl Outcome {
    fn as_str(self) -> &'static str {
        match self {
            Outcome::Passed => "passed",
            Outcome::Failed => "failed",
            Outcome::Skipped => "skipped",
            Outcome::NotRun => "not_run",
            Outcome::Reused => "reused",
        }
    }
}

/// When a stage runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum When {
    /// Every gate run, even for documentation-only changes.
    Always,
    /// Any change that is not documentation only.
    Code,
    /// Only `--full` (pre-push).
    Full,
}

/// What a built-in stage reports when it does not fail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Done {
    Passed,
    NotRun,
}

#[derive(Debug, Clone, Copy)]
enum Action {
    Cmd(&'static str, &'static [&'static str]),
    Builtin(fn(&Path) -> Result<Done, String>),
}

#[derive(Debug)]
struct Stage {
    name: &'static str,
    action: Action,
    when: When,
}

#[derive(Debug)]
struct StageResult {
    name: &'static str,
    command: String,
    outcome: Outcome,
    millis: u128,
    /// The guest the stage's on-screen part ran in, if it did.
    guest: Option<String>,
}

fn stages(platform: Platform) -> Vec<Stage> {
    use Action::{Builtin, Cmd};
    let mut stages = vec![
        Stage {
            name: "policy",
            action: Cmd("cargo", &["xtask", "policy"]),
            when: When::Always,
        },
        Stage {
            name: "boundary",
            action: Cmd("cargo", &["xtask", "headless", "--check"]),
            when: When::Code,
        },
        Stage {
            name: "deps",
            action: Cmd("cargo", &["xtask", "deps", "prepare", "--locked"]),
            when: When::Code,
        },
        Stage {
            name: "bindings",
            action: Cmd("cargo", &["xtask", "bindings", "--check"]),
            when: When::Code,
        },
        Stage {
            name: "api",
            action: Cmd("cargo", &["xtask", "api", "--check"]),
            when: When::Code,
        },
        Stage {
            name: "schemes",
            action: Cmd("cargo", &["xtask", "schemes", "--check"]),
            when: When::Code,
        },
        Stage {
            name: "icons",
            action: Cmd("cargo", &["xtask", "icons", "--check"]),
            when: When::Code,
        },
        Stage {
            name: "plugin",
            action: Cmd("cargo", &["xtask", "plugin", "--check"]),
            when: When::Always,
        },
        Stage {
            name: "fmt",
            action: Cmd("cargo", &["fmt", "--all", "--check"]),
            when: When::Always,
        },
        Stage {
            name: "clippy",
            action: Cmd(
                "cargo",
                &[
                    "clippy",
                    "--workspace",
                    "--all-targets",
                    "--locked",
                    "--",
                    "-D",
                    "warnings",
                ],
            ),
            when: When::Code,
        },
        Stage {
            name: "test",
            action: Cmd("cargo", &["test", "--workspace", "--locked"]),
            when: When::Code,
        },
        Stage {
            name: "headless",
            action: Builtin(headless_build),
            when: When::Code,
        },
        Stage {
            name: "gui",
            // The same set as `build`, for the reason given at `PROGRAMS`.
            action: Cmd(
                "cargo",
                &[
                    "build",
                    "--locked",
                    "-p",
                    "dreamer-app",
                    "-p",
                    "dreamer-server",
                    "-p",
                    "dreamer-cli",
                    "-p",
                    "dreamer-termapp",
                ],
            ),
            when: When::Code,
        },
    ];
    if platform == Platform::Mac {
        stages.push(Stage {
            name: "bundle",
            action: Builtin(bundle_smoke),
            when: When::Code,
        });
        stages.push(Stage {
            name: "matrix",
            action: Builtin(render_matrix),
            when: When::Code,
        });
        stages.push(Stage {
            name: "cache",
            action: Builtin(shaping_cache),
            when: When::Code,
        });
        stages.push(Stage {
            name: "live",
            action: Builtin(live_smoke),
            when: When::Code,
        });
        stages.push(Stage {
            name: "input",
            action: Builtin(input_smoke),
            when: When::Code,
        });
        stages.push(Stage {
            name: "workspace",
            action: Builtin(workspace_smoke),
            when: When::Code,
        });
        stages.push(Stage {
            name: "clipboard",
            action: Builtin(clipboard_smoke),
            when: When::Code,
        });
        stages.push(Stage {
            name: "screens",
            action: Builtin(screens),
            when: When::Code,
        });
        stages.push(Stage {
            name: "preview",
            action: Builtin(app_preview),
            when: When::Code,
        });
        stages.push(Stage {
            name: "remote",
            action: Builtin(remote_smoke),
            when: When::Code,
        });
        stages.push(Stage {
            name: "web",
            action: Builtin(web_panes),
            when: When::Code,
        });
        stages.push(Stage {
            name: "package",
            action: Builtin(package_away_from_tree),
            when: When::Full,
        });
    }
    stages.push(Stage {
        name: "arm64",
        action: Builtin(arm64_container),
        when: When::Full,
    });
    stages
}

/// Build the headless packages alone, so a GUI-only dependency cannot hide
/// behind the workspace build.
fn headless_build(dir: &Path) -> Result<Done, String> {
    let mut cmd = clean_git_env(Command::new("cargo"));
    cmd.args(["build", "--locked"]).current_dir(dir);
    for p in crate::headless::PACKAGES {
        cmd.args(["--package", p]);
    }
    let status = cmd.status().map_err(|e| format!("cargo build: {e}"))?;
    if status.success() {
        Ok(Done::Passed)
    } else {
        Err("headless build failed".into())
    }
}

/// The launch smoke needs a logged-in GUI session. Without one the stage
/// fails unless `DREAMER_GATE_ALLOW_NO_GUI=1` is set for this run, in which
/// case it is recorded as not run.
fn require_gui() -> Result<bool, String> {
    match part() {
        BUILDS => {
            ASKED_FOR_SCREEN.store(true, std::sync::atomic::Ordering::Relaxed);
            return Ok(false);
        }
        // Started over SSH into the guest's logged-in session.
        SHOWS => return Ok(true),
        _ => {}
    }
    if crate::package::gui_session_available() {
        return Ok(true);
    }
    if std::env::var_os("DREAMER_GATE_ALLOW_NO_GUI").is_some() {
        println!("gate: no GUI session; launch smoke recorded as not run");
        return Ok(false);
    }
    Err(
        "no logged-in GUI session for the launch smoke; run the gate from the desktop session \
         or set DREAMER_GATE_ALLOW_NO_GUI=1 to record it as not run"
            .into(),
    )
}

/// Checks that need the display to keep refreshing (repaints, idle paint
/// counts) are recorded as not run while the screen is locked.
fn require_refreshing_display() -> Result<bool, String> {
    if !require_gui()? {
        return Ok(false);
    }
    // The guest was found logged in and unlocked before its first stage,
    // and it has no Python for the probe.
    if prebuilt() {
        return Ok(true);
    }
    match crate::package::screen_locked() {
        Some(true) => {
            println!(
                "gate: the screen is locked, so windows do not repaint; recorded as not run \
                 (unlock and rerun for evidence)"
            );
            Ok(false)
        }
        _ => Ok(true),
    }
}

/// Forces every pane a desktop run shows onto screen frames.
const FRAMES_ENV: &str = "DREAMER_RENDER_FRAMES";

/// Debug bundle, ad hoc signed and verified, launched to a presented frame.
/// Every renderer fixture paints with the statistics derived from its
/// content (text matrix), drawn from the engine and again from a
/// frame-backed view (`DREAMER_RENDER_FRAMES=always`). First paints happen
/// even on a locked screen, so this runs whenever a GUI session exists.
fn render_matrix(dir: &Path) -> Result<Done, String> {
    if !require_gui()? {
        return Ok(Done::NotRun);
    }
    let app = dir.join("target/debug/dreamer");
    let mut failures = Vec::new();
    for (path, expected) in crate::render::expectations(dir)? {
        for frames in [false, true] {
            let out = Command::new(&app)
                .env(FRAMES_ENV, if frames { "always" } else { "off" })
                .env("DREAMER_CONFIG_DIR", no_config()?)
                .args(["--smoke", "--fixture"])
                .arg(&path)
                .output()
                .map_err(|e| format!("dreamer: {e}"))?;
            let stdout = String::from_utf8_lossy(&out.stdout);
            let how = if frames { "frames" } else { "engine" };
            let on_frames = stdout.contains("smoke: render frames Always");
            match crate::render::check(&stdout, &expected) {
                Ok(()) if frames != on_frames => failures.push(format!(
                    "{} ({how}): the run did not say it drew from frames",
                    expected.name
                )),
                Ok(()) if out.status.success() => {
                    println!("gate:   {:<22} as expected ({how})", expected.name)
                }
                Ok(()) => failures.push(format!("{} ({how}): exit {}", expected.name, out.status)),
                Err(e) => failures.push(format!("{e} ({how})")),
            }
        }
    }
    if failures.is_empty() {
        Ok(Done::Passed)
    } else {
        Err(failures.join("\n"))
    }
}

/// Painting an unchanged frame again reshapes nothing. Needs a display that
/// keeps refreshing.
fn shaping_cache(dir: &Path) -> Result<Done, String> {
    if !require_refreshing_display()? {
        return Ok(Done::NotRun);
    }
    let out = Command::new(dir.join("target/debug/dreamer"))
        .arg("--smoke-repaint")
        .output()
        .map_err(|e| format!("dreamer: {e}"))?;
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        println!("gate:   {line}");
    }
    match out.status.code() {
        Some(0) => Ok(Done::Passed),
        Some(5) => Ok(Done::NotRun),
        _ => Err(format!(
            "the repaint reshaped rows or failed ({})",
            out.status
        )),
    }
}

/// The desktop app showing a live tmux pane through dreamerd: an isolated
/// tmux server and private daemon directories; the pane's text must be
/// drawn and an idle pane must cause no view wakeups and at most one stray
/// paint (see `idle_check` in the app).
///
/// The same check runs again with the pane on screen frames
/// (`DREAMER_RENDER_FRAMES=always`), which must paint what the replica
/// painted.
fn live_smoke(dir: &Path) -> Result<Done, String> {
    if !require_refreshing_display()? {
        return Ok(Done::NotRun);
    }
    let marker = "dreamer-live-ok";
    let command = format!("sh -c 'printf \"{marker}\\n\"; exec sleep 600'");
    let args = ["--smoke", "--expect", marker];
    let mut painted = Vec::new();
    for (name, frames) in [("live", "off"), ("live-frames", "always")] {
        let env = [(FRAMES_ENV, frames)];
        let out = isolated_app_output(dir, name, &command, &[], &[], &args, &[], &env)?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        for line in stdout.lines() {
            println!("gate:   {line}");
        }
        if out.status.code() == Some(5) {
            println!("gate: the display did not refresh; {name} paint checks recorded as not run");
            return Ok(Done::NotRun);
        }
        if !out.status.success() {
            return Err(smoke_failure(name, &out));
        }
        if (frames == "always") != stdout.contains("smoke: render frames Always") {
            return Err(format!("{name}: the run did not follow the pane as asked"));
        }
        painted.push(crate::render::painted(&stdout, name)?);
    }
    let (records, frames) = (&painted[0], &painted[1]);
    let same = crate::render::Expected {
        name: records.name.clone(),
        ..frames.clone()
    };
    if same != *records {
        return Err(format!(
            "the pane on frames painted {frames:?}, its replica {records:?}"
        ));
    }
    Ok(Done::Passed)
}

/// Typing and IME composition through the window reach the pane (only
/// committed text; preedit is never sent). Needs a GUI session, and a
/// window that is being drawn: a step that stalls while the window does
/// not repaint when asked (behind the frontmost app, or the display
/// asleep) exits 5 and is recorded as not run.
fn input_smoke(dir: &Path) -> Result<Done, String> {
    if !require_gui()? {
        return Ok(Done::NotRun);
    }
    let out = input_smoke_output(dir, &[])?;
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        println!("gate:   {line}");
    }
    if out.status.code() == Some(5) {
        println!(
            "gate: the input smoke window was not being drawn; input checks recorded as not run"
        );
        return Ok(Done::NotRun);
    }
    if out.status.success() {
        Ok(Done::Passed)
    } else {
        Err(smoke_failure("input", &out))
    }
}

/// The input smoke: typing, IME composition, click, and wheel through the
/// window must reach a shell in the pane.
pub fn input_smoke_output(dir: &Path, env_remove: &[&str]) -> Result<std::process::Output, String> {
    isolated_app_output(
        dir,
        "input",
        "env PS1='$ ' /bin/sh",
        &[("main", "echo READY-FOR-INPUT")],
        &[],
        &["--smoke-input", "--expect", "READY-FOR-INPUT"],
        env_remove,
        &[],
    )
}

/// The workspace smoke: session `main` with two windows, the first split
/// into three panes, every pane having printed `READY-%<id>`. Needs a
/// refreshing display for its click and keyboard part (exit 5 otherwise).
pub fn workspace_smoke_output(
    dir: &Path,
    env_remove: &[&str],
    state: &Path,
) -> Result<std::process::Output, String> {
    const SH: &str = "env PS1='$ ' /bin/sh";
    const READY: &str = "echo READY-$TMUX_PANE";
    // The smoke starts an app package in a pane: its host runs beside the
    // app, and no earlier stage is relied on to have built it.
    build(dir, &["dreamer-termapp"])?;
    isolated_app_output(
        dir,
        "workspace",
        SH,
        &[("%0", READY), ("%1", READY), ("%2", READY), ("%3", READY)],
        &[
            &["split-window", "-t", "main:0", SH],
            &["split-window", "-h", "-t", "main:0", SH],
            &["new-window", "-t", "main", SH],
            &["select-window", "-t", "main:0"],
            &["new-session", "-d", "-s", "other", SH],
        ],
        &["--smoke-workspace"],
        env_remove,
        &[
            ("DREAMER_DESKTOP_STATE_DIR", &state.to_string_lossy()),
            // Installed app packages for the contributions check; never
            // the user's configuration.
            (
                "DREAMER_CONFIG_DIR",
                &state.join("config").to_string_lossy(),
            ),
        ],
    )
}

/// The workspace smoke's second launch, against a new tmux server (a new
/// incarnation): the arrangement saved in `state` must come back.
pub fn workspace_restore_output(
    dir: &Path,
    env_remove: &[&str],
    state: &Path,
) -> Result<std::process::Output, String> {
    const SH: &str = "env PS1='$ ' /bin/sh";
    isolated_app_output(
        dir,
        "workspace-restore",
        SH,
        &[],
        // `decoy` takes the id `other` had on the first server: only a
        // restore by name, not by the stale id, lands on `other`.
        &[
            &["new-session", "-d", "-s", "decoy", SH],
            &["new-session", "-d", "-s", "other", SH],
        ],
        &["--smoke-workspace-restore"],
        env_remove,
        &[("DREAMER_DESKTOP_STATE_DIR", &state.to_string_lossy())],
    )
}

/// The clipboard smoke: copy and paste in a terminal pane, through tmux's
/// buffers, in a harness pane (a shell here), and in a native app
/// pane, with an in-memory clipboard. Session `main` has one shell pane
/// that printed `READY-%0`; the configuration is private.
pub fn clipboard_smoke_output(
    dir: &Path,
    env_remove: &[&str],
    state: &Path,
) -> Result<std::process::Output, String> {
    const SH: &str = "env PS1='$ ' /bin/sh";
    // The app pane's host runs beside the app.
    build(dir, &["dreamer-termapp"])?;
    let config = state.join("config");
    std::fs::create_dir_all(&config).map_err(|e| format!("{}: {e}", config.display()))?;
    // The harness is a plain shell: the check is about the pane the
    // palette's command opens, not about any agent.
    std::fs::write(
        config.join("dreamer.yaml"),
        "agents:\n  pi:\n    command: [env, 'PS1=$ ', /bin/sh]\n",
    )
    .map_err(|e| format!("{}: {e}", config.display()))?;
    isolated_app_output(
        dir,
        "clipboard",
        SH,
        &[("%0", "echo READY-$TMUX_PANE")],
        &[],
        &["--smoke-clipboard"],
        env_remove,
        &[
            ("DREAMER_DESKTOP_STATE_DIR", &state.to_string_lossy()),
            ("DREAMER_CONFIG_DIR", &config.to_string_lossy()),
            // The environment's git, kept from the user's configuration.
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_AUTHOR_NAME", "Gate"),
            ("GIT_AUTHOR_EMAIL", "gate@example.invalid"),
            ("GIT_COMMITTER_NAME", "Gate"),
            ("GIT_COMMITTER_EMAIL", "gate@example.invalid"),
        ],
    )
}

/// Copy and paste in every kind of pane there is, with an in-memory
/// clipboard. Needs a window that is being drawn: one that is not (screen
/// locked, display asleep) exits 5 and is recorded as not run.
fn clipboard_smoke(dir: &Path) -> Result<Done, String> {
    if !require_gui()? {
        return Ok(Done::NotRun);
    }
    let state = desktop_state_dir("clipboard");
    let out = clipboard_smoke_output(dir, &[], &state);
    let _ = std::fs::remove_dir_all(&state);
    let out = out?;
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        println!("gate:   {line}");
    }
    match out.status.code() {
        Some(0) => Ok(Done::Passed),
        Some(5) => {
            println!(
                "gate: the clipboard smoke window was not being drawn; copy and paste checks recorded as not run"
            );
            Ok(Done::NotRun)
        }
        _ => Err(smoke_failure("clipboard", &out)),
    }
}

/// A private directory for the desktop state of one gate run.
pub fn desktop_state_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("dreamer-gate-state-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

/// Tabs and panes laid out from tmux, an external split, a tab switch,
/// and (with a refreshing display) click-to-focus and typing.
/// A host's session in a desktop window, through the local daemon's
/// coordinator: typing reaches the host, a disconnect marks the window
/// stale, a reconnect resumes it. Needs a GUI session but not a refreshing
/// display (text arrives from the feeds).
fn remote_smoke(dir: &Path) -> Result<Done, String> {
    if !require_gui()? {
        return Ok(Done::NotRun);
    }
    let out = remote_smoke_output(dir, &[])?;
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        println!("gate:   {line}");
    }
    if out.status.success() {
        Ok(Done::Passed)
    } else {
        Err(smoke_failure("remote", &out))
    }
}

/// Run `dreamer --smoke-remote --host devbox`. The "host" is a second
/// isolated tmux server and daemon with private directories, reached only
/// through a stand-in `ssh` that runs the remote command in a shell, as
/// sshd does, and a `hosts.yaml` profile in a private configuration
/// directory. Nothing touches the user's tmux, SSH, or settings.
pub fn remote_smoke_output(
    dir: &Path,
    env_remove: &[&str],
) -> Result<std::process::Output, String> {
    build(dir, &["dreamer-app", "dreamer-server", "dreamer-cli"])?;
    let tmux = std::env::var("DREAMER_TMUX").unwrap_or_else(|_| "tmux".into());
    let id = std::process::id();
    let (near, far) = (
        format!("dreamer-gate-near-{id}"),
        format!("dreamer-gate-far-{id}"),
    );
    let root = PathBuf::from(format!("/tmp/drm-gate-remote-{id}"));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("config")).map_err(|e| e.to_string())?;
    for socket in [&near, &far] {
        let started = Command::new(&tmux)
            .args([
                "-L",
                socket,
                "-f",
                "/dev/null",
                "new-session",
                "-d",
                "-s",
                "main",
            ])
            .args(["-x", "100", "-y", "30", "env PS1='$ ' /bin/sh"])
            .status()
            .map_err(|e| format!("{tmux}: {e}"))?;
        if !started.success() {
            return Err("could not start an isolated tmux server".into());
        }
    }
    let typed = [(&near, "echo READY-LOCAL"), (&far, "echo READY-REMOTE")]
        .iter()
        .try_for_each(|(socket, ready)| type_line(&tmux, socket, "main", ready));
    if let Err(e) = typed {
        for socket in [&near, &far] {
            kill_server(&tmux, socket);
        }
        let _ = std::fs::remove_dir_all(&root);
        return Err(e);
    }
    // The host's tmux has another prefix than this machine's: the window
    // that shows it must follow the host's.
    let _ = Command::new(&tmux)
        .args(["-L", &far, "set-option", "-g", "prefix", "C-a"])
        .status();
    let bin = dir.join("target/debug");
    let ssh = root.join("ssh");
    std::fs::write(
        &ssh,
        format!(
            "#!/bin/sh\nwhile [ \"$1\" != -- ]; do shift; done\n\
             export DREAMER_RUNTIME_DIR='{rt}' DREAMER_STATE_DIR='{st}'\n\
             export DREAMER_FORBID_DEFAULT_TMUX=1 DREAMER_DAEMON='{daemon}'\n\
             exec /bin/sh -c \"exec $3\"\n",
            rt = root.join("far/rt").display(),
            st = root.join("far/st").display(),
            daemon = bin.join("dreamerd").display(),
        ),
    )
    .map_err(|e| e.to_string())?;
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| e.to_string())?;
    }
    let tmux_path = which(&tmux).unwrap_or_else(|| PathBuf::from(&tmux));
    std::fs::write(
        root.join("config/hosts.yaml"),
        format!(
            "hosts:\n  - name: devbox\n    destination: devbox\n    dream: '{}'\n    tmux: '{}'\n    tmux_socket: '{far}'\n",
            bin.join("dream").display(),
            tmux_path.display(),
        ),
    )
    .map_err(|e| e.to_string())?;
    let mut app = Command::new(bin.join("dreamer"));
    for var in env_remove {
        app.env_remove(var);
    }
    let out = app
        .args([
            "--smoke-remote",
            "--host",
            "devbox",
            "-L",
            &near,
            "--tmux",
            &tmux,
        ])
        .env("DREAMER_RUNTIME_DIR", root.join("rt"))
        .env("DREAMER_STATE_DIR", root.join("st"))
        .env("DREAMER_CONFIG_DIR", root.join("config"))
        .env("DREAMER_DESKTOP_STATE_DIR", root.join("desktop"))
        .env("DREAMER_FORBID_DEFAULT_TMUX", "1")
        .env("DREAMER_SSH", &ssh)
        .env("DREAMER_TEST_BACKOFF_MS", "200")
        .output();
    for lock in ["rt/dreamerd.lock", "far/rt/dreamerd.lock"] {
        if let Some(pid) = std::fs::read_to_string(root.join(lock))
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
        {
            let _ = Command::new("kill").arg(pid.to_string()).status();
        }
    }
    for socket in [&near, &far] {
        kill_server(&tmux, socket);
    }
    let out = out.map(|out| with_desktop_log(out, &root.join("st")));
    let _ = std::fs::remove_dir_all(&root);
    out.map_err(|e| format!("dreamer: {e}"))
}

/// `program` resolved on `PATH` (the remote side gets an absolute path).
fn which(program: &str) -> Option<PathBuf> {
    if program.contains('/') {
        return Some(PathBuf::from(program));
    }
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|d| d.join(program))
            .find(|p| p.is_file())
    })
}

/// Pixel evidence (#89): reference scenes captured in both of Dreamer's
/// schemes and checked: the scheme's background is the main color (one
/// theme across terminals and chrome) and its green, which the scene
/// prints, is drawn. The images stay in `target/gate/screens/`. Not run on
/// a locked screen, or without Screen Recording permission.
fn screens(dir: &Path) -> Result<Done, String> {
    if !cfg!(target_os = "macos") || !require_refreshing_display()? {
        return Ok(Done::NotRun);
    }
    // Dreamer's two schemes (terminal-core's DREAMER_DARK and DREAMER_LIGHT):
    // background, and green (ANSI 2), which single-pane prints.
    let out = crate::util::repo_root().join("target/gate/screens");
    for (skin, background, green) in [
        ("dark", 0x14_16_1a, 0x81_c9_95),
        ("light", 0xf6_f6_f4, 0x1e_7a_3c),
    ] {
        let path = out.join(format!("single-pane-{skin}.png"));
        let check = |p: &Path| crate::scenes::check_capture(p, background, green);
        let summary = match crate::scenes::capture_checked(dir, "single-pane", skin, &path, check) {
            Ok(summary) => summary,
            Err(e) if e.contains("could not capture window") => {
                println!(
                    "gate: screen capture is not allowed for this terminal (System Settings > \
                     Privacy & Security > Screen & System Audio Recording); recorded as not run"
                );
                return Ok(Done::NotRun);
            }
            Err(e) => return Err(e),
        };
        println!("gate:   screen: {} ({summary})", path.display());
    }
    if components_scene(dir, &out)? == Done::NotRun {
        return Ok(Done::NotRun);
    }
    // The theme switched live (#265): every pane and the chrome take the
    // new scheme in the same window, and a program's own background
    // (OSC 11) stays as it set it.
    let (before, after) = (
        out.join("theme-switch-before.png"),
        out.join("theme-switch-after.png"),
    );
    // The same app just opened and drew two windows, so a third that does
    // not appear means the display stopped serving it (asleep, or locked
    // between captures): not run, never a pass.
    match crate::scenes::capture_switch(dir, "gruvbox-dark", &before, &after) {
        Ok(()) => {}
        Err(e) if e.contains("opened no window") => {
            println!(
                "gate: the theme-switch window never appeared after two that did (display asleep or locked?); the theme switch is recorded as not run"
            );
            return Ok(Done::NotRun);
        }
        Err(e) => return Err(e),
    }
    let own = 0x40_20_20;
    let summary = crate::scenes::check_capture(&before, 0x14_16_1a, 0x81_c9_95)?;
    println!("gate:   screen: {} ({summary})", before.display());
    // The pane sets its own background after the window's first frame. If
    // even that is not in the first capture, the window is not being
    // repainted (the screen locked, or another app came to the front), and
    // the switch cannot be judged: not run, never a failure or a pass.
    if crate::scenes::share_of(&before, own)? < 0.05 {
        println!(
            "gate: the window stopped repainting after its first frame (screen locked, or not in front); the theme switch is recorded as not run"
        );
        return Ok(Done::NotRun);
    }
    // The marker is printed after the switch. Without it the window
    // stopped repainting between the captures (#370): not run, never a
    // pass, and not a failure of the switch.
    if !crate::scenes::switch_marked(&after)? {
        println!(
            "gate: the window stopped repainting after the theme switch (screen locked, or not in front); the theme switch is recorded as not run"
        );
        return Ok(Done::NotRun);
    }
    let summary = crate::scenes::check_capture(&after, 0x28_28_28, 0x98_97_1a)?;
    println!("gate:   screen: {} ({summary})", after.display());
    let old = crate::scenes::share_of(&after, 0x14_16_1a)?;
    if old > 0.005 {
        return Err(format!(
            "{}: {:.1}% of the window still has the old background",
            after.display(),
            old * 100.0
        ));
    }
    for p in [&before, &after] {
        let kept = crate::scenes::share_of(p, own)?;
        if kept < 0.05 {
            return Err(format!(
                "{}: the pane's own OSC 11 background covers only {:.1}%",
                p.display(),
                kept * 100.0
            ));
        }
    }
    println!(
        "gate:   screen: the switch to gruvbox-dark reached every pane and the chrome; the OSC 11 background stayed"
    );
    Ok(Done::Passed)
}

/// Live and image previews: a template app opened as a preview pane in
/// the desktop (`dream app preview --open`), drawn by the desktop as a PNG
/// (`--png`) whose pixels are the scheme's in both skins, and a save to
/// its `app.ts` shown in the pane within a second. The images stay in
/// `target/gate/screens/`. Not run on a locked screen, without Screen
/// Recording permission, or when the window stops repainting.
fn app_preview(dir: &Path) -> Result<Done, String> {
    if !cfg!(target_os = "macos") || !require_refreshing_display()? {
        return Ok(Done::NotRun);
    }
    let out = crate::util::repo_root().join("target/gate/screens");
    match crate::preview::check(dir, &out)? {
        crate::preview::Outcome::Passed(lines) => {
            for l in lines {
                println!("gate:   {l}");
            }
            Ok(Done::Passed)
        }
        crate::preview::Outcome::NotRun(why) => {
            println!("gate: {why}; the preview check is recorded as not run");
            Ok(Done::NotRun)
        }
    }
}

/// The reference app's components in both skins: the app as a registered
/// app pane, drawn natively, beside the same app started from a shell,
/// drawn as a terminal interface. Checked: the scheme's background (or the
/// app pane's surface) is the main color, the accent is drawn, a native
/// badge is on its danger surface, and the terminal's badge is in the
/// scheme's red. A window that drew neither app (it stopped repainting
/// after its first frame) is recorded as not run.
fn components_scene(dir: &Path, out: &Path) -> Result<Done, String> {
    // Per skin: background, the chrome's surface, the accent, the danger
    // surface (a native badge), and ANSI red (the terminal's badge).
    for (skin, background, surface, accent, danger_surface, red) in [
        (
            "dark", 0x14_16_1a, 0x10_1216, 0x8a_b4_f8, 0x5a_2a_2a, 0xf2_8b_82,
        ),
        (
            "light", 0xf6_f6_f4, 0xec_eb_e7, 0x2f_6f_de, 0xfb_e3_e0, 0xb3_26_1e,
        ),
    ] {
        let path = out.join(format!("app-components-{skin}.png"));
        crate::scenes::capture(dir, "app-components", skin, &path)?;
        let native = crate::scenes::share_of(&path, danger_surface)?;
        // The terminal's red is saturated: allow for color management.
        let terminal = crate::scenes::share_near(&path, red, 28)?;
        if native < 0.000_2 && terminal < 0.000_2 {
            println!(
                "gate: the window did not draw the reference app (screen locked, or not in front); the component scenes are recorded as not run"
            );
            return Ok(Done::NotRun);
        }
        let summary = crate::scenes::check_capture(&path, background, accent)
            .or_else(|_| crate::scenes::check_capture(&path, surface, accent))?;
        for (share, what) in [(native, "natively"), (terminal, "as a terminal interface")] {
            if share < 0.000_2 {
                return Err(format!(
                    "{}: the reference app's badges are not drawn {what} ({:.3}%)",
                    path.display(),
                    share * 100.0
                ));
            }
        }
        println!(
            "gate:   screen: {} ({summary}; badges natively {:.2}%, in the terminal {:.2}%)",
            path.display(),
            native * 100.0,
            terminal * 100.0
        );
    }
    Ok(Done::Passed)
}

fn workspace_smoke(dir: &Path) -> Result<Done, String> {
    if !require_gui()? {
        return Ok(Done::NotRun);
    }
    let state = desktop_state_dir("mac");
    let out = workspace_smoke_output(dir, &[], &state)?;
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        println!("gate:   {line}");
    }
    let first = match out.status.code() {
        Some(0) => Done::Passed,
        Some(5) => {
            println!(
                "gate: the display did not refresh; workspace sizing, click, keyboard, drag, and decoration checks recorded as not run"
            );
            Done::NotRun
        }
        _ => {
            let _ = std::fs::remove_dir_all(&state);
            return Err(smoke_failure("workspace", &out));
        }
    };
    // A second launch on a new tmux server restores the arrangement.
    let again = workspace_restore_output(dir, &[], &state);
    let _ = std::fs::remove_dir_all(&state);
    let again = again?;
    for line in String::from_utf8_lossy(&again.stdout).lines() {
        println!("gate:   {line}");
    }
    match again.status.code() {
        Some(0) => Ok(first),
        // The same display that did not refresh for the first launch: not
        // run, like it, rather than failed.
        Some(5) => {
            println!(
                "gate: the display did not refresh; the workspace restore check recorded as not run"
            );
            Ok(Done::NotRun)
        }
        _ => Err(smoke_failure("workspace restore", &again)),
    }
}

/// The packages every on-screen stage builds, whichever of them it
/// starts. Built as one set, cargo leaves the programs in `target/debug`
/// as they are from one stage to the next; built as different sets, it
/// resolves features anew for each and puts a newly linked `dreamer`
/// in place of the last, which the gate's guest then fails to start
/// ("No such file or directory") while it still answers for the old file.
pub(crate) const PROGRAMS: [&str; 4] = [
    "dreamer-app",
    "dreamer-server",
    "dreamer-cli",
    "dreamer-termapp",
];

/// `cargo build` in `dir` of [`PROGRAMS`], which hold all of `packages`;
/// nothing where the host built them already ([`prebuilt`]).
fn build(dir: &Path, packages: &[&str]) -> Result<(), String> {
    if prebuilt() {
        return Ok(());
    }
    debug_assert!(packages.iter().all(|p| PROGRAMS.contains(p)));
    let packages = PROGRAMS;
    let mut cmd = clean_git_env(Command::new("cargo"));
    cmd.args(["build", "--locked"]).current_dir(dir);
    for p in packages {
        cmd.args(["-p", p]);
    }
    let status = cmd.status().map_err(|e| format!("cargo build: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("building {} failed", packages.join(", ")))
    }
}

/// Run `dreamer --attach 0 <args>` against an isolated tmux server whose
/// pane runs `command`, with private daemon directories and the
/// default-tmux guard, returning the app's output. `setup` is tmux commands
/// run on that server first; each `(target, line)` of `typed` is then typed
/// into the shell in `target`, once that shell is at its prompt (see
/// [`type_line`]). `env_remove` names variables the app must not see, and
/// `env` sets others.
#[allow(clippy::too_many_arguments)]
fn isolated_app_output(
    dir: &Path,
    name: &str,
    command: &str,
    typed: &[(&str, &str)],
    setup: &[&[&str]],
    args: &[&str],
    env_remove: &[&str],
    env: &[(&str, &str)],
) -> Result<std::process::Output, String> {
    build(dir, &["dreamer-app", "dreamer-server"])?;
    let tmux = std::env::var("DREAMER_TMUX").unwrap_or_else(|_| "tmux".into());
    let socket = format!("dreamer-gate-{name}-{}", std::process::id());
    let root = PathBuf::from(format!("/tmp/drm-gate-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let started = Command::new(&tmux)
        .args([
            "-L",
            &socket,
            "-f",
            "/dev/null",
            "new-session",
            "-d",
            "-s",
            "main",
            "-x",
            "100",
            "-y",
            "30",
        ])
        .arg(command)
        .status()
        .map_err(|e| format!("{tmux}: {e}"))?;
    if !started.success() {
        return Err("could not start an isolated tmux server".into());
    }
    for cmd in setup {
        let _ = Command::new(&tmux)
            .args(["-L", &socket])
            .args(*cmd)
            .status();
    }
    let typed = typed
        .iter()
        .try_for_each(|(target, line)| type_line(&tmux, &socket, target, line));
    if let Err(e) = typed {
        kill_server(&tmux, &socket);
        return Err(e);
    }
    let mut app = Command::new(dir.join("target/debug/dreamer"));
    for var in env_remove {
        app.env_remove(var);
    }
    for (k, v) in env {
        app.env(k, v);
    }
    let out = app
        .args(args)
        .args(["--attach", "0", "-L", &socket, "--tmux", &tmux])
        .env("DREAMER_RUNTIME_DIR", root.join("rt"))
        .env("DREAMER_STATE_DIR", root.join("st"))
        .env("DREAMER_FORBID_DEFAULT_TMUX", "1")
        .output();
    // Clean up the daemon and the isolated server whatever happened.
    if let Some(pid) = std::fs::read_to_string(root.join("rt/dreamerd.lock"))
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
    {
        let _ = Command::new("kill").arg(pid.to_string()).status();
    }
    kill_server(&tmux, &socket);
    let out = out.map(|out| with_desktop_log(out, &root.join("st")));
    let _ = std::fs::remove_dir_all(&root);
    out.map_err(|e| format!("dreamer: {e}"))
}

/// `out` with the desktop's log from `state` added to its standard error.
///
/// The desktop sends its standard error to `dreamer.log` in its state
/// directory when no terminal reads it, as here, where a pipe does: a
/// smoke's reason for stopping is written there, and the run's folder is
/// removed after it.
fn with_desktop_log(mut out: std::process::Output, state: &Path) -> std::process::Output {
    if let Ok(log) = std::fs::read(state.join("dreamer.log")) {
        if !out.stderr.is_empty() && !out.stderr.ends_with(b"\n") {
            out.stderr.push(b'\n');
        }
        out.stderr.extend_from_slice(&log);
    }
    out
}

/// How many of a failed smoke's last lines its failure quotes.
const FAILURE_LINES: usize = 12;

/// The last `n` lines of `text` with anything on them.
fn last_lines(text: &str, n: usize) -> Vec<&str> {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.is_empty())
        .collect();
    lines[lines.len().saturating_sub(n)..].to_vec()
}

/// Why the `what` smoke failed, for the stage's result: how it exited and
/// the last lines it wrote, to standard error (and the desktop's log, see
/// [`with_desktop_log`]) and to standard output. A smoke says why it
/// stopped on either, and its last progress line says how far it came.
pub(crate) fn smoke_failure(what: &str, out: &std::process::Output) -> String {
    let (stderr, stdout) = (
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout),
    );
    let said = last_lines(&stderr, FAILURE_LINES);
    let printed = last_lines(&stdout, FAILURE_LINES);
    let mut message = format!("{what} smoke failed ({})", out.status);
    match (said.is_empty(), printed.is_empty()) {
        (true, true) => message.push_str(", and it wrote nothing"),
        (false, true) => {
            let _ = write!(message, ":\n{}", said.join("\n"));
        }
        (true, false) => {
            let _ = write!(message, "; its output ended:\n{}", printed.join("\n"));
        }
        (false, false) => {
            let _ = write!(
                message,
                ":\n{}\nits output ended:\n{}",
                said.join("\n"),
                printed.join("\n")
            );
        }
    }
    message
}

/// Stop the isolated tmux server on `socket`, if it still runs.
fn kill_server(tmux: &str, socket: &str) {
    crate::util::stop_tmux_server(tmux, socket);
}

/// How long a shell may take to come to its prompt, or to show what was
/// typed. Generous: a loaded machine can take seconds to start a shell.
const PROMPT_WAIT: Duration = Duration::from_secs(30);

/// The last line of a screen with anything on it, without trailing spaces.
fn last_line(screen: &str) -> Option<&str> {
    screen.lines().map(str::trim_end).rfind(|l| !l.is_empty())
}

/// Whether a screen's last line is a shell's prompt with nothing typed
/// after it: it ends in `$` or `#`.
fn at_prompt(screen: &str) -> bool {
    last_line(screen).is_some_and(|l| l.ends_with('$') || l.ends_with('#'))
}

/// Type a command line into the shell in `target` of the isolated tmux
/// server on `socket`, once the shell waits for one, and press Enter once
/// tmux shows the typed text.
///
/// A terminal echoes what is typed the moment it is typed, wherever the
/// cursor is. Typed right after `new-session`, before the shell's first
/// prompt, a command's output lands on the prompt's line (`$ READY`), and
/// a smoke that waits for a line that is `READY` and nothing else fails.
/// At the prompt the shell has written everything and waits to read.
///
/// For a shell only, and one whose prompt ends in `$` or `#`: the gate's
/// sessions run `env PS1='$ ' /bin/sh`.
pub(crate) fn type_line(tmux: &str, socket: &str, target: &str, line: &str) -> Result<(), String> {
    let run = |args: &[&str]| {
        let out = Command::new(tmux)
            .args(["-L", socket])
            .args(args)
            .output()
            .map_err(|e| format!("{tmux}: {e}"))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            Err(format!(
                "tmux {args:?} failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ))
        }
    };
    // What tmux shows in the pane, wrapped lines joined, once `done` holds.
    let wait = |what: &str, done: &dyn Fn(&str) -> bool| {
        let deadline = Instant::now() + PROMPT_WAIT;
        loop {
            let screen = run(&["capture-pane", "-p", "-J", "-t", target])?;
            if done(&screen) {
                return Ok::<_, String>(screen);
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "{what} in {target} within {PROMPT_WAIT:?}; tmux shows:\n{screen}"
                ));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let before = wait("the shell never came to its prompt", &at_prompt)?;
    if !line.trim().is_empty() {
        run(&["send-keys", "-t", target, "-l", line])?;
        wait("the typed line never showed", &|s| {
            last_line(s) != last_line(&before)
        })?;
    }
    run(&["send-keys", "-t", target, "Enter"])?;
    Ok(())
}

fn bundle_smoke(dir: &Path) -> Result<Done, String> {
    use crate::package::{Profile, build_bundle, launch_smoke, verify_bundle};
    let out = dir.join("target").join("gate-bundle");
    let app = if prebuilt() {
        out.join("Dreamer.app")
    } else {
        let app = build_bundle(dir, Profile::Debug, &out)?;
        verify_bundle(&app)?;
        app
    };
    if !require_gui()? {
        return Ok(Done::NotRun);
    }
    let output = launch_smoke(&app)?;
    for line in output.lines() {
        println!("gate:   {line}");
    }
    Ok(Done::Passed)
}

/// The web stage's builds and its checks without a screen: clippy with
/// the web feature, the bundle and the component, and adding the component
/// with the bundle's `dream`. `None` without the web engine's dependencies.
fn web_bundle(dir: &Path) -> Result<Option<(PathBuf, PathBuf)>, String> {
    let Some(web) = crate::web::provisioned()? else {
        println!(
            "gate: the web engine is not provisioned (cargo xtask deps web); web panes recorded as not run"
        );
        return Ok(None);
    };
    let clippy = clean_git_env(Command::new("cargo"))
        .args([
            "clippy",
            "--locked",
            "--package",
            "dreamer-app",
            "--package",
            "web-engine",
            "--package",
            "cef-sys",
            "--package",
            "dreamer-web-component",
            "--all-targets",
            "--features",
            "dreamer-app/web",
            "--",
            "-D",
            "warnings",
        ])
        .envs(web.env())
        .current_dir(dir)
        .status()
        .map_err(|e| format!("cargo clippy: {e}"))?;
    if !clippy.success() {
        return Err("clippy with the web feature failed".into());
    }
    let (app, component) = crate::web::bundle(dir, crate::package::Profile::Debug, &web)?;
    let data = dir.join("target/gate/web-data");
    let added = crate::web::check_install(&app, &component, &data);
    let _ = std::fs::remove_dir_all(&data);
    for line in added? {
        println!("gate:   {line}");
    }
    // The guest builds nothing, the example for the WebAssembly checks
    // included.
    if part() == BUILDS {
        crate::web::keep_wasm_example(&app)?;
    }
    Ok(Some((app, component)))
}

/// Web panes and the Dreamer Web component (macOS), when `cargo xtask deps
/// web` has provisioned the pinned CEF, so this is the stage a Chromium
/// update passes: the desktop with its `web` feature passes clippy; it
/// bundles without Chromium, and the component (the framework and its
/// helper apps, each signed) is built beside it, and a helper loads the
/// framework; the bundle's `dream web status` says, with an empty data
/// directory, how to add the component, and `dream web install` adds it;
/// and, with a refreshing display, the desktop draws pages with Chromium
/// from the installed component, checked in captures of the window.
/// Without CEF, or without a display that refreshes, recorded as not run.
fn web_panes(dir: &Path) -> Result<Done, String> {
    let (app, component) = if prebuilt() {
        crate::web::bundled_copy(dir)?
    } else {
        match web_bundle(dir)? {
            Some(built) => built,
            None => return Ok(Done::NotRun),
        }
    };
    if !require_refreshing_display()? {
        return Ok(Done::NotRun);
    }
    let smoke = crate::web::smoke(&app, &component, &dir.join("target/gate/web"));
    if prebuilt() {
        // The copy made for this run.
        let _ = std::fs::remove_dir_all(app.parent().unwrap_or(&app));
    }
    match smoke? {
        crate::web::Smoke::Passed(lines) => {
            for line in lines {
                println!("gate:   {line}");
            }
            Ok(Done::Passed)
        }
        crate::web::Smoke::NotRun(lines) => {
            for line in lines.lines() {
                println!("gate:   {line}");
            }
            println!("gate: the web pane was not being drawn; web pane checks recorded as not run");
            Ok(Done::NotRun)
        }
    }
}

/// The release's two macOS artifacts: the base bundle (no Chromium) and
/// its zip, unpacked and launched outside the source tree, and the Dreamer
/// Web zip, added with the unpacked app's `dream web install` into an
/// empty data directory ([`crate::fresh::mac_check`]).
fn package_away_from_tree(dir: &Path) -> Result<Done, String> {
    use crate::package::{Profile, macos_packages, smoke_from_zip};
    let out = dir.join("target").join("package");
    let zip = if prebuilt() {
        crate::package::app_zip_in(&out)?
    } else {
        let web = crate::deps::ensure_web(&crate::manifest::Manifest::load()?)?;
        let made = macos_packages(dir, Profile::Release, &out, &web, &Default::default())?;
        println!("gate:   {}", made.zip.display());
        println!("gate:   {}", made.component_zip.display());
        for line in crate::fresh::mac_check(dir)? {
            println!("gate:   {line}");
        }
        // The guest launches the unpacked app; what is in the zip is
        // verified here, where the tools for that are.
        if part() == BUILDS {
            crate::package::verify_zip(&made.zip)?;
        }
        made.zip
    };
    if !require_gui()? {
        return Ok(Done::NotRun);
    }
    let output = smoke_from_zip(&zip)?;
    for line in output.lines() {
        println!("gate:   {line}");
    }
    Ok(Done::Passed)
}

/// Packages the gate's ARM64 Linux image adds to `ubuntu:24.04`: the build
/// tools, GPUI's Linux build dependencies (for clippy; the same list as the
/// GUI dependencies in `.github/workflows/ci.yml`), the tmux baseline's
/// build dependencies, and OpenSSH plus `pkill` for remote acceptance.
const ARM64_PACKAGES: &[&str] = &[
    "build-essential",
    "pkg-config",
    "curl",
    "ca-certificates",
    "xz-utils",
    "git",
    "libclang-dev",
    "python3",
    "libfontconfig-dev",
    "libfreetype-dev",
    "libwayland-dev",
    "libxkbcommon-dev",
    "libxkbcommon-x11-dev",
    "libx11-xcb-dev",
    "libxcb1-dev",
    "libvulkan-dev",
    "libevent-dev",
    "libncurses-dev",
    "bison",
    "openssh-server",
    "openssh-client",
    "procps",
];

/// Raise when the image changes in a way the package list does not show.
const ARM64_IMAGE_REVISION: u32 = 1;

/// The Dockerfile of the gate's ARM64 image. Its hash names the image, so a
/// changed package list builds a new one.
fn arm64_dockerfile() -> String {
    format!(
        "# dreamer gate ARM64 Linux image, revision {ARM64_IMAGE_REVISION}\n\
         FROM ubuntu:24.04\n\
         ENV DEBIAN_FRONTEND=noninteractive\n\
         RUN apt-get update -qq \\\n \
         && apt-get install -y -qq --no-install-recommends {} \\\n \
         && rm -rf /var/lib/apt/lists/* \\\n \
         && mkdir -p /run/sshd\n",
        ARM64_PACKAGES.join(" ")
    )
}

/// `dreamer-gate-arm64:<hash of the Dockerfile>`. FNV-1a, so the name does
/// not change with the Rust release that built xtask.
fn arm64_image_tag(dockerfile: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in dockerfile.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("dreamer-gate-arm64:{:012x}", h >> 16)
}

/// The gate's ARM64 image, built on first use (or when its Dockerfile
/// changed); older builds of it are removed.
pub(crate) fn ensure_arm64_image() -> Result<String, String> {
    use std::io::Write as _;
    let dockerfile = arm64_dockerfile();
    let tag = arm64_image_tag(&dockerfile);
    let present = Command::new("docker")
        .args(["image", "inspect", "--format", "{{.Id}}", &tag])
        .output()
        .is_ok_and(|o| o.status.success());
    if present {
        println!("gate:   image {tag}");
        return Ok(tag);
    }
    println!("gate:   building image {tag} (once per package list)");
    let mut child = Command::new("docker")
        .args(["build", "--platform", "linux/arm64", "-t", &tag, "-"])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("docker build: {e}"))?;
    child
        .stdin
        .take()
        .ok_or("docker build: no stdin")?
        .write_all(dockerfile.as_bytes())
        .map_err(|e| format!("docker build: {e}"))?;
    let status = child.wait().map_err(|e| format!("docker build: {e}"))?;
    if !status.success() {
        return Err(format!("building the image {tag} failed"));
    }
    if let Ok(out) = Command::new("docker")
        .args([
            "image",
            "ls",
            "dreamer-gate-arm64",
            "--format",
            "{{.Repository}}:{{.Tag}}",
        ])
        .output()
    {
        for old in String::from_utf8_lossy(&out.stdout).lines() {
            if old != tag {
                let _ = Command::new("docker")
                    .args(["image", "rm", old])
                    .stdout(std::process::Stdio::null())
                    .status();
            }
        }
    }
    Ok(tag)
}

/// Native ARM64 Linux checks in a container when a container runtime is
/// running; otherwise recorded as not run. In order: clippy on
/// Linux (code behind `cfg(target_os = "macos")` hides nothing there), the
/// headless crates' tests against the pinned tmux, and the remote
/// acceptance cases through real OpenSSH (`cargo xtask remote-acceptance`,
/// as root with a private sshd on a loopback port).
///
/// Only on an ARM64 host: elsewhere the container runs under qemu user
/// emulation, which takes most of an hour and shows the emulator as each
/// process's executable, so agent recognition fails for reasons that are
/// not the product's. `full.yml` covers the ARM64 cross-build there.
fn arm64_container(dir: &Path) -> Result<Done, String> {
    if std::env::consts::ARCH != "aarch64" {
        println!(
            "gate: {} host; the ARM64 Linux suite runs only on an ARM64 host (recorded as not run)",
            std::env::consts::ARCH
        );
        return Ok(Done::NotRun);
    }
    // `docker info` exits 0 even when Docker Desktop failed to start, so
    // require an actual server version.
    let docker_up = Command::new("docker")
        .args(["version", "--format", "{{.Server.Version}}"])
        .output()
        .is_ok_and(|o| o.status.success() && !String::from_utf8_lossy(&o.stdout).trim().is_empty());
    if !docker_up {
        println!("gate: no container runtime running; ARM64 Linux suite recorded as not run");
        return Ok(Done::NotRun);
    }
    let image = ensure_arm64_image()?;
    // `ulimit -c 0`: one test makes dreamerd abort on purpose, and the
    // container would otherwise write its core into the mounted tree.
    // Only this checkout's target is kept in the shared cache volume; the
    // others belong to gate worktrees that have since been rebuilt.
    // `USER`: remote acceptance logs in to its sshd as this user.
    let script = "set -e; ulimit -c 0; export USER=root; mkdir -p /run/sshd; \
        find /root/.cache -maxdepth 1 -name 'dreamer-target-*' ! -path \"$CARGO_TARGET_DIR\" -exec rm -rf {} +; \
        command -v rustup >/dev/null || curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain none; \
        . \"$HOME/.cargo/env\"; \
        cargo xtask deps prepare --locked; \
        export DREAMER_TMUX=$(cargo xtask deps tmux | tail -n 1); \
        echo 'gate:   arm64: clippy'; \
        cargo clippy --workspace --all-targets --locked -- -D warnings; \
        echo 'gate:   arm64: headless tests'; \
        cargo test --locked $(cargo xtask headless --cargo-args); \
        echo 'gate:   arm64: remote acceptance'; \
        cargo xtask remote-acceptance";
    // One target directory per checkout: every checkout is mounted at the
    // same /src, and cargo judges freshness by file times, so a build from
    // another checkout's newer files could otherwise pass for this one's.
    let target = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        dir.hash(&mut h);
        format!(
            "CARGO_TARGET_DIR=/root/.cache/dreamer-target-{:016x}",
            h.finish()
        )
    };
    let mut docker = Command::new("docker");
    docker
        .args(["run", "--rm", "--platform", "linux/arm64"])
        .arg("-v")
        .arg(format!("{}:/src", dir.display()))
        .args([
            "-v",
            "dreamer-arm64-cargo:/root/.cargo",
            "-v",
            "dreamer-arm64-rustup:/root/.rustup",
            "-v",
            "dreamer-arm64-cache:/root/.cache",
            "-e",
            &target,
            "-e",
            "CARGO_INCREMENTAL=0",
            "-w",
            "/src",
            &image,
            "bash",
            "-c",
            script,
        ]);
    // Kept when the suite fails, so a failure that does not reproduce on
    // a rerun can still be read.
    let log = crate::util::repo_root().join("target/gate/logs/arm64-last-failure.log");
    let ok = run_teed(docker, &log).map_err(|e| format!("docker run: {e}"))?;
    if ok {
        let _ = std::fs::remove_file(&log);
        Ok(Done::Passed)
    } else {
        Err(format!(
            "ARM64 Linux container suite failed; output saved to {}",
            log.display()
        ))
    }
}

/// What says which tmux server a process was started in. Nothing the gate
/// runs may inherit it: a tmux command that named no server would then act
/// on the developer's own.
const TMUX_ENV: &[&str] = &["TMUX", "TMUX_PANE"];

/// Start the gate again without [`TMUX_ENV`], when it was started from a
/// tmux pane. Returns how that run ended.
fn without_tmux_env(args: &[String]) -> Option<Result<(), String>> {
    if TMUX_ENV.iter().all(|v| std::env::var_os(v).is_none()) {
        return None;
    }
    let again = || -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| format!("cannot find xtask: {e}"))?;
        let mut cmd = Command::new(exe);
        cmd.arg("gate").args(args);
        for var in TMUX_ENV {
            cmd.env_remove(var);
        }
        let status = cmd
            .status()
            .map_err(|e| format!("cannot run the gate: {e}"))?;
        if status.success() {
            Ok(())
        } else {
            // The run printed why.
            std::process::exit(status.code().unwrap_or(1))
        }
    };
    Some(again())
}

/// On macOS, keep the display awake and the user marked as active for as
/// long as the gate runs: the on-screen stages need their windows drawn,
/// and a run outlasts the screen saver's wait when nobody is at the Mac.
/// `caffeinate -u` holds for a few seconds only, so it is declared again
/// and again; each declaration resets the idle time.
fn keep_screen_in_use() {
    if !cfg!(target_os = "macos") {
        return;
    }
    let me = std::process::id().to_string();
    let _ = Command::new("caffeinate")
        .args(["-d", "-i", "-w", &me])
        .stdin(std::process::Stdio::null())
        .spawn();
    std::thread::spawn(|| {
        loop {
            let held = Command::new("caffeinate")
                .args(["-u", "-t", "20"])
                .stdin(std::process::Stdio::null())
                .status();
            if held.is_err() {
                return;
            }
        }
    });
}

pub fn run(args: &[String]) -> Result<(), String> {
    if let Some(ended) = without_tmux_env(args) {
        return ended;
    }
    keep_screen_in_use();
    let mut platform = None;
    let mut mode = Mode::Staged;
    for arg in args {
        match arg.as_str() {
            "mac" => platform = Some(Platform::Mac),
            "linux" => platform = Some(Platform::Linux),
            "--staged" => mode = Mode::Staged,
            "--full" => mode = Mode::Full,
            other => return Err(format!("unknown gate argument `{other}`")),
        }
    }
    let host = Platform::host().ok_or("the gate runs on macOS or Linux only")?;
    let platform = platform.unwrap_or(host);
    if platform != host {
        return Err(format!(
            "cannot run the {} gate on this {} host",
            platform.name(),
            host.name()
        ));
    }

    let root = repo_root();
    let tree = match mode {
        // Uses the hook's own GIT_INDEX_FILE, so partial and `-a` commits are
        // tested exactly as they will be recorded.
        Mode::Staged => git_inherited(&root, &["write-tree"])?,
        Mode::Full => git_clean(&root, &["rev-parse", "HEAD^{tree}"])?,
    };
    let scope = match mode {
        // What this branch changes since it left `origin/main`. Unknown
        // (no such ref, or nothing changed) counts as code.
        Mode::Full => git_clean(&root, &["merge-base", "origin/main", "HEAD"])
            .and_then(|base| git_clean(&root, &["diff", "--name-only", "-z", base.trim(), "HEAD"]))
            .map(|changed| prose_scope(changed.split('\0').filter(|p| !p.is_empty())))
            .unwrap_or(Scope::Code),
        Mode::Staged => {
            let changed = git_inherited(&root, &["diff", "--cached", "--name-only", "-z"])?;
            scope_for(changed.split('\0').filter(|p| !p.is_empty()))
        }
    };

    let reports = root.join("target").join("gate").join(platform.name());
    let record = reuse_record_path(&reports, &tree);
    let last_tree_path = reports.join("worktree-tree");
    // Later stages run what the reused ones built; with the build output
    // gone (cleared to free disk, say) nothing is reused.
    let built = root.join("target/gate/worktree/target/debug").is_dir();
    let reusable = match mode {
        Mode::Full if built => reusable_stages(
            std::fs::read_to_string(&record).ok().as_deref(),
            &tree,
            std::fs::read_to_string(&last_tree_path).ok().as_deref(),
        ),
        Mode::Full => Vec::new(),
        // A new staged run of this tree decides afresh what it passed.
        Mode::Staged => {
            let _ = std::fs::remove_file(&record);
            Vec::new()
        }
    };

    let worktree = prepare_worktree(&root, &tree)?;
    // Which tree the gate worktree (and so its build output) was last
    // checked out for: a `--full` run reuses only on top of that tree.
    std::fs::create_dir_all(&reports)
        .and_then(|()| std::fs::write(&last_tree_path, &tree))
        .map_err(|e| format!("cannot write {}: {e}", last_tree_path.display()))?;
    println!(
        "gate {} {}: tree {} ({})",
        platform.name(),
        if mode == Mode::Staged {
            "--staged"
        } else {
            "--full"
        },
        &tree[..12.min(tree.len())],
        if scope == Scope::Docs {
            "documentation only"
        } else {
            "code"
        },
    );

    let mut results = Vec::new();
    let mut failed = None;
    // The guest that shows the on-screen stages, if one is configured. It
    // is started at the first stage that needs it.
    let mut guest = crate::guest::Guest::configured(&root)?;
    for stage in stages(platform) {
        let command = match stage.action {
            Action::Cmd(program, args) => format!("{program} {}", args.join(" ")),
            // Built-in stages run only inside the gate itself.
            Action::Builtin(_) => format!(
                "cargo xtask gate --full   # built-in stage `{}`",
                stage.name
            ),
        };
        let wanted = match stage.when {
            When::Always => true,
            When::Code => scope == Scope::Code,
            When::Full => mode == Mode::Full && scope == Scope::Code,
        };
        let skip = failed.is_some() || !wanted;
        if skip {
            results.push(StageResult {
                name: stage.name,
                command,
                outcome: Outcome::Skipped,
                millis: 0,
                guest: None,
            });
            continue;
        }
        if stage.when != When::Full && reusable.iter().any(|r| r == stage.name) {
            println!(
                "gate: {:<8} reused  (passed in pre-commit for tree {})",
                stage.name,
                &tree[..12.min(tree.len())]
            );
            results.push(StageResult {
                name: stage.name,
                command,
                outcome: Outcome::Reused,
                millis: 0,
                guest: None,
            });
            continue;
        }
        let started = Instant::now();
        let outcome = match stage.action {
            Action::Cmd(program, args) => {
                let log = root.join("target/gate/logs").join(format!(
                    "{}-{}.log",
                    &tree[..12.min(tree.len())],
                    stage.name
                ));
                let mut cmd = clean_git_env(Command::new(program));
                cmd.args(args).current_dir(&worktree);
                // What a stage starts reads no configuration of the
                // user's: their pins would start their apps, and their
                // settings would change what a check sees.
                cmd.env("DREAMER_CONFIG_DIR", no_config()?);
                let ok =
                    run_teed(cmd, &log).map_err(|e| format!("could not run `{command}`: {e}"))?;
                if ok {
                    let _ = std::fs::remove_file(&log);
                    Outcome::Passed
                } else {
                    println!("gate: {} output saved to {}", stage.name, log.display());
                    Outcome::Failed
                }
            }
            Action::Builtin(f) => match on_screen(stage.name, f, &worktree, &mut guest) {
                Ok(Done::Passed) => Outcome::Passed,
                Ok(Done::NotRun) => Outcome::NotRun,
                Err(e) => {
                    eprintln!("gate: {}: {e}", stage.name);
                    Outcome::Failed
                }
            },
        };
        let millis = started.elapsed().as_millis();
        if outcome == Outcome::Failed {
            failed = Some(stage.name);
        }
        // Where the stage's windows were: a guest that took it over.
        let shown_in = guest
            .as_ref()
            .filter(|g| g.ran(stage.name))
            .map(|g| g.label());
        println!(
            "gate: {:<8} {:<7} {:>6} ms{}",
            stage.name,
            outcome.as_str(),
            millis,
            shown_in
                .as_ref()
                .map(|g| format!("  (in {g})"))
                .unwrap_or_default()
        );
        results.push(StageResult {
            name: stage.name,
            command,
            outcome,
            millis,
            guest: shown_in,
        });
    }

    // Stops the guest, if this run started it.
    drop(guest);
    let report = write_report(&root, platform, mode, &tree, scope, &results)?;
    println!("gate: report {}", report.display());
    if mode == Mode::Staged && failed.is_none() {
        std::fs::write(&record, reuse_record(&tree, &results))
            .map_err(|e| format!("cannot write {}: {e}", record.display()))?;
    }

    match failed {
        None => Ok(()),
        Some(name) => {
            let command = results
                .iter()
                .find(|r| r.name == name)
                .map(|r| r.command.as_str())
                .unwrap_or_default();
            Err(format!(
                "gate stage `{name}` failed.\n  reproduce: cd {} && {command}\n  \
                 fix the staged change; do not bypass the hook with --no-verify",
                worktree.display()
            ))
        }
    }
}

/// Run a built-in stage: whole, here; or, for an on-screen stage with a
/// guest configured, its builds here and its windows in the guest.
fn on_screen(
    name: &'static str,
    stage: fn(&Path) -> Result<Done, String>,
    worktree: &Path,
    guest: &mut Option<crate::guest::Guest>,
) -> Result<Done, String> {
    use std::sync::atomic::Ordering::Relaxed;
    let Some(guest) = guest.as_mut().filter(|_| GUEST_STAGES.contains(&name)) else {
        return stage(worktree);
    };
    // Most stages ask for a screen first and build after; the guest
    // builds nothing, so everything they start is built before.
    if !matches!(name, "bundle" | "web" | "package") {
        build(
            worktree,
            &[
                "dreamer-app",
                "dreamer-server",
                "dreamer-cli",
                "dreamer-termapp",
            ],
        )?;
    }
    ASKED_FOR_SCREEN.store(false, Relaxed);
    PART.store(BUILDS, Relaxed);
    let built = stage(worktree);
    PART.store(WHOLE, Relaxed);
    match built? {
        // The stage ended before it needed a screen (a dependency that is
        // not provisioned, say): that is its result.
        done if !ASKED_FOR_SCREEN.load(Relaxed) => Ok(done),
        _ => guest
            .show(name, worktree)
            .map(|shown| if shown { Done::Passed } else { Done::NotRun }),
    }
}

/// `cargo xtask gate-stage NAME DIR`: the on-screen part of one stage, from
/// what is already built in `DIR`. This is what the gate runs in a guest;
/// it exits 5 when the stage could not be judged (not run).
pub fn stage(args: &[String]) -> Result<(), String> {
    let [name, dir] = args else {
        return Err("usage: cargo xtask gate-stage NAME DIR".into());
    };
    use std::sync::atomic::Ordering::Relaxed;
    // A release's signed packages, in a folder the host shared.
    if name == "web-packaged" {
        PART.store(SHOWS, Relaxed);
        return match crate::web::smoke_shared(Path::new(dir))? {
            true => Ok(()),
            false => std::process::exit(5),
        };
    }
    let platform = Platform::host().ok_or("the gate runs on macOS or Linux only")?;
    let stage = stages(platform)
        .into_iter()
        .find(|s| s.name == name && GUEST_STAGES.contains(&s.name))
        .ok_or_else(|| format!("`{name}` is not an on-screen stage of the gate"))?;
    let Action::Builtin(run) = stage.action else {
        return Err(format!("`{name}` is not a built-in stage"));
    };
    PART.store(SHOWS, Relaxed);
    match run(Path::new(dir))? {
        Done::Passed => Ok(()),
        Done::NotRun => std::process::exit(5),
    }
}

/// Run `cmd`, echoing its output as it arrives and keeping a copy in `log`
/// so a failure can be read after the fact. Returns whether it succeeded.
fn run_teed(mut cmd: Command, log: &Path) -> std::io::Result<bool> {
    use std::io::{Read, Write};
    use std::process::Stdio;
    use std::sync::{Arc, Mutex};
    if let Some(dir) = log.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let file = Arc::new(Mutex::new(std::fs::File::create(log)?));
    let mut child = cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    fn pump<R: Read + Send + 'static>(
        mut from: R,
        to_stderr: bool,
        file: Arc<Mutex<std::fs::File>>,
    ) -> std::thread::JoinHandle<()> {
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            while let Ok(n) = from.read(&mut buf) {
                if n == 0 {
                    break;
                }
                if to_stderr {
                    let _ = std::io::stderr().write_all(&buf[..n]);
                } else {
                    let _ = std::io::stdout().write_all(&buf[..n]);
                }
                if let Ok(mut f) = file.lock() {
                    let _ = f.write_all(&buf[..n]);
                }
            }
        })
    }
    let out = child.stdout.take().map(|o| pump(o, false, file.clone()));
    let err = child.stderr.take().map(|e| pump(e, true, file.clone()));
    let status = child.wait()?;
    for t in [out, err].into_iter().flatten() {
        let _ = t.join();
    }
    Ok(status.success())
}

/// Run `cmd`, passing on each line of its output as it arrives, and return
/// how it ended with the last `keep` lines it wrote, to either stream, in
/// the order they came.
pub(crate) fn run_keeping_tail(
    mut cmd: Command,
    keep: usize,
) -> std::io::Result<(std::process::ExitStatus, Vec<String>)> {
    use std::collections::VecDeque;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::process::Stdio;
    use std::sync::{Arc, Mutex};
    let mut child = cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let last = Arc::new(Mutex::new(VecDeque::<String>::new()));
    fn pump<R: Read + Send + 'static>(
        from: R,
        to_stderr: bool,
        keep: usize,
        last: Arc<Mutex<VecDeque<String>>>,
    ) -> std::thread::JoinHandle<()> {
        std::thread::spawn(move || {
            let mut from = BufReader::new(from);
            let mut line = Vec::new();
            loop {
                line.clear();
                match from.read_until(b'\n', &mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                if to_stderr {
                    let _ = std::io::stderr().write_all(&line);
                } else {
                    let mut out = std::io::stdout();
                    let _ = out.write_all(&line);
                    let _ = out.flush();
                }
                let text = String::from_utf8_lossy(&line).trim_end().to_owned();
                if text.is_empty() {
                    continue;
                }
                if let Ok(mut last) = last.lock() {
                    if last.len() == keep {
                        last.pop_front();
                    }
                    last.push_back(text);
                }
            }
        })
    }
    let out = child
        .stdout
        .take()
        .map(|o| pump(o, false, keep, last.clone()));
    let err = child
        .stderr
        .take()
        .map(|e| pump(e, true, keep, last.clone()));
    let status = child.wait()?;
    for t in [out, err].into_iter().flatten() {
        let _ = t.join();
    }
    let last = last.lock().map(|l| l.iter().cloned().collect());
    Ok((status, last.unwrap_or_default()))
}

/// The paths a push or a pull request may change without the builds and
/// tests running: the project's own documentation, which no build reads.
/// Narrower than [`scope_for`]: a Markdown file inside a crate or a plugin
/// (a skill, a crate's README) is shipped, and a pre-commit run that
/// skipped it leaves it to the push. `.github/workflows/ci.yml` decides
/// the same for a pull request with [`PROSE`].
fn prose_scope<'a>(paths: impl IntoIterator<Item = &'a str>) -> Scope {
    let is_prose = |p: &str| {
        p.starts_with("docs/")
            || (!p.contains('/') && p.ends_with(".md"))
            || matches!(p, "LICENSE" | "NOTICE")
    };
    let mut any = false;
    for path in paths {
        any = true;
        if !is_prose(path) {
            return Scope::Code;
        }
    }
    if any { Scope::Docs } else { Scope::Code }
}

/// [`prose_scope`]'s rule as the pattern `ci.yml` matches changed paths
/// with; a test holds the two together.
#[cfg(test)]
const PROSE: &str = r"^(docs/|[^/]+\.md$|LICENSE$|NOTICE$)";

/// Classify changed paths. Anything that is not plainly documentation counts
/// as code, so an unknown file type never skips the build.
fn scope_for<'a>(paths: impl IntoIterator<Item = &'a str>) -> Scope {
    let is_doc = |p: &str| {
        p.starts_with("docs/")
            || p.ends_with(".md")
            || matches!(p, "LICENSE" | "NOTICE" | ".gitignore")
    };
    let mut any = false;
    for path in paths {
        any = true;
        if !is_doc(path) {
            return Scope::Code;
        }
    }
    if any { Scope::Docs } else { Scope::Code }
}

/// Where a passing `--staged` run of `tree` records the stages it passed.
fn reuse_record_path(reports: &Path, tree: &str) -> PathBuf {
    reports.join(format!("{tree}-staged-passed.txt"))
}

/// The record a passing `--staged` run leaves: its tree, then each stage
/// that passed. Stages that were skipped or not run are not listed.
fn reuse_record(tree: &str, results: &[StageResult]) -> String {
    let mut out = format!("tree {tree}\n");
    for r in results.iter().filter(|r| r.outcome == Outcome::Passed) {
        let _ = writeln!(out, "passed {}", r.name);
    }
    out
}

/// The stages a `--full` run of `tree` may take as passed from a
/// `--staged` run: those listed in its record, only when the record is for
/// exactly this tree and the gate worktree was last checked out for this
/// tree (so no later run of another tree has rebuilt what those stages
/// built). Anything else reuses nothing.
fn reusable_stages(record: Option<&str>, tree: &str, worktree_tree: Option<&str>) -> Vec<String> {
    let Some(record) = record else {
        return Vec::new();
    };
    if tree.is_empty() || worktree_tree.map(str::trim) != Some(tree) {
        return Vec::new();
    }
    let mut lines = record.lines();
    if lines.next() != Some(&format!("tree {tree}")) {
        return Vec::new();
    }
    lines
        .filter_map(|l| l.strip_prefix("passed "))
        .map(str::to_owned)
        .collect()
}

/// Check the tree out into `target/gate/worktree`, creating the worktree on
/// first use. Ignored files (its `target/` directory) survive between runs.
fn prepare_worktree(root: &Path, tree: &str) -> Result<PathBuf, String> {
    let dir = root.join("target").join("gate").join("worktree");
    if !dir.join(".git").exists() {
        if dir.exists() {
            std::fs::remove_dir_all(&dir)
                .map_err(|e| format!("cannot clear {}: {e}", dir.display()))?;
        }
        // A stale registration (e.g. after `cargo clean`) would block `add`.
        git_clean(root, &["worktree", "prune"])?;
        let dir_str = dir.to_str().ok_or("non-UTF-8 repository path")?;
        git_clean(
            root,
            &["worktree", "add", "--detach", "--quiet", dir_str, "HEAD"],
        )?;
    }
    git_clean(&dir, &["read-tree", "-u", "--reset", tree])?;
    Ok(dir)
}

fn write_report(
    root: &Path,
    platform: Platform,
    mode: Mode,
    tree: &str,
    scope: Scope,
    results: &[StageResult],
) -> Result<PathBuf, String> {
    let dir = root.join("target").join("gate").join(platform.name());
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let mode_name = if mode == Mode::Staged {
        "staged"
    } else {
        "full"
    };
    let path = dir.join(format!("{tree}-{mode_name}.json"));

    let overall = if results.iter().any(|r| r.outcome == Outcome::Failed) {
        "failed"
    } else {
        "passed"
    };
    let mut json = String::new();
    let _ = write!(
        json,
        "{{\n  \"tree\": \"{tree}\",\n  \"platform\": \"{}\",\n  \"mode\": \"{}\",\n  \
         \"scope\": \"{}\",\n  \"result\": \"{overall}\",\n  \"host\": \"{}-{}\",\n  \
         \"unix_time\": {},\n  \"stages\": [",
        platform.name(),
        if mode == Mode::Staged {
            "staged"
        } else {
            "full"
        },
        if scope == Scope::Docs { "docs" } else { "code" },
        std::env::consts::OS,
        std::env::consts::ARCH,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    );
    for (i, r) in results.iter().enumerate() {
        let _ = write!(
            json,
            "{}\n    {{ \"name\": \"{}\", \"result\": \"{}\", \"millis\": {}, \"command\": \"{}\"{} }}",
            if i == 0 { "" } else { "," },
            r.name,
            r.outcome.as_str(),
            r.millis,
            json_escape(&r.command),
            r.guest
                .as_ref()
                .map(|g| format!(", \"guest\": \"{}\"", json_escape(g)))
                .unwrap_or_default(),
        );
    }
    json.push_str("\n  ]\n}\n");
    std::fs::write(&path, json).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(path)
}

pub(crate) fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

pub(crate) fn clean_git_env(mut cmd: Command) -> Command {
    for var in GIT_HOOK_ENV {
        cmd.env_remove(var);
    }
    // The gate builds each revision once; incremental caches only pile up
    // (tens of GB per day of commits) without making those builds faster.
    cmd.env("CARGO_INCREMENTAL", "0");
    cmd
}

fn git_output(mut cmd: Command, dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = cmd
        .args(args)
        .current_dir(dir)
        .output()
        .map_err(|e| format!("could not run git: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// Git with the caller's environment (the hook's index and repository).
fn git_inherited(dir: &Path, args: &[&str]) -> Result<String, String> {
    git_output(Command::new("git"), dir, args)
}

/// Git with hook variables removed, resolving the repository from `dir`.
fn git_clean(dir: &Path, args: &[&str]) -> Result<String, String> {
    git_output(clean_git_env(Command::new("git")), dir, args)
}

/// An empty configuration directory, for what a check starts: the
/// defaults, whatever the user of this machine has set. Made when
/// missing, and emptied of anything a run left in it.
pub fn no_config() -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join(format!("dreamer-gate-no-config-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prompt_is_a_last_line_ending_in_dollar_or_hash() {
        assert!(at_prompt("$ \n\n"));
        assert!(at_prompt("READY-%0\nsh-5.2$\n"));
        assert!(at_prompt("# "));
        assert!(!at_prompt(""));
        assert!(!at_prompt("\n\n"));
        assert!(!at_prompt("$ echo READY"));
        assert!(!at_prompt("$ echo READY\nREADY\n"));
    }

    /// A line typed right after `new-session` runs at the shell's prompt:
    /// its output is a line of its own, as the desktop's smokes expect.
    #[test]
    fn a_line_typed_into_a_new_session_prints_a_line_of_its_own() {
        struct Server(String, String);
        impl Drop for Server {
            fn drop(&mut self) {
                kill_server(&self.0, &self.1);
            }
        }
        let tmux = std::env::var("DREAMER_TMUX").unwrap_or_else(|_| "tmux".into());
        let server = Server(
            tmux.clone(),
            format!("dreamer-xtask-type-line-{}", std::process::id()),
        );
        let socket = server.1.as_str();
        let started = Command::new(&tmux)
            .args(["-L", socket, "-f", "/dev/null", "new-session", "-d"])
            .args(["-s", "main", "-x", "100", "-y", "30"])
            .arg("env PS1='$ ' /bin/sh")
            .status()
            .expect("tmux runs");
        assert!(started.success(), "an isolated tmux server starts");
        type_line(&tmux, socket, "main", "echo FIRST-$((6*7))").expect("first line typed");
        // The second line is typed at the prompt after the first's output.
        type_line(&tmux, socket, "main", "echo SECOND-$((2+3))").expect("second line typed");
        // And an empty one waits for the prompt after the second's.
        type_line(&tmux, socket, "main", "").expect("the prompt after the second");
        let screen = Command::new(&tmux)
            .args(["-L", socket, "capture-pane", "-p", "-t", "main"])
            .output()
            .expect("tmux runs");
        let screen = String::from_utf8_lossy(&screen.stdout);
        for want in ["FIRST-42", "SECOND-5"] {
            assert!(
                screen.lines().any(|l| l.trim_end() == want),
                "no line is {want:?} in:\n{screen}"
            );
        }
    }

    /// A stand-in for a smoke: a shell that writes and exits as told.
    fn fake_smoke(script: &str) -> std::process::Output {
        Command::new("/bin/sh")
            .args(["-c", script])
            .output()
            .expect("sh runs")
    }

    #[test]
    fn a_failed_smoke_s_message_ends_with_what_it_wrote_to_either_stream() {
        let on_stdout = smoke_failure(
            "input",
            &fake_smoke("echo 'smoke: typed'; echo 'smoke: stopped on stdout'; exit 2"),
        );
        assert!(
            on_stdout.starts_with("input smoke failed (exit status: 2)"),
            "{on_stdout}"
        );
        assert!(
            on_stdout.ends_with("smoke: typed\nsmoke: stopped on stdout"),
            "{on_stdout}"
        );
        let on_stderr = smoke_failure(
            "workspace",
            &fake_smoke("echo 'smoke: never saw: the panel' >&2; exit 3"),
        );
        assert_eq!(
            on_stderr,
            "workspace smoke failed (exit status: 3):\nsmoke: never saw: the panel"
        );
        let on_both = smoke_failure(
            "input",
            &fake_smoke("echo 'smoke: came this far'; echo 'smoke: why' >&2; exit 3"),
        );
        assert!(on_both.contains("smoke: why"), "{on_both}");
        assert!(on_both.ends_with("smoke: came this far"), "{on_both}");
        // Only the end of a long output is quoted.
        let long = smoke_failure("input", &fake_smoke("seq 1 100 >&2; exit 3"));
        assert!(long.ends_with("\n99\n100"), "{long}");
        assert!(!long.contains("\n50\n"), "{long}");
        let silent = smoke_failure("input", &fake_smoke("exit 2"));
        assert_eq!(
            silent,
            "input smoke failed (exit status: 2), and it wrote nothing"
        );
    }

    /// The desktop writes its standard error to its log when a pipe reads
    /// it: what a smoke said there is in the failure.
    #[test]
    fn a_failed_smoke_s_message_has_what_the_desktop_wrote_to_its_log() {
        let state = std::env::temp_dir().join(format!("dreamer-gate-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        std::fs::create_dir_all(&state).expect("state directory");
        std::fs::write(
            state.join("dreamer.log"),
            "1.000 dreamer started, pid 1\nsmoke: stopped after 20s, still waiting for the prompt\n",
        )
        .expect("log written");
        let out = with_desktop_log(fake_smoke("echo 'smoke: typed'; exit 2"), &state);
        let _ = std::fs::remove_dir_all(&state);
        let message = smoke_failure("input", &out);
        assert!(
            message.contains("smoke: stopped after 20s, still waiting for the prompt"),
            "{message}"
        );
        // No log (the desktop wrote to the pipe): the output is as it was.
        let out = with_desktop_log(fake_smoke("echo why >&2; exit 3"), &state);
        assert_eq!(out.stderr, b"why\n");
    }

    #[test]
    fn a_command_s_last_lines_are_kept_from_both_streams_as_it_runs() {
        // The two streams are read by a thread each, so the order of
        // their lines among each other is not fixed: what is kept from
        // both is checked where nothing is dropped, and what is dropped
        // on one stream alone.
        let mut cmd = Command::new("/bin/sh");
        cmd.args([
            "-c",
            "seq 1 3; echo 'error: input smoke failed' >&2; exit 1",
        ]);
        let (status, last) = run_keeping_tail(cmd, 4).expect("sh runs");
        assert_eq!(status.code(), Some(1));
        assert_eq!(last.len(), 4, "{last:?}");
        assert!(last.contains(&"3".to_owned()), "{last:?}");
        assert!(
            last.contains(&"error: input smoke failed".to_owned()),
            "{last:?}"
        );

        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "seq 1 6"]);
        let (status, last) = run_keeping_tail(cmd, 4).expect("sh runs");
        assert!(status.success());
        assert_eq!(last, ["3", "4", "5", "6"]);
    }

    #[test]
    fn documentation_only_changes_skip_builds() {
        assert_eq!(scope_for(["README.md", "docs/scripts.md"]), Scope::Docs);
        assert_eq!(scope_for(["LICENSE", "NOTICE"]), Scope::Docs);
    }

    #[test]
    fn any_code_or_unknown_path_runs_everything() {
        assert_eq!(scope_for(["README.md", "xtask/src/main.rs"]), Scope::Code);
        assert_eq!(scope_for(["Cargo.lock"]), Scope::Code);
        assert_eq!(scope_for([".githooks/pre-commit"]), Scope::Code);
        assert_eq!(scope_for(["docs.rs"]), Scope::Code);
    }

    #[test]
    fn a_push_skips_builds_only_for_the_project_s_own_documentation() {
        assert_eq!(
            prose_scope(["README.md", "docs/images/workspace.png", "CHANGELOG.md"]),
            Scope::Docs
        );
        assert_eq!(prose_scope(["LICENSE", "NOTICE"]), Scope::Docs);
        // Shipped Markdown, and anything that is not prose.
        for shipped in [
            "crates/sdk/README.md",
            "plugins/dreamer/skills/dreamer-apps/SKILL.md",
            ".gitignore",
            "docs.rs",
            "Cargo.lock",
        ] {
            assert_eq!(
                prose_scope(["README.md", shipped]),
                Scope::Code,
                "{shipped}"
            );
        }
        assert_eq!(prose_scope(std::iter::empty()), Scope::Code);
    }

    #[test]
    fn ci_skips_builds_for_the_same_paths_as_the_push_gate() {
        let ci =
            std::fs::read_to_string(repo_root().join(".github/workflows/ci.yml")).expect("ci.yml");
        assert!(
            ci.contains(&format!("grep -vE '{PROSE}'")),
            "ci.yml must match changed paths with {PROSE}"
        );
    }

    #[test]
    fn an_empty_change_set_is_treated_as_code() {
        assert_eq!(scope_for(std::iter::empty()), Scope::Code);
    }

    fn result(name: &'static str, outcome: Outcome) -> StageResult {
        StageResult {
            name,
            command: String::new(),
            outcome,
            millis: 0,
            guest: None,
        }
    }

    #[test]
    fn full_runs_reuse_only_what_a_staged_run_of_the_same_tree_passed() {
        let record = reuse_record(
            "aaa",
            &[
                result("clippy", Outcome::Passed),
                result("live", Outcome::NotRun),
                result("arm64", Outcome::Skipped),
            ],
        );
        assert_eq!(
            reusable_stages(Some(&record), "aaa", Some("aaa\n")),
            ["clippy"]
        );
        // Another tree, a worktree since checked out for another tree, or
        // no record: nothing is reused.
        assert!(reusable_stages(Some(&record), "bbb", Some("bbb")).is_empty());
        assert!(reusable_stages(Some(&record), "aaa", Some("bbb")).is_empty());
        assert!(reusable_stages(Some(&record), "aaa", None).is_empty());
        assert!(reusable_stages(None, "aaa", Some("aaa")).is_empty());
        // A record whose content names another tree than its file name.
        let other = reuse_record("bbb", &[result("clippy", Outcome::Passed)]);
        assert!(reusable_stages(Some(&other), "aaa", Some("aaa")).is_empty());
    }

    #[test]
    fn json_escaping_handles_quotes_and_controls() {
        assert_eq!(json_escape(r#"a "b" \c"#), r#"a \"b\" \\c"#);
        assert_eq!(json_escape("x\ny"), "x\\u000ay");
    }
}
