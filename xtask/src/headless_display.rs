//! `cargo xtask gate linux-desktop --headless`: the gate on a display of
//! its own.
//!
//! Starts sway on wlroots' headless backend (no monitor, no input device,
//! the machine's GPU), with its own Wayland socket and Xwayland, and runs
//! the gate again inside it. Nothing opens in the developer's session, so
//! that session can be locked, its monitor asleep, or in use.

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::util::{capture, repo_root};

/// Set for the gate inside the compositor: what drew the windows, for
/// the report (`sway version 1.12, headless`).
pub(crate) const NAMED: &str = "DREAMER_GATE_HEADLESS";

/// The output's size. One window fills it: sway tiles.
const MODE: &str = "1920x1200";

/// The gate, with `args`, inside a headless sway started for it.
pub(crate) fn run_inside(args: &[String]) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut inner = vec!["gate".to_owned(), "linux-desktop".to_owned()];
    inner.extend(args.iter().cloned());
    if with_display(exe.as_os_str(), &inner)? {
        Ok(())
    } else {
        // The inner run printed its problems.
        Err("linux-desktop --headless: not every run passed".into())
    }
}

/// `cargo xtask headless-display -- COMMAND [ARGS]`: any command on a
/// headless display of its own, such as `cargo xtask bench gui` or
/// `cargo xtask screenshot`. Exits 1 when the command did not succeed.
pub fn run(args: &[String]) -> Result<(), String> {
    const USAGE: &str = "usage: cargo xtask headless-display -- COMMAND [ARGS]";
    let command = match args {
        [sep, command @ ..] if sep == "--" && !command.is_empty() => command,
        _ => return Err(USAGE.into()),
    };
    if !cfg!(target_os = "linux") {
        return Err("headless-display runs on Linux".into());
    }
    if !with_display(std::ffi::OsStr::new(&command[0]), &command[1..])? {
        // The command said why itself.
        std::process::exit(1);
    }
    Ok(())
}

/// `program` with `args` inside a headless sway started for it and
/// stopped afterwards. Whether the command succeeded; an error is the
/// display's, or that the command could not be started.
fn with_display(program: &std::ffi::OsStr, args: &[String]) -> Result<bool, String> {
    if std::env::var_os(NAMED).is_some_and(|v| !v.is_empty()) {
        return Err("already inside a headless display".into());
    }
    let version = capture("sway", &["--version"]).ok_or(
        "a headless display needs sway (and Xwayland, grim) installed: \
         it draws the windows on a display of its own",
    )?;
    let dir = crate::util::cargo_target(&repo_root()).join("gate/linux-desktop/headless");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let ready = dir.join("ready");
    let _ = std::fs::remove_file(&ready);
    let config = dir.join("config");
    // The command runs once sway and its Xwayland are up, with both in
    // its environment.
    std::fs::write(
        &config,
        format!(
            "output * mode {MODE} scale 1\n\
             output * bg #000000 solid_color\n\
             xwayland enable\n\
             default_border none\n\
             focus_on_window_activation focus\n\
             exec sh -c 'printf \"%s\\n%s\\n%s\\n\" \"$WAYLAND_DISPLAY\" \"$DISPLAY\" \"$SWAYSOCK\" > \"$1.tmp\" && mv \"$1.tmp\" \"$1\"' sh '{}'\n",
            ready.display()
        ),
    )
    .map_err(|e| format!("{}: {e}", config.display()))?;
    let log = std::fs::File::create(dir.join("sway.log")).map_err(|e| e.to_string())?;
    let mut sway = Command::new("sway");
    sway.arg("-c")
        .arg(&config)
        .env("WLR_BACKENDS", "headless")
        .env("WLR_LIBINPUT_NO_DEVICES", "1")
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(|e| e.to_string())?)
        .stderr(log);
    // Nothing of the session it is started from.
    for name in SESSION {
        sway.env_remove(name);
    }
    let mut sway = sway.spawn().map_err(|e| format!("sway: {e}"))?;
    let at = started(&mut sway, &ready, &dir);
    let result = at
        .as_ref()
        .map_err(Clone::clone)
        .and_then(|at| command(program, args, at, &version));
    stop(&mut sway, at.as_ref().ok().map(|at| at.sock.as_str()));
    result
}

/// The session's own display and compositor, which nothing inside the
/// headless one may reach.
const SESSION: [&str; 5] = [
    "WAYLAND_DISPLAY",
    "DISPLAY",
    "SWAYSOCK",
    "HYPRLAND_INSTANCE_SIGNATURE",
    "XAUTHORITY",
];

struct At {
    wayland: String,
    x11: String,
    sock: String,
}

/// Wait for sway to say where it listens.
fn started(sway: &mut Child, ready: &Path, dir: &Path) -> Result<At, String> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Ok(text) = std::fs::read_to_string(ready) {
            let mut lines = text.lines().map(str::to_owned);
            let (wayland, x11, sock) = (
                lines.next().unwrap_or_default(),
                lines.next().unwrap_or_default(),
                lines.next().unwrap_or_default(),
            );
            if wayland.is_empty() || sock.is_empty() {
                return Err(format!("sway did not name its display ({text:?})"));
            }
            if x11.is_empty() {
                return Err("sway started without Xwayland: is Xwayland installed?".into());
            }
            return Ok(At { wayland, x11, sock });
        }
        let ended = sway.try_wait().ok().flatten();
        if ended.is_some() || Instant::now() > deadline {
            let log = std::fs::read_to_string(dir.join("sway.log")).unwrap_or_default();
            let tail: Vec<&str> = log.lines().rev().take(8).collect();
            return Err(format!(
                "the headless sway did not start{}:\n{}",
                ended.map_or(String::new(), |s| format!(" ({s})")),
                tail.into_iter().rev().collect::<Vec<_>>().join("\n")
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The command, with the headless display as its session. Whether it
/// succeeded.
fn command(
    program: &std::ffi::OsStr,
    args: &[String],
    at: &At,
    version: &str,
) -> Result<bool, String> {
    let mut cmd = Command::new(program);
    cmd.args(args);
    for name in SESSION {
        cmd.env_remove(name);
    }
    println!(
        "headless display: {version}, Wayland {}, X11 {}",
        at.wayland, at.x11
    );
    cmd.env("WAYLAND_DISPLAY", &at.wayland)
        .env("DISPLAY", &at.x11)
        .env("SWAYSOCK", &at.sock)
        .env("XDG_CURRENT_DESKTOP", "sway")
        .env("XDG_SESSION_TYPE", "wayland")
        .env(NAMED, format!("{version}, headless, {MODE}"))
        .status()
        .map(|s| s.success())
        .map_err(|e| format!("{}: {e}", program.to_string_lossy()))
}

/// Ask sway to exit; end it if it does not.
fn stop(sway: &mut Child, sock: Option<&str>) {
    if let Some(sock) = sock {
        let _ = Command::new("swaymsg")
            .args(["-s", sock, "exit"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if matches!(sway.try_wait(), Ok(Some(_))) {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = sway.kill();
    let _ = sway.wait();
}
