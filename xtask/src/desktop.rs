//! `cargo xtask gate linux-desktop`: real-display evidence on a Linux
//! desktop. Run by a person on a machine with a graphical
//! session; not part of CI.
//!
//! Builds the tested revision, then for each display backend that the
//! session offers (native Wayland via `WAYLAND_DISPLAY`, X11 via `DISPLAY`
//! with `WAYLAND_DISPLAY` removed) launches the app's smoke run on the
//! built-in demo and on every renderer fixture, and last, when `cargo xtask
//! deps web` provisioned CEF, the web smoke the macOS gate runs, on each
//! backend (the app built with web panes). Writes a report to
//! `target/gate/linux-desktop/<commit>.json`. Both backends are required
//! unless `--allow-missing wayland|x11` is given for one of them.

use std::fmt::Write as _;
use std::process::Command;
use std::time::Instant;

use crate::util::{capture, repo_root};

#[derive(Debug)]
struct Run {
    backend: &'static str,
    input: String,
    passed: bool,
    /// The run could not check what it needed: the display did not
    /// refresh (an asleep monitor or a locked session).
    not_run: bool,
    millis: u128,
    detail: String,
}

pub fn run(args: &[String]) -> Result<(), String> {
    if !cfg!(target_os = "linux") {
        return Err("linux-desktop runs on a Linux desktop session".into());
    }
    let mut allow_missing: Vec<String> = Vec::new();
    let mut headless = false;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--allow-missing" => allow_missing.push(
                iter.next()
                    .ok_or("--allow-missing needs a backend")?
                    .clone(),
            ),
            "--headless" => headless = true,
            other => return Err(format!("unknown linux-desktop argument `{other}`")),
        }
    }
    if headless {
        let rest: Vec<String> = args
            .iter()
            .filter(|a| *a != "--headless")
            .cloned()
            .collect();
        return crate::headless_display::run_inside(&rest);
    }
    let root = repo_root();
    let commit = capture("git", &["-C", &root.to_string_lossy(), "rev-parse", "HEAD"])
        .unwrap_or_else(|| "unknown".into());
    let dirty = capture(
        "git",
        &["-C", &root.to_string_lossy(), "status", "--porcelain"],
    )
    .is_some_and(|s| !s.is_empty());

    for step in [
        vec!["xtask", "deps", "prepare", "--locked"],
        vec![
            "build",
            "--locked",
            "--package",
            "dreamer-app",
            "--package",
            "dreamer-server",
            "--package",
            "dreamer-termapp",
        ],
    ] {
        let status = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
            .args(&step)
            .current_dir(&root)
            .status()
            .map_err(|e| format!("cargo {}: {e}", step.join(" ")))?;
        if !status.success() {
            return Err(format!("cargo {} failed", step.join(" ")));
        }
    }
    let exe = crate::util::cargo_target(&root).join("debug/dreamer");
    let fixtures_dir = root.join("crates/terminal-ghostty/tests/fixtures/snapshot-src");
    let mut inputs: Vec<Option<String>> = vec![None];
    let mut names: Vec<String> = std::fs::read_dir(&fixtures_dir)
        .map_err(|e| format!("{}: {e}", fixtures_dir.display()))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "vt"))
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    names.sort();
    inputs.extend(names.into_iter().map(Some));
    // The renderer text matrix, with the statistics each must paint.
    let matrix = crate::render::expectations(&root)?;
    inputs.extend(
        matrix
            .iter()
            .map(|(p, _)| Some(p.to_string_lossy().into_owned())),
    );

    let set = |name: &str| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    let backends: [(&'static str, bool); 2] =
        [("wayland", set("WAYLAND_DISPLAY")), ("x11", set("DISPLAY"))];
    let mut runs = Vec::new();
    let mut problems = Vec::new();
    for (backend, available) in backends {
        if !available {
            let var = if backend == "wayland" {
                "WAYLAND_DISPLAY"
            } else {
                "DISPLAY"
            };
            let msg = format!(
                "{backend}: not available in this session ({var} is not set; over SSH, \
                 export the desktop session's display first, see docs/linux-desktop-gate.md)"
            );
            if allow_missing.iter().any(|b| b == backend) {
                println!("linux-desktop: {msg} (allowed)");
            } else {
                problems.push(msg);
            }
            continue;
        }
        for input in &inputs {
            let mut cmd = Command::new(&exe);
            cmd.arg("--smoke");
            // The defaults, whatever the user of this machine has set.
            if let Ok(config) = crate::gate::no_config() {
                cmd.env("DREAMER_CONFIG_DIR", config);
            }
            if let Some(path) = input {
                cmd.args(["--fixture", path]);
            }
            if backend == "x11" {
                cmd.env_remove("WAYLAND_DISPLAY");
            }
            let started = Instant::now();
            let out = cmd.output().map_err(|e| format!("launch: {e}"))?;
            let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
            let expected = if backend == "wayland" {
                "Wayland"
            } else {
                "X11"
            };
            let mut passed = out.status.success()
                && stdout.contains(&format!("smoke: backend {expected}"))
                && stdout.contains("smoke: frame presented");
            let mut mismatch = None;
            if let Some((_, e)) = input
                .as_deref()
                .and_then(|p| matrix.iter().find(|(m, _)| m.to_string_lossy() == p))
                && let Err(why) = crate::render::check(&stdout, e)
            {
                passed = false;
                mismatch = Some(why);
            }
            let label = input
                .as_deref()
                .and_then(|p| p.rsplit('/').next())
                .unwrap_or("demo")
                .to_owned();
            println!(
                "linux-desktop: {backend:<7} {label:<18} {}",
                if passed { "passed" } else { "FAILED" }
            );
            if !passed {
                problems.push(match &mismatch {
                    Some(why) => format!("{backend} {why}"),
                    None => format!("{backend} {label}: {}", out.status),
                });
            }
            runs.push(Run {
                backend,
                input: label,
                passed,
                not_run: false,
                millis: started.elapsed().as_millis(),
                detail: [stdout.trim(), String::from_utf8_lossy(&out.stderr).trim()]
                    .iter()
                    .filter(|s| !s.is_empty())
                    .copied()
                    .collect::<Vec<_>>()
                    .join("\n"),
            });
        }
        // Keys, IME commit, click, and wheel through this backend's window
        // into a shell in an isolated pane.
        let remove: &[&str] = if backend == "x11" {
            &["WAYLAND_DISPLAY"]
        } else {
            &[]
        };
        let started = Instant::now();
        let out = crate::gate::input_smoke_output(&root, remove)?;
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let expected = if backend == "wayland" {
            "Wayland"
        } else {
            "X11"
        };
        let passed = out.status.success()
            && stdout.contains(&format!("smoke: backend {expected}"))
            && stdout.contains("smoke: a program's clipboard write reached this window once");
        println!(
            "linux-desktop: {backend:<7} {:<18} {}",
            "input",
            if passed { "passed" } else { "FAILED" }
        );
        if !passed {
            problems.push(format!("{backend} input: {}", out.status));
        }
        runs.push(Run {
            backend,
            input: "input".into(),
            passed,
            not_run: false,
            millis: started.elapsed().as_millis(),
            detail: [stdout.trim(), String::from_utf8_lossy(&out.stderr).trim()]
                .iter()
                .filter(|s| !s.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join("\n"),
        });
        // Tabs and panes from tmux, an external split, click-to-focus,
        // typing, and a tab switch.
        let started = Instant::now();
        let state = crate::gate::desktop_state_dir(backend);
        let out = crate::gate::workspace_smoke_output(&root, remove, &state)?;
        // A second launch on a new tmux server must restore the arrangement.
        let again = crate::gate::workspace_restore_output(&root, remove, &state);
        let _ = std::fs::remove_dir_all(&state);
        let again = again?;
        let mut stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        stdout.push_str(&String::from_utf8_lossy(&again.stdout));
        let expected = if backend == "wayland" {
            "Wayland"
        } else {
            "X11"
        };
        let passed = out.status.success()
            && again.status.success()
            && stdout.contains(&format!("smoke: backend {expected}"))
            && stdout.contains("smoke: dragging a divider resized pane")
            && stdout.contains("smoke: a window's name was edited in its tab")
            && stdout.contains("smoke: a filter's mark was drawn")
            && stdout.contains("smoke: one app package showed the same rows")
            && stdout.contains("smoke: an installed package's palette command ran its action")
            && stdout.contains("smoke: the saved arrangement came back");
        // Exit 5: the window never got new frames, so the click, keyboard,
        // sizing, and drag checks could not run. That is missing evidence,
        // not a failure; on Wayland it means the output is off (DPMS) or
        // the session locked.
        let not_run =
            !passed && out.status.code() == Some(5) && matches!(again.status.code(), Some(0 | 5));
        println!(
            "linux-desktop: {backend:<7} {:<18} {}",
            "workspace",
            if passed {
                "passed"
            } else if not_run {
                "NOT RUN (the display did not refresh: monitor asleep or session locked?)"
            } else {
                "FAILED"
            }
        );
        if not_run {
            problems.push(format!(
                "{backend} workspace: not run; wake the monitor (or unlock) and run again"
            ));
        } else if !passed {
            problems.push(format!("{backend} workspace: {}", out.status));
        }
        runs.push(Run {
            backend,
            input: "workspace".into(),
            passed,
            not_run,
            millis: started.elapsed().as_millis(),
            detail: [stdout.trim(), String::from_utf8_lossy(&out.stderr).trim()]
                .iter()
                .filter(|s| !s.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join("\n"),
        });
        // Copy and paste in a terminal pane, through tmux, in a harness pane,
        // and in a native app pane, with an in-memory clipboard; on X11 a
        // finished selection must also become the primary selection.
        let started = Instant::now();
        let state = crate::gate::desktop_state_dir(&format!("clipboard-{backend}"));
        let out = crate::gate::clipboard_smoke_output(&root, remove, &state);
        let _ = std::fs::remove_dir_all(&state);
        let out = out?;
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let passed = out.status.success()
            && stdout.contains(&format!("smoke: backend {expected}"))
            && stdout
                .contains("smoke: terminal pane: a program's OSC 52 write reached the clipboard")
            && stdout
                .contains("smoke: tmux: a buffer set by another client reached the clipboard once")
            && stdout.contains("smoke: harness pane:")
            && stdout.contains("smoke: app pane: the prefix and an arrow moved focus")
            && stdout.contains("smoke: tmux: prefix , asked in the pane")
            && (backend != "x11"
                || stdout.contains("smoke: a finished selection became the primary selection"));
        let not_run = !passed && out.status.code() == Some(5);
        println!(
            "linux-desktop: {backend:<7} {:<18} {}",
            "clipboard",
            if passed {
                "passed"
            } else if not_run {
                "NOT RUN (the display did not refresh: monitor asleep or session locked?)"
            } else {
                "FAILED"
            }
        );
        if not_run {
            problems.push(format!(
                "{backend} clipboard: not run; wake the monitor (or unlock) and run again"
            ));
        } else if !passed {
            problems.push(format!("{backend} clipboard: {}", out.status));
        }
        runs.push(Run {
            backend,
            input: "clipboard".into(),
            passed,
            not_run,
            millis: started.elapsed().as_millis(),
            detail: [stdout.trim(), String::from_utf8_lossy(&out.stderr).trim()]
                .iter()
                .filter(|s| !s.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join("\n"),
        });
        // A host's session through the coordinator and a stand-in ssh:
        // typing reaches it, disconnect marks it stale, reconnect resumes.
        let started = Instant::now();
        let out = crate::gate::remote_smoke_output(&root, remove)?;
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let passed = out.status.success()
            && stdout.contains(&format!("smoke: backend {expected}"))
            && stdout.contains("smoke: reconnecting resumed the window")
            && stdout.contains("smoke: a host profile was added, edited, and removed")
            && stdout.contains("smoke: a theme was previewed, put back, and chosen");
        println!(
            "linux-desktop: {backend:<7} {:<18} {}",
            "remote",
            if passed { "passed" } else { "FAILED" }
        );
        if !passed {
            problems.push(format!("{backend} remote: {}", out.status));
        }
        runs.push(Run {
            backend,
            input: "remote".into(),
            passed,
            not_run: false,
            millis: started.elapsed().as_millis(),
            detail: [stdout.trim(), String::from_utf8_lossy(&out.stderr).trim()]
                .iter()
                .filter(|s| !s.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join("\n"),
        });
    }

    // An app's preview drawn as an image by the desktop, on each backend.
    for (backend, available) in backends {
        if available {
            let run = preview(&root, backend);
            if !run.passed {
                problems.push(if run.not_run {
                    format!("{backend} preview: not run: {}", run.detail)
                } else {
                    format!("{backend} preview: {}", run.detail)
                });
            }
            runs.push(run);
        }
    }

    // Web panes, on each backend: last, because it builds the app with
    // web panes.
    let mut bundle = None;
    for (backend, available) in backends {
        if available {
            runs.extend(web_panes(&root, backend, &mut bundle, &mut problems));
        }
    }

    let report = write_report(&commit, dirty, &runs)?;
    println!("linux-desktop: report {report}");
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("\n"))
    }
}

/// A template app and the charts example previewed on `backend` and drawn
/// as images by the desktop (`dream app preview --png`) in both schemes,
/// and a save shown in the pane within a second ([`crate::preview`]). The
/// images stay in `target/gate/linux-desktop/preview-<backend>/`. Not run
/// where the desktop cannot capture its window (it says which tool it
/// needs), or with the display asleep.
fn preview(root: &std::path::Path, backend: &'static str) -> Run {
    let started = Instant::now();
    let done = |passed: bool, not_run: bool, detail: String| {
        println!(
            "linux-desktop: {backend:<7} {:<18} {}",
            "preview",
            match (passed, not_run) {
                (true, _) => "passed".to_owned(),
                (false, true) => format!("NOT RUN ({detail})"),
                (false, false) => "FAILED".to_owned(),
            }
        );
        if passed {
            for line in detail.lines() {
                println!("linux-desktop:   {line}");
            }
        }
        Run {
            backend,
            input: "preview".into(),
            passed,
            not_run,
            millis: started.elapsed().as_millis(),
            detail,
        }
    };
    if crate::scenes::display_asleep() {
        return done(
            false,
            true,
            "the display is asleep; wake it and run again".into(),
        );
    }
    let headless = std::env::var_os(crate::headless_display::NAMED).is_some_and(|h| !h.is_empty());
    let out = crate::util::cargo_target(root)
        .join("gate/linux-desktop")
        .join(format!(
            "preview-{backend}{}",
            if headless { "-headless" } else { "" }
        ));
    match crate::preview::check_on(root, &out, backend == "x11") {
        Ok(crate::preview::Outcome::Passed(lines)) => done(true, false, lines.join("\n")),
        Ok(crate::preview::Outcome::NotRun(why)) => done(false, true, why),
        Err(e) => done(false, false, e),
    }
}

/// The directory of the executables built with web panes, and the
/// Dreamer Web component beside them; or why they could not be built.
type Bundle = Result<(std::path::PathBuf, std::path::PathBuf), String>;

/// The web smoke on `backend`, as the macOS gate runs it
/// ([`crate::web::smoke`]): Dreamer Web added five ways, a page drawn and
/// moved with its pane (checked in captures of the window), input in the
/// page, a web app, the browser, an agent's page tools, WebAssembly, a
/// page that ends or stops responding, pages through a host, and
/// `web.color`. One run for each group of checks. A check that cannot be
/// made here is printed as NOT RUN with its reason, and is in its
/// group's output; a group with none of its checks made is recorded as
/// not run (`"passed": false, "not_run": true`). Neither is one of
/// `problems`, which fail the gate: the reason says what is missing.
///
/// Everything is not run without the pinned CEF (`cargo xtask deps web`),
/// outside Hyprland and sway (captures need one), with the display
/// asleep, with the session locked, or when the window gets no frames.
/// Those do fail the gate: the evidence is incomplete.
fn web_panes(
    root: &std::path::Path,
    backend: &'static str,
    bundle: &mut Option<Bundle>,
    problems: &mut Vec<String>,
) -> Vec<Run> {
    let started = Instant::now();
    let not_run = |why: String, problems: &mut Vec<String>| {
        println!("linux-desktop: {backend:<7} {:<18} NOT RUN ({why})", "web");
        problems.push(format!("{backend} web: not run: {why}"));
        vec![Run {
            backend,
            input: "web".into(),
            passed: false,
            not_run: true,
            millis: started.elapsed().as_millis(),
            detail: why,
        }]
    };
    let provisioned = crate::manifest::Manifest::load()
        .and_then(|m| crate::deps::web_deps(&m))
        .ok()
        .flatten()
        .is_some();
    if !provisioned {
        return not_run(
            "the web engine is not provisioned (cargo xtask deps web)".into(),
            problems,
        );
    }
    if !crate::scenes::can_capture() {
        return not_run("captures need Hyprland or sway so far".into(), problems);
    }
    if crate::scenes::display_asleep() {
        return not_run(
            "the display is asleep; wake it and run again".into(),
            problems,
        );
    }
    if crate::scenes::session_locked() {
        return not_run(
            "the session is locked; unlock it and run again".into(),
            problems,
        );
    }
    let failed = |why: String, problems: &mut Vec<String>| {
        println!("linux-desktop: {backend:<7} {:<18} FAILED", "web");
        problems.push(format!("{backend} web: {why}"));
        vec![Run {
            backend,
            input: "web".into(),
            passed: false,
            not_run: false,
            millis: started.elapsed().as_millis(),
            detail: why,
        }]
    };
    // Built once, for both backends.
    let built = bundle
        .get_or_insert_with(|| crate::web::linux_bundle(root, crate::package::Profile::Debug));
    let (bin, component) = match built {
        Ok(built) => built.clone(),
        Err(e) => return failed(e.clone(), problems),
    };
    let headless = std::env::var_os(crate::headless_display::NAMED).is_some_and(|h| !h.is_empty());
    let out = crate::util::cargo_target(root)
        .join("gate/linux-desktop")
        .join(format!(
            "web-{backend}{}",
            if headless { "-headless" } else { "" }
        ));
    let remove: &[&str] = if backend == "x11" {
        &["WAYLAND_DISPLAY"]
    } else {
        &[]
    };
    let (output, error) = match crate::web::smoke_on(&bin, &component, &out, remove) {
        Ok(crate::web::Smoke::Passed(lines)) => (lines.join("\n"), None),
        Ok(crate::web::Smoke::NotRun(lines)) => {
            let mut runs = not_run(
                "the window or its page got no frames: monitor asleep or session locked?".into(),
                problems,
            );
            runs[0].detail = format!("{}\n{lines}", runs[0].detail);
            return runs;
        }
        Err(e) => (e.clone(), Some(e)),
    };
    let millis = started.elapsed().as_millis();
    let mut runs = Vec::new();
    // The first group short of its checks is where a failed smoke
    // stopped; what comes after it was not reached.
    let mut stopped = false;
    for group in crate::web::checks(&output) {
        let name = format!("web {}", group.name);
        let complete = group.complete() || (error.is_none() && group.expected == 0);
        let made = group.passed.len();
        let (passed, skipped, said) = if complete && made > 0 {
            (true, false, format!("passed ({made})"))
        } else if complete || (error.is_none() && made == 0) {
            (false, true, "NOT RUN".to_owned())
        } else if stopped {
            (false, true, "NOT RUN (a check before it failed)".to_owned())
        } else {
            stopped = true;
            (
                false,
                false,
                format!("FAILED ({made} of {} passed)", group.expected),
            )
        };
        println!("linux-desktop: {backend:<7} {name:<18} {said}");
        for why in &group.not_run {
            println!("linux-desktop: {backend:<7} {name:<18} NOT RUN: {why}");
        }
        let mut detail = group.passed.clone();
        detail.extend(group.not_run.iter().map(|why| format!("not run: {why}")));
        if !passed && !skipped {
            detail.extend(error.clone());
            problems.push(format!(
                "{backend} {name}: {}",
                error.as_deref().unwrap_or("failed")
            ));
        }
        runs.push(Run {
            backend,
            input: name,
            passed,
            not_run: skipped,
            millis,
            detail: detail.join("\n"),
        });
    }
    if let Some(e) = error
        && !stopped
    {
        // Every group had its lines: what failed is in none of them.
        runs.extend(failed(e, problems));
    }
    runs
}

fn json(s: &str) -> String {
    let mut out = String::new();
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

/// Running processes' names, from `/proc/<pid>/comm`.
fn process_names() -> Vec<String> {
    std::fs::read_dir("/proc")
        .map(|dir| {
            dir.filter_map(Result::ok)
                .filter(|e| {
                    e.file_name()
                        .to_string_lossy()
                        .bytes()
                        .all(|b| b.is_ascii_digit())
                })
                .filter_map(|e| std::fs::read_to_string(e.path().join("comm")).ok())
                .map(|s| s.trim().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

/// The Wayland compositor or desktop in use. The session's own variables
/// are missing over SSH, so fall back to the running compositor process.
fn compositor() -> String {
    if let Some(d) = std::env::var("XDG_CURRENT_DESKTOP")
        .ok()
        .filter(|d| !d.is_empty())
    {
        return d;
    }
    const KNOWN: [(&str, &str); 8] = [
        ("Hyprland", "Hyprland"),
        ("sway", "sway"),
        ("gnome-shell", "GNOME"),
        ("kwin_wayland", "KDE"),
        ("kwin_x11", "KDE (X11)"),
        ("niri", "niri"),
        ("river", "river"),
        ("weston", "weston"),
    ];
    let running = process_names();
    KNOWN
        .iter()
        .find(|(comm, _)| running.iter().any(|r| r == comm))
        .map_or_else(|| "unknown".to_owned(), |(_, name)| (*name).to_owned())
}

/// Which X server answered the X11 runs: XWayland under a Wayland
/// compositor, or a native Xorg server.
fn x11_server() -> &'static str {
    let running = process_names();
    if running.iter().any(|r| r == "Xwayland") {
        "xwayland"
    } else if running.iter().any(|r| r == "Xorg" || r == "X") {
        "xorg"
    } else {
        "unknown"
    }
}

fn write_report(commit: &str, dirty: bool, runs: &[Run]) -> Result<String, String> {
    let dir = repo_root().join("target/gate/linux-desktop");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let os_release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let distro = os_release
        .lines()
        .find_map(|l| l.strip_prefix("PRETTY_NAME="))
        .unwrap_or("unknown")
        .trim_matches('"')
        .to_owned();
    let env = |n: &str| std::env::var(n).unwrap_or_default();
    // Set by `--headless` for the run inside its compositor.
    let headless = std::env::var(crate::headless_display::NAMED)
        .ok()
        .filter(|h| !h.is_empty());
    let mut s = String::new();
    let _ = write!(
        s,
        "{{\n  \"commit\": \"{}\",\n  \"dirty\": {dirty},\n  \"distro\": \"{}\",\n  \
         \"kernel\": \"{}\",\n  \"arch\": \"{}\",\n  \"desktop\": \"{}\",\n  \
         \"session_type\": \"{}\",\n  \"compositor\": \"{}\",\n  \
         \"x11_server\": \"{}\",\n  \"remote\": {},\n  \"headless\": {},\n  \"runs\": [",
        json(commit),
        json(&distro),
        json(&capture("uname", &["-r"]).unwrap_or_default()),
        std::env::consts::ARCH,
        json(&env("XDG_CURRENT_DESKTOP")),
        json(&env("XDG_SESSION_TYPE")),
        json(&compositor()),
        x11_server(),
        std::env::var_os("SSH_CONNECTION").is_some(),
        headless
            .as_ref()
            .map_or_else(|| "null".to_owned(), |h| format!("\"{}\"", json(h))),
    );
    for (i, r) in runs.iter().enumerate() {
        let _ = write!(
            s,
            "{}\n    {{ \"backend\": \"{}\", \"input\": \"{}\", \"passed\": {}, \"not_run\": {}, \"millis\": {}, \"output\": \"{}\" }}",
            if i == 0 { "" } else { "," },
            r.backend,
            json(&r.input),
            r.passed,
            r.not_run,
            r.millis,
            json(&r.detail)
        );
    }
    s.push_str("\n  ]\n}\n");
    // A headless run's report is beside a real display's, not over it.
    let path = dir.join(format!(
        "{}{}.json",
        &commit[..12.min(commit.len())],
        if headless.is_some() { "-headless" } else { "" }
    ));
    std::fs::write(&path, s).map_err(|e| e.to_string())?;
    Ok(path.display().to_string())
}
