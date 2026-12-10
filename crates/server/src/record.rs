//! The instances the daemon runs and the view panes that show them,
//! recorded in the state directory (`instances.json`, owner only), so a
//! restarted daemon starts the instances again and takes the holders back
//! (`docs/termapp.md`, "After a restart").
//!
//! A holder resumes with its launch id and no ticket: the daemon accepts
//! it only from the pane's own recorded process (by the socket's peer
//! credentials), once per pane per daemon start, for the same view. The
//! single-use launch ticket stays the only way to begin a registration.
//!
//! A pane app (`apps.launch`) is recorded too: its pane, the pane's
//! process, the process that registered, and the grant it was given. It
//! resumes the same way, from that same process only, while the pane still
//! runs the same program and no host is connected for it; it gets the
//! recorded grant, never another.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::log;

/// A recorded instance: how it was started, and its window app's window.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Instance {
    pub start: api::StartApp,
    #[serde(default)]
    pub window: Option<u32>,
    #[serde(default)]
    pub roles: Vec<(String, u32)>,
    /// A window app's instance: the layout its window was made from, and
    /// the package's stamp then.
    #[serde(default)]
    pub layout: Option<String>,
    #[serde(default)]
    pub stamp: Option<String>,
}

/// A recorded view pane: its pane, the process that holds it, and what it
/// shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Holder {
    pub pane: u32,
    pub pid: u32,
    pub instance: String,
    pub view: String,
}

/// A recorded pane app: its pane, the pane's process, the process that
/// registered for it, and what it registered as.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PaneApp {
    pub pane: u32,
    pub pid: u32,
    pub peer: u32,
    pub instance: String,
    pub app_id: String,
    pub grant: api::Grant,
}

/// What a resume takes back.
#[derive(Debug)]
pub enum Resumed {
    Holder(Holder),
    App(PaneApp),
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct File {
    #[serde(default)]
    instances: BTreeMap<String, Instance>,
    /// By launch id.
    #[serde(default)]
    holders: BTreeMap<String, Holder>,
    /// Pane apps, by launch id.
    #[serde(default)]
    apps: BTreeMap<String, PaneApp>,
}

/// The record, kept in memory and written whole on every change.
#[derive(Debug, Default)]
pub struct Record {
    file: Mutex<File>,
    /// Launch ids that resumed since this daemon started.
    resumed: Mutex<BTreeSet<String>>,
    /// Instances that could not start again, with why; their holders are
    /// told.
    refused: Mutex<BTreeMap<String, String>>,
    restoring: std::sync::atomic::AtomicBool,
}

fn path() -> PathBuf {
    platform::state_dir().join("instances.json")
}

impl Record {
    /// The record the last daemon left.
    pub fn load() -> Record {
        let file = std::fs::read(path())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Record {
            file: Mutex::new(file),
            ..Record::default()
        }
    }

    fn save(&self, f: &File) {
        let p = path();
        let tmp = p.with_extension("json.tmp");
        let written = serde_json::to_vec_pretty(f)
            .map_err(|e| e.to_string())
            .and_then(|bytes| {
                use std::io::Write as _;
                use std::os::unix::fs::OpenOptionsExt as _;
                let mut out = std::fs::OpenOptions::new()
                    .write(true)
                    .create(true)
                    .truncate(true)
                    .mode(0o600)
                    .open(&tmp)
                    .map_err(|e| e.to_string())?;
                out.write_all(&bytes).map_err(|e| e.to_string())?;
                std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
            });
        if let Err(e) = written {
            log::warn(format!("apps: the instance record was not written: {e}"));
        }
    }

    fn change(&self, f: impl FnOnce(&mut File)) {
        if let Ok(mut file) = self.file.lock() {
            f(&mut file);
            let copy = file.clone();
            drop(file);
            self.save(&copy);
        }
    }

    /// Instance `name` started.
    pub fn started(&self, name: &str, i: Instance) {
        self.change(|f| {
            f.instances.insert(name.to_owned(), i);
        });
    }

    /// Instance `name` was stopped: it and its view panes are forgotten.
    pub fn stopped(&self, name: &str) {
        self.change(|f| {
            f.instances.remove(name);
            f.holders.retain(|_, h| h.instance != name);
        });
    }

    /// A view pane registered: launch `id` holds pane `pane` with process
    /// `pid`, showing `view` of `instance`.
    pub fn held(&self, id: &str, h: Holder) {
        self.change(|f| {
            f.holders.insert(id.to_owned(), h);
        });
    }

    /// A pane app registered, as launch `id`.
    pub fn hosted(&self, id: &str, a: PaneApp) {
        self.change(|f| {
            // A pane has one app: an earlier one there is over.
            f.apps.retain(|_, old| old.pane != a.pane);
            f.apps.insert(id.to_owned(), a);
        });
    }

    /// The pane app launch `id` is, if one is recorded.
    pub fn pane_app(&self, id: &str) -> Option<PaneApp> {
        self.file.lock().ok()?.apps.get(id).cloned()
    }

    /// The recorded pane apps, by launch id.
    pub fn pane_apps(&self) -> BTreeMap<String, PaneApp> {
        self.file.lock().map(|f| f.apps.clone()).unwrap_or_default()
    }

    /// Forget these pane app launches.
    pub fn drop_apps(&self, ids: &[String]) {
        if !ids.is_empty() {
            self.change(|f| f.apps.retain(|id, _| !ids.contains(id)));
        }
    }

    /// Forget the view panes and pane apps not in `panes`.
    pub fn prune(&self, panes: &dyn Fn(u32) -> bool) {
        let gone = self.file.lock().is_ok_and(|f| {
            f.holders.values().any(|h| !panes(h.pane)) || f.apps.values().any(|a| !panes(a.pane))
        });
        if gone {
            self.change(|f| {
                f.holders.retain(|_, h| panes(h.pane));
                f.apps.retain(|_, a| panes(a.pane));
            });
        }
    }

    /// Whether the last daemon left anything to bring back.
    pub fn is_empty(&self) -> bool {
        self.file
            .lock()
            .is_ok_and(|f| f.instances.is_empty() && f.holders.is_empty() && f.apps.is_empty())
    }

    /// What the last daemon left: its instances, and its view panes.
    pub fn snapshot(&self) -> (BTreeMap<String, Instance>, BTreeMap<String, Holder>) {
        self.file
            .lock()
            .map(|f| (f.instances.clone(), f.holders.clone()))
            .unwrap_or_default()
    }

    /// Keep only `holders` and the instances `keep` names.
    pub fn replace(&self, keep: &BTreeSet<String>, holders: BTreeMap<String, Holder>) {
        self.change(|f| {
            f.instances.retain(|name, _| keep.contains(name));
            f.holders = holders;
        });
    }

    /// Instance `name` could not start again, because of `why`.
    pub fn refuse(&self, name: &str, why: String) {
        if let Ok(mut r) = self.refused.lock() {
            r.insert(name.to_owned(), why);
        }
    }

    /// The view pane launch `id` holds, for a resume. Why not, when its
    /// instance could not start again.
    pub fn holder(&self, id: &str) -> Result<Holder, String> {
        let h = self
            .file
            .lock()
            .ok()
            .and_then(|f| f.holders.get(id).cloned())
            .ok_or("no such view pane to resume")?;
        if let Some(why) = self
            .refused
            .lock()
            .ok()
            .and_then(|r| r.get(&h.instance).cloned())
        {
            return Err(why);
        }
        Ok(h)
    }

    /// Launch `id` resumed: the first time since this daemon started, or
    /// `false`.
    pub fn mark_resumed(&self, id: &str) -> bool {
        self.resumed
            .lock()
            .is_ok_and(|mut r| r.insert(id.to_owned()))
    }

    /// Whether the record has been brought back yet (once per start).
    pub fn begin_restore(&self) -> bool {
        !self
            .restoring
            .swap(true, std::sync::atomic::Ordering::SeqCst)
    }
}

fn forbidden(msg: impl Into<String>) -> api::RpcError {
    api::RpcError::new(api::code::FORBIDDEN, msg)
}

/// Start the recorded instances again and keep the view panes that are
/// still theirs: a pane that is gone, shows something else, or runs
/// another program is dropped, and an instance with no view pane left is
/// not started. An app removed while the daemon was down is not started;
/// its panes are told why. Once per daemon start.
pub async fn restore(state: &std::sync::Arc<crate::service::State>, ep: &workspace_host::Endpoint) {
    if !state.record.begin_restore() {
        return;
    }
    // A pane app whose pane is gone, or runs another program now, has
    // nothing to take back.
    let mut over = Vec::new();
    for (id, a) in state.record.pane_apps() {
        if tmux_backend::ops::pane_pid(&ep.conn, domain::TmuxPaneId(a.pane))
            .await
            .ok()
            != Some(a.pid)
        {
            over.push(id);
        }
    }
    state.record.drop_apps(&over);
    let (instances, holders) = state.record.snapshot();
    if instances.is_empty() && holders.is_empty() {
        return;
    }
    let inv = ep.tracker.inventory();
    let mut kept = BTreeMap::new();
    for (id, h) in holders {
        let pane = domain::TmuxPaneId(h.pane);
        let shows = format!("{}/{}", h.instance, h.view);
        let same = inv
            .panes
            .get(&pane)
            .is_some_and(|p| p.view.as_deref() == Some(shows.as_str()))
            && tmux_backend::ops::pane_pid(&ep.conn, pane).await.ok() == Some(h.pid);
        if same {
            kept.insert(id, h);
        }
    }
    let mut keep = BTreeSet::new();
    for (name, i) in &instances {
        if !kept.values().any(|h| &h.instance == name) {
            log::info(format!(
                "apps: {name} not started again: no view pane of it is left"
            ));
            continue;
        }
        keep.insert(name.clone());
        let manifest = i
            .start
            .argv
            .iter()
            .skip_while(|a| a.as_str() != "--instance")
            .nth(1);
        if manifest.is_some_and(|m| !std::path::Path::new(m).is_file()) {
            let why = format!(
                "the app `{}` was removed while the daemon was down",
                i.start.app_id
            );
            log::warn(format!("apps: {name} not started again: {why}"));
            state.record.refuse(name, why);
            continue;
        }
        match state.instances.start_as(
            state,
            name.clone(),
            i.start.clone(),
            i.window.map(|w| (w, i.roles.clone())),
        ) {
            Ok(_) => {
                state
                    .instances
                    .opened_from(state, name, i.layout.clone(), i.stamp.clone());
                log::info(format!("apps: {name} started again after a restart"))
            }
            Err(e) => {
                log::warn(format!("apps: {name} could not start again: {}", e.message));
                state.record.refuse(name, e.message);
            }
        }
    }
    state.record.replace(&keep, kept);
}

/// A resume, after a restart: launch `id` from process `peer`.
///
/// A holder's is accepted only from the recorded pane's own process (or
/// one under it), while the pane still shows the recorded view, once per
/// daemon start. A pane app's is accepted only from the very process that
/// registered, while the pane still runs the recorded program and no host
/// is connected for it.
pub async fn resume(
    state: &std::sync::Arc<crate::service::State>,
    id: &str,
    peer: Option<u32>,
) -> Result<Resumed, api::RpcError> {
    let peer = peer.ok_or_else(|| forbidden("the connecting process cannot be identified"))?;
    // Connecting here brings the record back first, if no one has yet:
    // what could not start again is known before the holder is.
    let guard = state.endpoint().await?;
    let ep = guard
        .as_ref()
        .ok_or_else(|| api::RpcError::new(api::code::UNAVAILABLE, "endpoint not connected"))?;
    if let Some(a) = state.record.pane_app(id) {
        let pane = domain::TmuxPaneId(a.pane);
        if !ep.tracker.inventory().panes.contains_key(&pane) {
            return Err(forbidden("the app's pane is gone"));
        }
        if tmux_backend::ops::pane_pid(&ep.conn, pane).await.ok() != Some(a.pid) {
            return Err(forbidden("the app's pane runs another program now"));
        }
        drop(guard);
        if peer != a.peer || !crate::apps::descends_from(peer, a.pid) {
            log::warn(format!(
                "apps: resume of {id} refused: process {peer} is not the app in pane %{}",
                a.pane
            ));
            return Err(forbidden(
                "the resuming process is not the one that registered",
            ));
        }
        if state.apps.pane_live(a.pane) {
            return Err(forbidden("the app in this pane is already connected"));
        }
        log::info(format!(
            "apps: `{}` resumed in pane %{} as {}",
            a.app_id, a.pane, a.instance
        ));
        return Ok(Resumed::App(a));
    }
    let h = state.record.holder(id).map_err(forbidden)?;
    let pane = domain::TmuxPaneId(h.pane);
    let shows = format!("{}/{}", h.instance, h.view);
    let still = ep
        .tracker
        .inventory()
        .panes
        .get(&pane)
        .is_some_and(|p| p.view.as_deref() == Some(shows.as_str()));
    if !still {
        return Err(forbidden(
            "the view pane is gone, or shows something else now",
        ));
    }
    if tmux_backend::ops::pane_pid(&ep.conn, pane).await.ok() != Some(h.pid) {
        return Err(forbidden("the view pane runs another program now"));
    }
    drop(guard);
    if !crate::apps::descends_from(peer, h.pid) {
        log::warn(format!(
            "apps: resume of {id} refused: process {peer} is not pane %{}'s",
            h.pane
        ));
        return Err(forbidden("the resuming process is not the view pane's"));
    }
    if !state.record.mark_resumed(id) {
        return Err(forbidden("this view pane has already resumed"));
    }
    log::info(format!("apps: view pane %{} resumed for {shows}", h.pane));
    Ok(Resumed::Holder(h))
}
