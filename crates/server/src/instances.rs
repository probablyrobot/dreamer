//! App instances (`apps.start`): an app's logic run once by the daemon,
//! with no pane, for window and pinned apps whose panes each show one of
//! its views (`docs/termapp.md`, "App instances").
//!
//! The daemon starts the program (`dreamer-termapp --instance MANIFEST`)
//! with a single-use ticket, as `apps.launch` does for a pane, and keeps it
//! running: a program that stops is started again after a delay that grows
//! with each quick stop. Its trees are kept by the app registry under the
//! instance; while it restarts, they stay, marked not live.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use api::{RpcError, code};

use crate::log;

/// The delay before starting a stopped program again, doubling up to
/// [`MAX_BACKOFF`]; a program that ran this long starts over at the first.
const FIRST_BACKOFF: Duration = Duration::from_millis(500);
const MAX_BACKOFF: Duration = Duration::from_secs(30);
const STEADY: Duration = Duration::from_secs(60);
/// The most instances a daemon runs.
const MAX_INSTANCES: usize = 64;

#[derive(Debug, Clone)]
struct Info {
    app_id: String,
    /// The program, `dreamer-termapp`, whose `--view` draws a view pane.
    program: String,
    pid: Option<u32>,
    restarts: u32,
    problem: Option<String>,
    started_unix_ms: u64,
    /// Started again after a delay.
    restarting: bool,
}

#[derive(Debug)]
struct Supervised {
    info: Arc<Mutex<Info>>,
    stop: tokio::sync::watch::Sender<bool>,
}

#[derive(Debug, Default)]
pub struct Instances {
    running: Mutex<HashMap<String, Supervised>>,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn invalid(msg: impl Into<String>) -> RpcError {
    RpcError::new(code::INVALID_PARAMS, msg)
}

/// A short random suffix for an instance id.
fn suffix() -> String {
    let mut b = [0u8; 3];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        use std::io::Read as _;
        let _ = f.read_exact(&mut b);
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

impl Instances {
    /// `apps.start`: start an instance and keep it running.
    pub fn start(
        &self,
        state: &Arc<crate::service::State>,
        p: api::StartApp,
    ) -> Result<api::AppInstance, RpcError> {
        if p.app_id.is_empty() || p.argv.is_empty() {
            return Err(invalid("an app instance needs an id and a program"));
        }
        let mut running = self
            .running
            .lock()
            .map_err(|_| RpcError::new(code::INTERNAL, "instances poisoned"))?;
        if running.len() >= MAX_INSTANCES {
            return Err(invalid(format!(
                "the daemon runs at most {MAX_INSTANCES} app instances"
            )));
        }
        let mut instance = format!("{}-{}", p.app_id, suffix());
        while running.contains_key(&instance) {
            instance = format!("{}-{}", p.app_id, suffix());
        }
        let info = Arc::new(Mutex::new(Info {
            app_id: p.app_id.clone(),
            program: p.argv[0].clone(),
            pid: None,
            restarts: 0,
            problem: None,
            started_unix_ms: now_ms(),
            restarting: false,
        }));
        let (stop, stopped) = tokio::sync::watch::channel(false);
        running.insert(
            instance.clone(),
            Supervised {
                info: info.clone(),
                stop,
            },
        );
        drop(running);
        tokio::spawn(supervise(
            Arc::downgrade(state),
            instance.clone(),
            p,
            info,
            stopped,
        ));
        Ok(self.describe(state, &instance).unwrap_or_default())
    }

    /// `apps.stop`.
    pub fn stop(&self, state: &crate::service::State, instance: &str) -> Result<(), RpcError> {
        let s = self
            .running
            .lock()
            .map_err(|_| RpcError::new(code::INTERNAL, "instances poisoned"))?
            .remove(instance)
            .ok_or_else(|| {
                RpcError::new(code::NOT_FOUND, format!("no app instance `{instance}`"))
            })?;
        let _ = s.stop.send(true);
        state.apps.forget(instance);
        log::info(format!("apps: instance {instance} stopped"));
        Ok(())
    }

    /// `apps.open_view`: a view pane showing `p.view` of `p.instance`, a
    /// split beside `p.beside` or a new window of `p.session` (else of the
    /// first session).
    pub async fn open_view(
        &self,
        state: &Arc<crate::service::State>,
        p: api::AppViewOpen,
    ) -> Result<api::AppViewOpened, RpcError> {
        let (program, app_id) = {
            let running = self
                .running
                .lock()
                .map_err(|_| RpcError::new(code::INTERNAL, "instances poisoned"))?;
            let s = running.get(&p.instance).ok_or_else(|| {
                RpcError::new(code::NOT_FOUND, format!("no app instance `{}`", p.instance))
            })?;
            let i = s
                .info
                .lock()
                .map_err(|_| RpcError::new(code::INTERNAL, "instances poisoned"))?;
            (i.program.clone(), i.app_id.clone())
        };
        let view = if p.view == app_protocol::MAIN_VIEW {
            String::new()
        } else {
            p.view.clone()
        };
        if !view.is_empty() && !app_protocol::valid_view_name(&view) {
            return Err(invalid(format!("`{view}` is not a view name")));
        }
        let argv = vec![
            program,
            "--view".to_owned(),
            p.instance.clone(),
            if view.is_empty() {
                app_protocol::MAIN_VIEW.to_owned()
            } else {
                view.clone()
            },
        ];
        let (id, env) = state
            .apps
            .prepare_holder(&p.instance, &view, argv.clone())
            .await?;
        let made = async {
            let mut guard = state.endpoint().await?;
            let ep = guard
                .as_mut()
                .ok_or_else(|| RpcError::new(code::UNAVAILABLE, "endpoint not connected"))?;
            let refused = |e: tmux_backend::CommandError| {
                RpcError::new(code::INVALID_PARAMS, tmux_backend::ops::failure_message(&e))
            };
            let launch = tmux_backend::ops::Launch {
                argv,
                cwd: None,
                env,
                background: true,
            };
            let pane = match (p.beside, p.session) {
                (Some(beside), _) => tmux_backend::ops::split_pane(
                    &ep.conn,
                    domain::TmuxPaneId(beside),
                    tmux_backend::ops::Split::Horizontal,
                    None,
                    &launch,
                )
                .await
                .map_err(refused)?,
                (None, session) => {
                    let inv = ep.tracker.inventory();
                    let session = session.map(domain::TmuxSessionId).or_else(|| {
                        inv.sessions
                            .iter()
                            .find(|(_, s)| !s.name.starts_with("_dreamer_"))
                            .map(|(id, _)| *id)
                    });
                    let session =
                        session.ok_or_else(|| invalid("tmux has no session for the view"))?;
                    let name = if view.is_empty() {
                        app_id.clone()
                    } else {
                        format!("{app_id} {view}")
                    };
                    tmux_backend::ops::new_window(&ep.conn, session, Some(&name), &launch)
                        .await
                        .map_err(refused)?
                }
            };
            // Tagged before it is shown, so no desktop draws it as a
            // terminal first.
            tmux_backend::ops::set_pane_option(
                &ep.conn,
                pane,
                tmux_backend::ops::VIEW,
                &format!("{}/{view}", p.instance),
            )
            .await
            .map_err(refused)?;
            if let Some(window) = {
                let _ = ep.tracker.refresh().await;
                ep.tracker.inventory().panes.get(&pane).map(|i| i.window)
            } {
                let _ = tmux_backend::ops::select_window(&ep.conn, window).await;
            }
            let _ = tmux_backend::ops::select_pane(&ep.conn, pane).await;
            crate::service::publish_topology(state, ep);
            Ok::<_, RpcError>(pane)
        }
        .await;
        match made {
            Ok(pane) => {
                state.apps.launched(&id, pane.0).await;
                log::info(format!(
                    "apps: view pane %{} shows {}/{view}",
                    pane.0, p.instance
                ));
                Ok(api::AppViewOpened { pane: pane.0 })
            }
            Err(e) => {
                state.apps.abandon(&id).await;
                Err(e)
            }
        }
    }

    /// Stop every instance (the daemon is shutting down).
    pub fn stop_all(&self, state: &crate::service::State) {
        let names: Vec<String> = self
            .running
            .lock()
            .map(|r| r.keys().cloned().collect())
            .unwrap_or_default();
        for n in names {
            let _ = self.stop(state, &n);
        }
    }

    fn describe(&self, state: &crate::service::State, instance: &str) -> Option<api::AppInstance> {
        let running = self.running.lock().ok()?;
        let s = running.get(instance)?;
        let info = s.info.lock().ok()?.clone();
        let (live, views) = state.apps.instance_state(instance).unwrap_or_default();
        let st = if info.restarting {
            "restarting"
        } else if live {
            "live"
        } else {
            "starting"
        };
        Some(api::AppInstance {
            instance: instance.to_owned(),
            app_id: info.app_id,
            state: st.to_owned(),
            pid: info.pid,
            restarts: info.restarts,
            views,
            problem: info.problem,
            started_unix_ms: info.started_unix_ms,
        })
    }

    /// `apps.instances`.
    pub fn list(&self, state: &crate::service::State) -> api::AppInstances {
        let mut names: Vec<String> = self
            .running
            .lock()
            .map(|r| r.keys().cloned().collect())
            .unwrap_or_default();
        names.sort();
        api::AppInstances {
            instances: names
                .iter()
                .filter_map(|n| self.describe(state, n))
                .collect(),
        }
    }
}

/// Run instance `instance`'s program until it is stopped, starting it
/// again whenever it ends.
async fn supervise(
    state: std::sync::Weak<crate::service::State>,
    instance: String,
    p: api::StartApp,
    info: Arc<Mutex<Info>>,
    mut stopped: tokio::sync::watch::Receiver<bool>,
) {
    let mut backoff = FIRST_BACKOFF;
    loop {
        if *stopped.borrow() {
            return;
        }
        let Some(st) = state.upgrade() else { return };
        let ran = tokio::time::Instant::now();
        let problem = match st.apps.prepare_instance(&instance, &p).await {
            Err(e) => Some(e.message),
            Ok((launch, env)) => {
                let mut cmd = tokio::process::Command::new(&p.argv[0]);
                cmd.args(&p.argv[1..])
                    .envs(env)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(log_file(&instance))
                    .kill_on_drop(true);
                if let Some(cwd) = &p.cwd {
                    cmd.current_dir(cwd);
                }
                match cmd.spawn() {
                    Err(e) => {
                        st.apps.abandon(&launch).await;
                        Some(format!("cannot start {}: {e}", p.argv[0]))
                    }
                    Ok(mut child) => {
                        let pid = child.id();
                        if let Some(pid) = pid {
                            st.apps.spawned(&launch, pid).await;
                        }
                        if let Ok(mut i) = info.lock() {
                            i.pid = pid;
                            i.restarting = false;
                        }
                        log::info(format!(
                            "apps: instance {instance} started (process {})",
                            pid.unwrap_or_default()
                        ));
                        drop(st);
                        tokio::select! {
                            status = child.wait() => Some(match status {
                                Ok(s) => format!("its program ended ({s})"),
                                Err(e) => format!("its program ended: {e}"),
                            }),
                            _ = stopped.changed() => {
                                let _ = child.kill().await;
                                return;
                            }
                        }
                    }
                }
            }
        };
        if *stopped.borrow() {
            return;
        }
        if ran.elapsed() >= STEADY {
            backoff = FIRST_BACKOFF;
        }
        if let Ok(mut i) = info.lock() {
            i.pid = None;
            i.restarts += 1;
            i.restarting = true;
            i.problem = problem.clone();
        }
        log::warn(format!(
            "apps: instance {instance}: {}; starting it again in {backoff:?}",
            problem.unwrap_or_default()
        ));
        tokio::select! {
            () = tokio::time::sleep(backoff) => {}
            _ = stopped.changed() => return,
        }
        backoff = (backoff * 2).min(MAX_BACKOFF);
    }
}

/// Where an instance's program writes its errors: a file per instance in
/// the state directory, replaced on each start.
fn log_file(instance: &str) -> std::process::Stdio {
    let dir = platform::state_dir().join("apps");
    let _ = std::fs::create_dir_all(&dir);
    std::fs::File::create(dir.join(format!("{instance}.log")))
        .map_or_else(|_| std::process::Stdio::null(), std::process::Stdio::from)
}
