//! Agent harnesses in panes: `agents.open` starts the configured harness
//! (or a named one) as its own terminal interface in an ordinary tmux
//! pane, beside a pane or in a new window (`docs/agents.md`).
//!
//! Also here: what an older Dreamer's harness drawer left in tmux (a
//! holding session of parked harness panes, and pane options) is turned
//! into ordinary windows when the daemon connects.

use std::sync::Arc;

use api::{RpcError, code};
use domain::{TmuxPaneId, TmuxSessionId};
use tmux_backend::ops::{self, Launch, Split};
use workspace_config::Settings;

use crate::log;
use crate::service::State;

fn unavailable(msg: String) -> RpcError {
    RpcError::new(code::UNAVAILABLE, msg)
}

fn refused(e: &tmux_backend::CommandError) -> RpcError {
    RpcError::new(code::INVALID_PARAMS, ops::failure_message(e))
}

fn invalid(msg: impl Into<String>) -> RpcError {
    RpcError::new(code::INVALID_PARAMS, msg)
}

/// How a harness is started in a pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessLaunch {
    pub harness: String,
    pub argv: Vec<String>,
    pub env: Vec<(String, String)>,
    /// Why the harness cannot start; the pane then shows this instead.
    pub problem: Option<String>,
}

/// `name` on the daemon's `PATH`, as an absolute path.
fn which(name: &str) -> Option<String> {
    if name.contains('/') {
        return std::path::Path::new(name)
            .is_file()
            .then(|| name.to_owned());
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
        .map(|p| p.display().to_string())
}

/// `program`, run with no API-key variable in its environment.
fn without_api_keys(program: String) -> Vec<String> {
    let mut argv = vec!["env".to_owned()];
    for v in providers::session::SCRUBBED {
        argv.extend(["-u".to_owned(), v.to_owned()]);
    }
    argv.push(program);
    argv
}

/// A pane that says why the harness did not start, until Enter.
fn message_argv(message: &str) -> Vec<String> {
    vec![
        "/bin/sh".into(),
        "-c".into(),
        "printf '%s\\n\\n' \"$1\"; printf 'Press Enter to close this pane.'; read -r _".into(),
        "dreamer-harness".into(),
        message.to_owned(),
    ]
}

/// The command that starts harness `name` (`agents.default` when `None`)
/// in a pane, from the settings: its `command`, and for pi the managed
/// install and Dreamer's pi profile. The environment lets the harness's
/// own tools reach this daemon. A name the settings do not have is
/// refused.
pub fn harness_launch(settings: &Settings, name: Option<&str>) -> Result<HarnessLaunch, RpcError> {
    let name = name
        .unwrap_or_else(|| settings.agents.default_harness())
        .to_owned();
    // The default may name a harness that has no block: it runs the
    // program of that name, as before.
    let block = match settings.agents.harness(&name) {
        Some(b) => b,
        None if name == settings.agents.default_harness() => Default::default(),
        None => {
            let known: Vec<String> = settings.agents.all().into_iter().map(|(n, _)| n).collect();
            return Err(invalid(format!(
                "no harness `{name}` in the settings (agents: has {})",
                known.join(", ")
            )));
        }
    };
    // A configured harness without a command runs the program its protocol
    // names (a second Claude Code configuration runs `claude`).
    let program = settings
        .agents
        .protocol(&name)
        .map_or(name.as_str(), |p| p.name())
        .to_owned();
    let mut env = vec![
        (
            "DREAMER_RUNTIME_DIR".to_owned(),
            platform::runtime_dir().display().to_string(),
        ),
        (
            "DREAMER_STATE_DIR".to_owned(),
            platform::state_dir().display().to_string(),
        ),
        (
            "DREAMER_DATA_DIR".to_owned(),
            platform::data_dir().display().to_string(),
        ),
    ];
    if let Some(dir) = workspace_config::config_dir() {
        env.push(("DREAMER_CONFIG_DIR".to_owned(), dir.display().to_string()));
    }
    let mut problem = None;
    let argv = if let Some(c) = &block.command {
        // The user's own command, run exactly as given.
        c.clone()
    } else if program == "pi" {
        let install = providers::pi::Install::default();
        // pi starts only through `dream agents pi`: it checks Dreamer's
        // profile (restoring the last good one if a change broke loading),
        // shows the login step when pi has no login (so no turn starts on
        // a provider pi picks itself), pins the provider, removes API-key
        // variables, then runs pi.
        let dream = std::env::var_os("DREAMER_DREAM")
            .map(std::path::PathBuf::from)
            .or_else(|| {
                std::env::current_exe()
                    .ok()
                    .and_then(|e| Some(e.parent()?.join("dream")))
            })
            .filter(|p| p.is_file());
        let have_pi = install.current().is_some() || which("pi").is_some();
        match (dream, have_pi) {
            (Some(dream), true) => {
                vec![dream.display().to_string(), "agents".into(), "pi".into()]
            }
            (_, false) => {
                problem = Some(
                    "pi is not installed. Run `dream agents update` to install it, then open the harness again."
                        .to_owned(),
                );
                Vec::new()
            }
            (None, true) => {
                problem = Some(
                    "`dream` was not found beside dreamerd (or in DREAMER_DREAM); Dreamer starts pi only through `dream agents pi`, which checks pi's login first."
                        .to_owned(),
                );
                Vec::new()
            }
        }
    } else if let Some(p) = which(&program) {
        // Claude Code and Codex run on their own login. An API key in the
        // pane's environment would make them bill that account instead,
        // so they start without one. tmux gives the pane its
        // environment, so the variables are removed in the command itself.
        without_api_keys(p)
    } else {
        problem = Some(format!(
            "`{program}` is not on PATH. Install it, or set agents.{name}.command in dreamer.yaml."
        ));
        Vec::new()
    };
    if program == "pi" {
        let dir = block
            .agent_dir
            .clone()
            .unwrap_or_else(providers::pi::profile_dir);
        if let Err(e) = std::fs::create_dir_all(&dir) {
            log::warn(format!("agents: cannot create {}: {e}", dir.display()));
        }
        env.push(("PI_CODING_AGENT_DIR".to_owned(), dir.display().to_string()));
    }
    let argv = match &problem {
        Some(p) => message_argv(p),
        None => argv,
    };
    Ok(HarnessLaunch {
        harness: name,
        argv,
        env,
        problem,
    })
}

/// `agents.open`: the harness in a new pane, shown and focused.
pub async fn open(state: &Arc<State>, p: api::AgentOpen) -> Result<api::AgentOpened, RpcError> {
    let mut guard = state.endpoint().await?;
    let ep = guard
        .as_mut()
        .ok_or_else(|| unavailable("endpoint not connected".into()))?;
    ep.tracker
        .refresh()
        .await
        .map_err(|e| unavailable(format!("cannot read tmux: {e}")))?;
    let inv = ep.tracker.inventory();
    // The pane the harness starts beside, or whose directory it takes.
    let beside = match (p.pane, p.session) {
        (Some(pane), _) => {
            let pane = TmuxPaneId(pane);
            if !inv.panes.contains_key(&pane) {
                return Err(RpcError::new(
                    code::NOT_FOUND,
                    format!("no pane %{}", pane.0),
                ));
            }
            Some(pane)
        }
        (None, Some(session)) => {
            let info = inv
                .sessions
                .get(&TmuxSessionId(session))
                .ok_or_else(|| RpcError::new(code::NOT_FOUND, format!("no session ${session}")))?;
            info.active_window
                .and_then(|w| inv.windows.get(&w))
                .and_then(|w| w.active_pane)
        }
        (None, None) => {
            return Err(invalid(
                "name a pane (to split) or a session (a new window) for the harness",
            ));
        }
    };
    let settings = workspace_config::load_settings().unwrap_or_else(|e| {
        log::warn(format!("agents: settings not read, using defaults: {e}"));
        Settings::default()
    });
    let launch = harness_launch(&settings, p.harness.as_deref().filter(|h| !h.is_empty()))?;
    let cwd = match beside {
        Some(pane) => ops::pane_current_path(&ep.conn, pane).await.ok().flatten(),
        None => None,
    };
    let l = Launch {
        argv: launch.argv.clone(),
        cwd,
        env: launch.env.clone(),
        background: true,
    };
    let conn = &ep.conn;
    let pane = match (p.pane, p.session) {
        (Some(target), _) => {
            ops::split_pane(conn, TmuxPaneId(target), Split::Horizontal, None, &l).await
        }
        (None, Some(session)) => {
            ops::new_window(conn, TmuxSessionId(session), Some(&launch.harness), &l).await
        }
        (None, None) => unreachable!("refused above"),
    }
    .map_err(|e| refused(&e))?;
    ep.tracker
        .refresh()
        .await
        .map_err(|e| unavailable(format!("cannot read tmux: {e}")))?;
    // It is the user's own: its window comes into view and it takes the
    // keys.
    if let Some(window) = ep.tracker.inventory().panes.get(&pane).map(|p| p.window) {
        let _ = ops::select_window(conn, window).await;
    }
    ops::select_pane(conn, pane)
        .await
        .map_err(|e| refused(&e))?;
    ep.tracker
        .refresh()
        .await
        .map_err(|e| unavailable(format!("cannot read tmux: {e}")))?;
    crate::service::publish_topology(state, ep);
    log::info(format!(
        "agents: started {} in pane %{}",
        launch.harness, pane.0
    ));
    Ok(api::AgentOpened {
        pane: pane.0,
        harness: launch.harness,
        command: if launch.problem.is_none() {
            launch.argv
        } else {
            Vec::new()
        },
        problem: launch.problem,
    })
}

/// What `drawer.toggle` and `drawer.status` answer: the drawer is gone.
pub fn drawer_retired() -> RpcError {
    RpcError::new(
        code::PRECONDITION,
        "the harness drawer was removed: a harness runs in an ordinary pane. Open one with agents.open (`dream agents open`)",
    )
}

/// A session name no session has yet: `base`, else `base-2`, `base-3`...
fn free_name(inv: &tmux_backend::Inventory, base: &str) -> String {
    let taken = |n: &str| inv.sessions.values().any(|s| s.name == n);
    if !taken(base) {
        return base.to_owned();
    }
    (2u32..)
        .map(|i| format!("{base}-{i}"))
        .find(|n| !taken(n))
        .unwrap_or_else(|| base.to_owned())
}

/// Turn what an older Dreamer's harness drawer left in tmux into ordinary
/// panes: each harness parked in the holding session moves to a new
/// window of the session it was the drawer of, the drawer pane options are
/// cleared everywhere, and the holding session goes. A parked harness
/// whose session is gone stays where it is, and the holding session
/// becomes an ordinary one named `harness`. Nothing running is ended.
pub async fn adopt_drawers(ep: &mut workspace_host::Endpoint) {
    match adopt(ep).await {
        Ok(0) => {}
        Ok(n) => {
            log::info(format!(
                "agents: the harness drawer was removed; {n} harness pane(s) it kept are ordinary panes now"
            ));
        }
        Err(e) => log::warn(format!(
            "agents: moving the old drawer's panes: {}",
            ops::failure_message(&e)
        )),
    }
}

async fn adopt(ep: &mut workspace_host::Endpoint) -> Result<usize, tmux_backend::CommandError> {
    let conn = &ep.conn;
    let marked = ops::retired_drawer_panes(conn).await?;
    let inv = ep.tracker.inventory();
    let holding = inv
        .sessions
        .iter()
        .find(|(_, s)| s.name == ops::RETIRED_DRAWER_HOLDING)
        .map(|(id, _)| *id);
    if marked.is_empty() && holding.is_none() {
        return Ok(0);
    }
    let parked = |pane: &TmuxPaneId| {
        holding.is_some_and(|h| {
            inv.panes
                .get(pane)
                .and_then(|p| inv.windows.get(&p.window))
                .is_some_and(|w| w.sessions.contains(&h))
        })
    };
    // Windows of the holding session that stay in it: a parked harness
    // whose session is gone.
    let mut stay = std::collections::BTreeSet::new();
    for (pane, of) in &marked {
        if parked(pane) {
            let home = of.filter(|s| Some(*s) != holding && inv.sessions.contains_key(s));
            match home {
                Some(session) => {
                    let harness = ops::pane_option(conn, *pane, ops::RETIRED_DRAWER_OPTIONS[2])
                        .await
                        .unwrap_or_default();
                    let name = if harness.trim().is_empty() {
                        "harness"
                    } else {
                        harness.trim()
                    };
                    ops::break_pane_to(conn, *pane, session, name).await?;
                }
                None => {
                    if let Some(p) = inv.panes.get(pane) {
                        stay.insert(p.window);
                    }
                }
            }
        }
        for option in ops::RETIRED_DRAWER_OPTIONS {
            ops::set_pane_option(conn, *pane, option, "").await?;
        }
    }
    if let Some(h) = holding {
        let others = inv.sessions.len() > 1;
        if !stay.is_empty() || !others {
            // Harnesses with nowhere to go (or tmux's only session, which
            // the daemon is attached to): an ordinary session from now on.
            ops::rename_session(conn, h, &free_name(inv, "harness")).await?;
        }
        if others {
            // What is left was the drawer's own (a placeholder).
            let moved: Vec<TmuxPaneId> = marked.iter().map(|(p, _)| *p).collect();
            let left: Vec<_> = inv
                .sessions
                .get(&h)
                .map(|s| s.windows.values().copied().collect())
                .unwrap_or_default();
            for w in left {
                let holds_harness = inv
                    .panes
                    .iter()
                    .any(|(id, p)| p.window == w && moved.contains(id));
                if !stay.contains(&w) && !holds_harness {
                    ops::kill_window(conn, w).await?;
                }
            }
        }
    }
    let n = marked.len();
    if let Err(e) = ep.tracker.refresh().await {
        log::warn(format!("agents: re-reading tmux: {e}"));
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_harness_found_on_path_starts_without_api_keys() {
        let argv = without_api_keys("/usr/bin/claude".into());
        assert_eq!(argv.first().map(String::as_str), Some("env"));
        assert_eq!(argv.last().map(String::as_str), Some("/usr/bin/claude"));
        for key in ["ANTHROPIC_API_KEY", "OPENAI_API_KEY"] {
            assert!(
                argv.windows(2).any(|w| w[0] == "-u" && w[1] == key),
                "{key} is not removed: {argv:?}"
            );
        }
        // The program runs the same way with the keys gone.
        let out = std::process::Command::new(&argv[0])
            .args(&argv[1..argv.len() - 1])
            .arg("/usr/bin/true")
            .env("ANTHROPIC_API_KEY", "sk-test")
            .status()
            .expect("env");
        assert!(out.success());
    }

    #[test]
    fn the_configured_command_runs_with_dreamers_environment() {
        let s = workspace_config::settings::parse_settings(
            "agents:\n  default: claude\n  claude:\n    command: [/bin/echo, hi]\n",
            None,
        )
        .expect("settings");
        let l = harness_launch(&s, None).expect("the default");
        assert_eq!(l.harness, "claude");
        assert_eq!(l.argv, ["/bin/echo", "hi"]);
        assert!(l.problem.is_none());
        let env = |k: &str| l.env.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        assert!(env("DREAMER_RUNTIME_DIR").is_some());
        assert!(env("PI_CODING_AGENT_DIR").is_none());
    }

    #[test]
    fn a_named_harness_is_started_and_an_unknown_one_refused() {
        let s = workspace_config::settings::parse_settings(
            "agents:\n  codex:\n    command: [/bin/echo, codex]\n",
            None,
        )
        .expect("settings");
        let l = harness_launch(&s, Some("codex")).expect("codex");
        assert_eq!((l.harness.as_str(), l.argv.len()), ("codex", 2));
        let e = harness_launch(&s, Some("nobody")).expect_err("unknown");
        assert_eq!(e.code, code::INVALID_PARAMS);
        assert!(e.message.contains("no harness `nobody`"), "{}", e.message);
    }

    #[test]
    fn opencode_in_a_pane_is_its_own_interface_from_path() {
        let s = workspace_config::settings::parse_settings("agents:\n  default: opencode\n", None)
            .expect("settings");
        let l = harness_launch(&s, None).expect("opencode");
        assert_eq!(l.harness, "opencode");
        match which("opencode") {
            // The TUI, not its ACP server, without API keys.
            Some(p) => {
                assert_eq!(l.argv, without_api_keys(p));
                assert!(l.problem.is_none());
            }
            None => {
                let why = l.problem.expect("a reason");
                assert!(why.contains("`opencode` is not on PATH"), "{why}");
            }
        }
    }
}
