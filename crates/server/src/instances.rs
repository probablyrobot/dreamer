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
    /// A window app's instance: the window it was opened in.
    window: Option<u32>,
    /// A window app's terminals, by role.
    roles: Vec<(String, u32)>,
    /// What the program is started with; the next start reads it.
    start: api::StartApp,
    /// A window app's instance: the layout its window was made from, and
    /// the package's stamp then.
    layout: Option<String>,
    stamp: Option<String>,
}

#[derive(Debug)]
struct Supervised {
    info: Arc<Mutex<Info>>,
    stop: tokio::sync::watch::Sender<bool>,
    /// End the program and start it again now.
    again: Arc<tokio::sync::Notify>,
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
        let instance = self.fresh_name(&p.app_id)?;
        self.start_as(state, instance, p, None)
    }

    /// A name for a new instance of `app_id`, if the daemon may run one
    /// more.
    fn fresh_name(&self, app_id: &str) -> Result<String, RpcError> {
        let running = self
            .running
            .lock()
            .map_err(|_| RpcError::new(code::INTERNAL, "instances poisoned"))?;
        if running.len() >= MAX_INSTANCES {
            return Err(invalid(format!(
                "the daemon runs at most {MAX_INSTANCES} app instances"
            )));
        }
        let mut instance = format!("{app_id}-{}", suffix());
        while running.contains_key(&instance) {
            instance = format!("{app_id}-{}", suffix());
        }
        Ok(instance)
    }

    /// Start instance `instance`; for a window app, with its window and
    /// its terminals by role.
    /// The app instance `instance` runs, while it runs.
    pub fn app_of(&self, instance: &str) -> Option<String> {
        let running = self.running.lock().ok()?;
        let s = running.get(instance)?;
        s.info.lock().ok().map(|i| i.app_id.clone())
    }

    /// The instances running now, by name.
    pub fn names(&self) -> Vec<String> {
        self.running
            .lock()
            .map(|r| r.keys().cloned().collect())
            .unwrap_or_default()
    }

    pub(crate) fn start_as(
        &self,
        state: &Arc<crate::service::State>,
        instance: String,
        p: api::StartApp,
        window: Option<(u32, Vec<(String, u32)>)>,
    ) -> Result<api::AppInstance, RpcError> {
        let mut running = self
            .running
            .lock()
            .map_err(|_| RpcError::new(code::INTERNAL, "instances poisoned"))?;
        if running.contains_key(&instance) || running.len() >= MAX_INSTANCES {
            return Err(invalid(format!(
                "the daemon runs at most {MAX_INSTANCES} app instances"
            )));
        }
        let (window, roles) = window.map_or((None, Vec::new()), |(w, r)| (Some(w), r));
        state.record.started(
            &instance,
            crate::record::Instance {
                start: p.clone(),
                window,
                roles: roles.clone(),
                layout: None,
                stamp: None,
            },
        );
        let info = Arc::new(Mutex::new(Info {
            app_id: p.app_id.clone(),
            program: p.argv[0].clone(),
            pid: None,
            restarts: 0,
            problem: None,
            started_unix_ms: now_ms(),
            restarting: false,
            window,
            roles,
            start: p,
            layout: None,
            stamp: None,
        }));
        let (stop, stopped) = tokio::sync::watch::channel(false);
        let again = Arc::new(tokio::sync::Notify::new());
        running.insert(
            instance.clone(),
            Supervised {
                info: info.clone(),
                stop,
                again: again.clone(),
            },
        );
        drop(running);
        tokio::spawn(supervise(
            Arc::downgrade(state),
            instance.clone(),
            info,
            stopped,
            again,
        ));
        Ok(self.describe(state, &instance).unwrap_or_default())
    }

    /// Note what a window app's instance was opened from: its layout and
    /// its package's stamp.
    pub(crate) fn opened_from(
        &self,
        state: &crate::service::State,
        instance: &str,
        layout: Option<String>,
        stamp: Option<String>,
    ) {
        let Ok(running) = self.running.lock() else {
            return;
        };
        let Some(s) = running.get(instance) else {
            return;
        };
        if let Ok(mut i) = s.info.lock() {
            i.layout = layout;
            i.stamp = stamp;
            state.record.started(
                instance,
                crate::record::Instance {
                    start: i.start.clone(),
                    window: i.window,
                    roles: i.roles.clone(),
                    layout: i.layout.clone(),
                    stamp: i.stamp.clone(),
                },
            );
        }
    }

    /// The layout and the stamp instance `instance` was opened from.
    fn opened(&self, instance: &str) -> (Option<String>, Option<String>) {
        self.running
            .lock()
            .ok()
            .and_then(|r| {
                let i = r.get(instance)?.info.lock().ok()?;
                Some((i.layout.clone(), i.stamp.clone()))
            })
            .unwrap_or_default()
    }

    /// End instance `instance`'s program and start it again at once, with
    /// `start` (a newer install of its package). Its view panes stay and
    /// show it again; a window app's terminals stay its own.
    fn start_again(
        &self,
        state: &crate::service::State,
        instance: &str,
        mut start: api::StartApp,
        stamp: Option<String>,
    ) {
        let Ok(running) = self.running.lock() else {
            return;
        };
        let Some(s) = running.get(instance) else {
            return;
        };
        if let Ok(mut i) = s.info.lock() {
            // The terminals are the window's, as when it was opened.
            if let Some(g) = start.grant.as_mut() {
                g.panes = i.roles.iter().map(|(_, pane)| *pane).collect();
                g.all_panes = false;
            }
            i.start = start;
            i.stamp = stamp;
            i.problem = None;
            state.record.started(
                instance,
                crate::record::Instance {
                    start: i.start.clone(),
                    window: i.window,
                    roles: i.roles.clone(),
                    layout: i.layout.clone(),
                    stamp: i.stamp.clone(),
                },
            );
        }
        s.again.notify_one();
        log::info(format!(
            "apps: instance {instance} started again (its package changed)"
        ));
    }

    /// `apps.restart`: end the program of every running instance of app
    /// `app_id` and start it again at once, from the package as it is
    /// installed now. An instance keeps its name, its record and its view
    /// panes, which show it again. The names started again.
    pub fn restart_app(&self, app_id: &str) -> Vec<String> {
        let Ok(running) = self.running.lock() else {
            return Vec::new();
        };
        let mut names: Vec<String> = running
            .iter()
            .filter(|(_, s)| s.info.lock().is_ok_and(|i| i.app_id == app_id))
            .map(|(name, s)| {
                if let Ok(mut i) = s.info.lock() {
                    i.problem = None;
                }
                s.again.notify_one();
                name.clone()
            })
            .collect();
        names.sort();
        for n in &names {
            log::info(format!(
                "apps: instance {n} started again (its app was installed anew)"
            ));
        }
        names
    }

    /// `apps.stop`.
    pub fn stop(&self, state: &crate::service::State, instance: &str) -> Result<(), RpcError> {
        self.halt(state, instance)?;
        state.record.stopped(instance);
        Ok(())
    }

    /// Stop instance `instance`, keeping its record: the daemon is going
    /// away, and the next one starts it again.
    fn halt(&self, state: &crate::service::State, instance: &str) -> Result<(), RpcError> {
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

    /// `apps.open_window`: a window app's window laid out by its
    /// `window.yaml`, and the instance whose views it shows. The window
    /// is made first, so the instance starts with its terminals in its
    /// grant and knows them by role.
    pub async fn open_window(
        &self,
        state: &Arc<crate::service::State>,
        p: api::OpenWindowApp,
    ) -> Result<api::AppWindowOpened, RpcError> {
        if p.app_id.is_empty() || p.argv.is_empty() {
            return Err(invalid("a window app needs an id and a program"));
        }
        let base = p
            .cwd
            .as_deref()
            .map(std::path::PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(std::path::PathBuf::from))
            .unwrap_or_else(|| std::path::PathBuf::from("/"));
        let app =
            workspace_config::window_app::parse(&p.layout, None, &base, None).map_err(|es| {
                invalid(
                    es.iter()
                        .map(|e| format!("window.yaml: {e}"))
                        .collect::<Vec<_>>()
                        .join("\n"),
                )
            })?;
        // One window per app, unless another was asked for: the open one
        // is selected, its instance started again when the package
        // changed; a changed layout takes the old window's place.
        let mut replaced = None;
        if (app.single || !p.another)
            && let Some(mut open) = self.open_window_of(state, &p.app_id, &p.layout).await
        {
            let (layout, stamp) = self.opened(&open.instance);
            // An instance from before layouts were noted is taken as is.
            if layout.as_deref().is_none_or(|l| l == p.layout) {
                // The window whose place it would have taken is not needed.
                if let Some(old) = p.replace
                    && let Ok(mut guard) = state.endpoint().await
                    && let Some(ep) = guard.as_mut()
                {
                    let _ =
                        tmux_backend::ops::kill_window(&ep.conn, domain::TmuxWindowId(old)).await;
                }
                if p.stamp.is_some() && p.stamp != stamp {
                    self.start_again(
                        state,
                        &open.instance,
                        api::StartApp {
                            app_id: p.app_id.clone(),
                            grant: Some(p.grant.clone().unwrap_or_default()),
                            argv: p.argv.clone(),
                            cwd: p.cwd.clone(),
                        },
                        p.stamp.clone(),
                    );
                    open.restarted = true;
                }
                if layout.is_none() {
                    self.opened_from(state, &open.instance, Some(p.layout.clone()), p.stamp);
                }
                return Ok(open);
            }
            let _ = self.stop(state, &open.instance);
            replaced = Some(open.window);
        }
        let instance = self.fresh_name(&p.app_id)?;
        // Each view pane's program, with its ticket.
        let mut plan = app.plan.clone();
        let mut holders: Vec<(String, workspace_config::PaneRef, String)> = Vec::new();
        for (slot, view) in app.views() {
            let wire = if view == app_protocol::MAIN_VIEW {
                String::new()
            } else {
                view.to_owned()
            };
            let argv = vec![
                p.argv[0].clone(),
                "--view".to_owned(),
                instance.clone(),
                view.to_owned(),
            ];
            let (id, env) = match state
                .apps
                .prepare_holder(&instance, &wire, argv.clone())
                .await
            {
                Ok(h) => h,
                Err(e) => {
                    for (id, _, _) in holders {
                        state.apps.abandon(&id).await;
                    }
                    return Err(e);
                }
            };
            let pane = &mut plan.panes[slot.0];
            pane.start = workspace_config::Start::Exec(argv);
            pane.env.extend(env);
            pane.keep = false;
            holders.push((id, slot, wire));
        }
        if let Some(name) = &p.name {
            plan.name = Some(name.clone());
        }
        if plan.name.is_none() {
            plan.name = Some(p.app_id.clone());
        }
        let made = async {
            let mut guard = state.endpoint().await?;
            let ep = guard
                .as_mut()
                .ok_or_else(|| RpcError::new(code::UNAVAILABLE, "endpoint not connected"))?;
            let inv = ep.tracker.inventory();
            let session = p.session.map(domain::TmuxSessionId).or_else(|| {
                inv.sessions
                    .iter()
                    .find(|(_, s)| !s.name.starts_with("_dreamer_"))
                    .map(|(id, _)| *id)
            });
            let session = session.ok_or_else(|| invalid("tmux has no session for the window"))?;
            // In the place of the app's earlier window, or of a
            // workspace's placeholder.
            let closing: Vec<domain::TmuxWindowId> = [replaced, p.replace]
                .into_iter()
                .flatten()
                .map(domain::TmuxWindowId)
                .collect();
            let after = closing.first().copied();
            let (window, panes) =
                tmux_backend::workspace::add_window(&ep.conn, session, after, &plan, &[])
                    .await
                    .map_err(|e| RpcError::new(code::INVALID_PARAMS, e.to_string()))?;
            // Tagged before the window is shown, so no desktop draws a
            // view pane as a terminal first.
            for (_, slot, wire) in &holders {
                let _ = tmux_backend::ops::set_pane_option(
                    &ep.conn,
                    panes[slot.0],
                    tmux_backend::ops::VIEW,
                    &format!("{instance}/{wire}"),
                )
                .await;
            }
            if !app.pinned {
                let _ = tmux_backend::ops::set_window_option(
                    &ep.conn,
                    window,
                    tmux_backend::ops::WINDOW_PINS,
                    crate::pins::NO_PINS,
                )
                .await;
            }
            // The windows whose place it took.
            for old in closing {
                let _ = tmux_backend::ops::kill_window(&ep.conn, old).await;
            }
            let _ = tmux_backend::ops::select_window(&ep.conn, window).await;
            let _ = ep.tracker.refresh().await;
            crate::service::publish_topology(state, ep);
            Ok::<_, RpcError>((window, panes))
        }
        .await;
        let (window, panes) = match made {
            Ok(m) => m,
            Err(e) => {
                for (id, _, _) in holders {
                    state.apps.abandon(&id).await;
                }
                return Err(e);
            }
        };
        for (id, slot, _) in &holders {
            state.apps.launched(id, panes[slot.0].0).await;
        }
        let roles: Vec<(String, u32)> = app
            .roles()
            .map(|(slot, role)| (role.to_owned(), panes[slot.0].0))
            .collect();
        let grant = api::Grant {
            panes: roles.iter().map(|(_, pane)| *pane).collect(),
            all_panes: false,
            ..p.grant.unwrap_or_default()
        };
        self.start_as(
            state,
            instance.clone(),
            api::StartApp {
                app_id: p.app_id.clone(),
                grant: Some(grant),
                argv: p.argv,
                cwd: p.cwd,
            },
            Some((window.0, roles)),
        )?;
        self.opened_from(state, &instance, Some(p.layout), p.stamp);
        log::info(format!(
            "apps: window app {} opened in window @{} as {instance}",
            p.app_id, window.0
        ));
        Ok(api::AppWindowOpened {
            instance,
            window: window.0,
            panes: plan.declared.iter().map(|r| panes[r.0].0).collect(),
            existing: false,
            restarted: false,
            replaced,
        })
    }

    /// An open window of app `app_id`'s window instances, selected: one
    /// made from `layout` when there is one, else the oldest.
    async fn open_window_of(
        &self,
        state: &Arc<crate::service::State>,
        app_id: &str,
        layout: &str,
    ) -> Option<api::AppWindowOpened> {
        let candidates: Vec<String> = {
            let running = self.running.lock().ok()?;
            let mut c: Vec<(bool, u64, String)> = running
                .iter()
                .filter_map(|(name, s)| {
                    let i = s.info.lock().ok()?;
                    (i.app_id == app_id && i.window.is_some()).then(|| {
                        (
                            i.layout.as_deref() != Some(layout),
                            i.started_unix_ms,
                            name.clone(),
                        )
                    })
                })
                .collect();
            c.sort();
            c.into_iter().map(|(_, _, n)| n).collect()
        };
        let mut guard = state.endpoint().await.ok()?;
        let ep = guard.as_mut()?;
        let inv = ep.tracker.inventory();
        for instance in candidates {
            let prefix = format!("{instance}/");
            let shown = inv
                .panes
                .iter()
                .find(|(_, p)| p.view.as_deref().is_some_and(|v| v.starts_with(&prefix)));
            if let Some((_, pane)) = shown {
                let window = pane.window;
                let panes = inv
                    .panes
                    .iter()
                    .filter(|(_, p)| p.window == window)
                    .map(|(id, _)| id.0)
                    .collect();
                let _ = tmux_backend::ops::select_window(&ep.conn, window).await;
                return Some(api::AppWindowOpened {
                    instance,
                    window: window.0,
                    panes,
                    existing: true,
                    restarted: false,
                    replaced: None,
                });
            }
        }
        None
    }

    /// Stop each window app's instance whose last view pane closed; its
    /// terminals stay as ordinary panes.
    pub fn reap(&self, state: &crate::service::State, inv: &tmux_backend::Inventory) {
        let shown: std::collections::HashSet<&str> = inv
            .panes
            .values()
            .filter_map(|p| p.view.as_deref()?.split_once('/').map(|(i, _)| i))
            .collect();
        let gone: Vec<String> = self
            .running
            .lock()
            .map(|r| {
                r.iter()
                    .filter(|(name, s)| {
                        s.info.lock().is_ok_and(|i| i.window.is_some())
                            && !shown.contains(name.as_str())
                    })
                    .map(|(name, _)| name.clone())
                    .collect()
            })
            .unwrap_or_default();
        for name in gone {
            log::info(format!("apps: the last view pane of {name} closed"));
            let _ = self.stop(state, &name);
        }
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
            let _ = self.halt(state, &n);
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
            window: info.window,
            roles: info
                .roles
                .iter()
                .map(|(role, pane)| api::AppRole {
                    role: role.clone(),
                    pane: *pane,
                })
                .collect(),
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
    info: Arc<Mutex<Info>>,
    mut stopped: tokio::sync::watch::Receiver<bool>,
    again: Arc<tokio::sync::Notify>,
) {
    let mut backoff = FIRST_BACKOFF;
    loop {
        if *stopped.borrow() {
            return;
        }
        let Some(st) = state.upgrade() else { return };
        // What it starts with now: a newer install may have changed it.
        let Some(p) = info.lock().ok().map(|i| i.start.clone()) else {
            return;
        };
        // Asked to start again on purpose: at once, and not a failure.
        let mut on_purpose = false;
        let ran = tokio::time::Instant::now();
        let problem = match st.apps.prepare_instance(&instance, &p).await {
            Err(e) => Some(e.message),
            Ok((launch, env)) => {
                let roles = info
                    .lock()
                    .map(|i| {
                        i.roles
                            .iter()
                            .map(|(role, pane)| format!("{role}={pane}"))
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .unwrap_or_default();
                let mut cmd = tokio::process::Command::new(&p.argv[0]);
                cmd.args(&p.argv[1..])
                    .envs(env)
                    .env(app_protocol::ROLES_ENV, roles)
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
                            () = again.notified() => {
                                let _ = child.kill().await;
                                on_purpose = true;
                                None
                            }
                        }
                    }
                }
            }
        };
        if *stopped.borrow() {
            return;
        }
        if on_purpose {
            if let Ok(mut i) = info.lock() {
                i.pid = None;
                i.restarting = false;
            }
            backoff = FIRST_BACKOFF;
            continue;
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
            () = again.notified() => {}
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
