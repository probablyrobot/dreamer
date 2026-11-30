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
