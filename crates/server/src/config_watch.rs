//! Live configuration: the daemon watches `dreamer.yaml` and the theme
//! files beside it, and applies a valid change at once. A new terminal
//! theme or cursor default goes to every live mirror, and every view takes
//! a checkpoint with the new colors. A file that does not parse changes
//! nothing: the settings in force stay, and the reason is logged and
//! published (`config.changed`, state `refused`).
//!
//! Installed apps are unpacked from their packages (`packages/`): on
//! start, and whenever a package changes (a restore, a pull), `dream app
//! sync` unpacks each app whose folder is missing or differs from it.

use std::sync::Arc;
use std::time::Duration;

use crate::log;
use crate::service::State;

/// How often the files are looked at. Cheap: a few `stat` calls.
const EVERY: Duration = Duration::from_secs(1);

/// The terminal defaults `settings` give.
pub fn defaults(settings: &workspace_config::Settings) -> mirror::TerminalDefaults {
    mirror::TerminalDefaults {
        scheme: settings.scheme(),
        cursor: settings.terminal.cursor_style.shape(),
        blink: settings.terminal.cursor_blink,
    }
}

/// The tier policy `settings` give.
pub fn tiers(t: &workspace_config::TierSettings) -> mirror::TierPolicy {
    mirror::TierPolicy {
        cold_after: t.cold_after,
        warm_limit: t.warm_limit,
        warm_memory: t.warm_memory,
    }
}

fn same(a: &mirror::TerminalDefaults, b: &mirror::TerminalDefaults) -> bool {
    a.scheme == b.scheme && a.cursor == b.cursor && a.blink == b.blink
}

/// What [`workspace_config::check::stamp`] gives: the configuration
/// files with their sizes and times.
pub type Stamp = Vec<(std::path::PathBuf, u64, Option<std::time::SystemTime>)>;

/// Watch the configuration directory for the daemon's life. `seen` is how
/// the directory looked when the settings in force were read.
pub async fn run(state: Arc<State>, seen: Option<Stamp>) {
    let Some(dir) = workspace_config::config_dir() else {
        return;
    };
    let mut seen = seen.unwrap_or_else(|| workspace_config::check::stamp(&dir));
    let mut packages = stamp_packages(&dir);
    let conf = state.endpoint_config.config_file.clone();
    let stamp_conf = |f: &Option<std::path::PathBuf>| {
        f.as_ref()
            .and_then(|f| std::fs::metadata(f).ok())
            .map(|m| (m.len(), m.modified().ok()))
    };
    let mut tmux_conf = stamp_conf(&conf);
    sync_apps().await;
    // What `startup.yaml` declares is loaded now, and again whenever it
    // or a script's file changes.
    let mut startup = workspace_config::startup::stamp(&dir);
    crate::startup::apply(&state, &dir).await;
    // What is held or approved (`dream env approve`, a restore, a pull)
    // is in the state directory.
    let state_dir = platform::state_dir();
    let mut arrivals = environment::arrival::stamp(&state_dir);
    loop {
        tokio::time::sleep(EVERY).await;
        let now = workspace_config::startup::stamp(&dir);
        let held = environment::arrival::stamp(&state_dir);
        if held != arrivals {
            arrivals = held;
            startup = now;
            crate::extensions::reload(&state).await;
            crate::startup::apply(&state, &dir).await;
            crate::env_api::changed(&state);
        } else if now != startup {
            startup = now;
            crate::startup::apply(&state, &dir).await;
            crate::env_api::changed(&state);
        }
        // Dreamer's own tmux server reads its configuration file again
        // when the file is saved, and the key scheme in use is applied
        // after it.
        let now = stamp_conf(&conf);
        if now != tmux_conf {
            tmux_conf = now;
            crate::keys::settle(
                &state.endpoint_config,
                &state.keys,
                crate::keys::Why::Configured,
            )
            .await;
        }
        let now = stamp_packages(&dir);
        if now != packages {
            packages = now;
            sync_apps().await;
            crate::env_api::changed(&state);
        }
        let now = workspace_config::check::stamp(&dir);
        if now == seen {
            continue;
        }
        seen = now;
        apply(&state).await;
        crate::env_api::changed(&state);
    }
}

/// The installed packages: names, sizes and times.
fn stamp_packages(
    dir: &std::path::Path,
) -> Vec<(std::ffi::OsString, u64, Option<std::time::SystemTime>)> {
    let mut out: Vec<_> = std::fs::read_dir(dir.join("packages"))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| {
            let m = e.metadata().ok();
            (
                e.file_name(),
                m.as_ref().map_or(0, std::fs::Metadata::len),
                m.and_then(|m| m.modified().ok()),
            )
        })
        .collect();
    out.sort();
    out
}

/// Run `dream app sync` (beside this daemon, or `DREAMER_DREAM`) and log
/// what it did.
async fn sync_apps() {
    // A test daemon that was not given its own configuration and data
    // directories never writes to the user's.
    let private = |v: &str| std::env::var_os(v).is_some();
    if private("DREAMER_FORBID_DEFAULT_TMUX")
        && !(private("DREAMER_CONFIG_DIR") && private("DREAMER_DATA_DIR"))
    {
        return;
    }
    let dream = std::env::var_os("DREAMER_DREAM")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|e| Some(e.parent()?.join("dream")))
        })
        .filter(|p| p.is_file());
    let Some(dream) = dream else {
        log::warn(
            "installed apps not checked against their packages: `dream` is not beside dreamerd",
        );
        return;
    };
    let out = tokio::process::Command::new(&dream)
        .args(["app", "sync"])
        .stdin(std::process::Stdio::null())
        .output()
        .await;
    match out {
        Ok(o) => {
            for line in String::from_utf8_lossy(&o.stdout).lines() {
                log::info(format!("apps: {line}"));
            }
            if !o.status.success() {
                log::warn(format!(
                    "apps: {}",
                    String::from_utf8_lossy(&o.stderr).trim()
                ));
            }
        }
        Err(e) => log::warn(format!("apps: {}: {e}", dream.display())),
    }
}

/// Keep the app catalog current: a few minutes after the daemon starts,
/// and every hour after, run `dream app repo update --daily`, which
/// fetches the app repositories last fetched more than a day ago, and
/// none when `catalog.refresh` is off. A fetch downloads a repository
/// whole and sends nothing about what is installed here.
pub async fn refresh_catalog() {
    // A test daemon that was not given its own configuration and data
    // directories never writes for the user.
    let private = |v: &str| std::env::var_os(v).is_some();
    if private("DREAMER_FORBID_DEFAULT_TMUX")
        && !(private("DREAMER_CONFIG_DIR") && private("DREAMER_STATE_DIR"))
    {
        return;
    }
    let dream = std::env::var_os("DREAMER_DREAM")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|e| Some(e.parent()?.join("dream")))
        })
        .filter(|p| p.is_file());
    let Some(dream) = dream else {
        return;
    };
    let mut wait = Duration::from_secs(180);
    loop {
        tokio::time::sleep(wait).await;
        wait = Duration::from_secs(3600);
        let out = tokio::process::Command::new(&dream)
            .args(["app", "repo", "update", "--daily", "--quiet"])
            .stdin(std::process::Stdio::null())
            .output()
            .await;
        match out {
            Ok(o) if !o.status.success() => log::warn(format!(
                "app catalog: {}",
                String::from_utf8_lossy(&o.stderr).trim()
            )),
            Ok(_) => {}
            Err(e) => log::warn(format!("app catalog: {}: {e}", dream.display())),
        }
    }
}

/// Read the configuration again and apply what changed; keep what is in
/// force if it does not read.
async fn apply(state: &Arc<State>) {
    let settings = match workspace_config::load_settings() {
        Ok(s) => s,
        Err(e) => {
            log::warn(format!(
                "configuration not applied, the settings in force are kept: {e}"
            ));
            state.events.config(false, &e.to_string());
            return;
        }
    };
    state.memory.configure(&settings.memory);
    if state.approvals.configure(settings.agents.approvals) {
        log::info(match settings.agents.approvals {
            workspace_config::agents::Approvals::Ask => {
                "configuration applied: agents ask before acting on panes they did not create"
            }
            workspace_config::agents::Approvals::Never => {
                "configuration applied: agents act on any pane without asking (agents.approvals: never)"
            }
        });
    }
    {
        let mut outbound = state.outbound.write().unwrap_or_else(|e| e.into_inner());
        if *outbound != settings.remote.outbound {
            log::info(format!(
                "configuration applied: for another machine's Dreamer this daemon connects to {} (remote.outbound)",
                match settings.remote.outbound.describe() {
                    "any" => "anything this machine reaches",
                    "loopback" => "its own loopback only",
                    _ => "its own loopback and what the list allows",
                }
            ));
            *outbound = settings.remote.outbound.clone();
        }
    }
    let policy = tiers(&settings.tiers);
    {
        let mut current = state.tiers.lock().await;
        if *current != policy {
            *current = policy;
            log::info(format!(
                "configuration applied: tiers {}",
                crate::tiers::describe(&policy)
            ));
        }
    }
    let frames = crate::feeds::Policy::of(&settings.render);
    if let Ok(mut current) = state.frames.write()
        && *current != frames
    {
        *current = frames;
        log::info(format!(
            "configuration applied: frames above {} B/s, below {} B/s, dwell {:?}, hold {:?}",
            frames.above, frames.below, frames.dwell, frames.hold
        ));
    }
    let pins_changed = match state.pins.lock() {
        Ok(mut current) if *current != settings.pinned => {
            *current = settings.pinned.clone();
            true
        }
        _ => false,
    };
    if pins_changed {
        log::info(format!(
            "configuration applied: {} pinned pane(s)",
            settings.pinned.len()
        ));
        // Only a connected endpoint; one that connects later applies
        // them on its first reconcile.
        let mut guard = state.endpoint.lock().await;
        if let Some(ep) = guard.as_mut() {
            crate::pins::sync(state, ep, false).await;
            crate::service::publish_topology(state, ep);
        }
    }
    let new = defaults(&settings);
    let changed = {
        let mut current = state.terminal.lock().await;
        let changed = !same(&current, &new);
        *current = new;
        changed
    };
    if changed {
        let host = state.mirrors.read().await.clone();
        if let Some(host) = host {
            host.set_terminal_defaults(new).await;
        }
        log::info(format!(
            "configuration applied: terminal theme {}",
            new.scheme.name
        ));
    }
    state.events.config(true, new.scheme.name);
}
