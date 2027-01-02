//! The daemon's implementation of the API (one `Service`, reached through
//! the wire protocol now and JSON-RPC later).

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Instant;

use api::{RpcError, code};
use domain::ServerKey;
use tmux_backend::{Connection, ConnectionConfig, InventoryTracker, LinkState, Socket};
use tokio::sync::{Mutex, Notify};
use workspace_host::{Actions, Endpoint};

use crate::log;

/// The tmux server this daemon drives.
#[derive(Debug, Clone)]
pub struct EndpointConfig {
    pub name: String,
    pub program: PathBuf,
    pub socket: Socket,
    /// Dreamer's own server (ADR 0015): started when it is not running.
    pub own: bool,
    /// `-f` when starting Dreamer's own server, and sourced into it when
    /// the daemon attaches and when the file changes; `None` lets tmux find
    /// the user's configuration.
    pub config_file: Option<PathBuf>,
    /// `config_file` is Dreamer's `tmux.conf`, written from its starter
    /// when missing.
    pub starter: bool,
}

/// Unfinished pastes by pane and paste id: the bytes so far, and when the
/// last part came.
pub type Pastes = std::collections::HashMap<(u32, u64), (Vec<u8>, std::time::Instant)>;

/// An unfinished paste with no new part for this long is dropped.
const PASTE_IDLE: std::time::Duration = std::time::Duration::from_secs(60);

/// What all unfinished pastes may hold together: 128 MiB, or
/// `DREAMER_TEST_PASTE_TOTAL` bytes in tests.
fn pending_paste_limit() -> usize {
    std::env::var("DREAMER_TEST_PASTE_TOTAL")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(128 << 20)
}

impl EndpointConfig {
    pub(crate) fn describe(&self) -> String {
        match &self.socket {
            Socket::Default => "default".into(),
            Socket::Name(n) if self.own => format!("-L {n} (Dreamer's own)"),
            Socket::Name(n) => format!("-L {n}"),
            Socket::Path(p) => format!("-S {}", p.display()),
        }
    }

    /// Write Dreamer's `tmux.conf` from its starter when it is the file to
    /// read and it is missing.
    fn prepare(&self) -> Result<(), String> {
        if tmux_backend::choice::prepare(self.config_file.as_deref(), self.starter)? {
            log::info(format!(
                "wrote {} from Dreamer's starter",
                self.config_file
                    .as_deref()
                    .unwrap_or_else(|| "".as_ref())
                    .display()
            ));
        }
        Ok(())
    }

    /// Read `config_file` into Dreamer's own server again (`source-file`):
    /// a server an earlier Dreamer started with another file, or an edit
    /// saved since. Only Dreamer's own server; a problem is logged and
    /// nothing else changes.
    pub(crate) async fn apply_config(&self) {
        let Some(f) = self.config_file.as_ref().filter(|_| self.own) else {
            return;
        };
        if f.as_os_str() == "/dev/null" {
            return;
        }
        if let Err(e) = self.prepare() {
            log::warn(format!("tmux configuration not applied: {e}"));
            return;
        }
        let out = self.command().arg("source-file").arg(f).output().await;
        match out {
            Ok(o) if o.status.success() => {
                log::info(format!("tmux configuration applied: {}", f.display()));
            }
            Ok(o) => log::warn(format!(
                "tmux configuration {}: {}",
                f.display(),
                String::from_utf8_lossy(&o.stderr).trim()
            )),
            Err(e) => log::warn(format!("cannot run {}: {e}", self.program.display())),
        }
    }

    /// Start Dreamer's own server with a first session, in the home
    /// folder, reading `config_file` (or the user's tmux configuration).
    /// Never any other server.
    async fn start_own(&self) -> Result<(), String> {
        if !self.own {
            return Err("only Dreamer's own tmux server is started".into());
        }
        self.prepare()?;
        let mut c = self.command();
        if let Some(f) = &self.config_file {
            c.arg("-f").arg(f);
        }
        // Its first session is named after this machine, not tmux's `0`:
        // the name shows in the desktop's strip, beside other machines'.
        let name = platform::session_name(&platform::host_name(), |_| false);
        // Marked as started by Dreamer: its first window is new to every
        // pin (`pins`).
        c.args([
            "new-session",
            "-d",
            "-s",
            name.as_str(),
            ";",
            "set-option",
            "-g",
            crate::pins::FRESH,
            "1",
            ";",
            "set-option",
            "-g",
            NAMED,
            "1",
        ]);
        if let Some(home) = std::env::var_os("HOME") {
            c.current_dir(home);
        }
        let out = c
            .output()
            .await
            .map_err(|e| format!("cannot run {}: {e}", self.program.display()))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
        }
    }

    /// Dreamer's own server, started by a Dreamer that left its first
    /// session with tmux's name `0`: that session is named after this
    /// machine, once (`NAMED` marks the server, so a session somebody
    /// names `0` afterwards keeps the name). Never any other server.
    async fn name_own(&self) {
        if !self.own {
            return;
        }
        let out = self
            .command()
            .args([
                "show-options",
                "-gqv",
                NAMED,
                ";",
                "list-sessions",
                "-F",
                "=#{session_name}",
            ])
            .output()
            .await;
        let Ok(out) = out else { return };
        if !out.status.success() {
            return;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        // The option's value comes first when set; every session's line
        // starts with `=`.
        if text.lines().next().is_some_and(|l| !l.starts_with('=')) {
            return;
        }
        let names: Vec<&str> = text.lines().filter_map(|l| l.strip_prefix('=')).collect();
        let mut c = self.command();
        if names.contains(&"0") {
            let name = platform::session_name(&platform::host_name(), |n| names.contains(&n));
            c.args(["rename-session", "-t", "=0", name.as_str(), ";"]);
        }
        c.args(["set-option", "-g", NAMED, "1"]);
        if let Ok(o) = c.output().await
            && !o.status.success()
        {
            log::warn(format!(
                "tmux session not named: {}",
                String::from_utf8_lossy(&o.stderr).trim()
            ));
        }
    }

    fn command(&self) -> tokio::process::Command {
        let mut c = tokio::process::Command::new(&self.program);
        match &self.socket {
            Socket::Default => {}
            Socket::Name(n) => {
                c.args(["-L", n]);
            }
            Socket::Path(p) => {
                c.arg("-S").arg(p);
            }
        }
        c.stdin(std::process::Stdio::null());
        c
    }
}

#[derive(Debug)]
pub struct State {
    pub identity: wire::Identity,
    pub instance: String,
    pub epoch: u64,
    pub started: Instant,
    pub started_unix_ms: u64,
    pub socket: PathBuf,
    pub log: PathBuf,
    pub endpoint_config: EndpointConfig,
    pub endpoint: Mutex<Option<Endpoint>>,
    pub actions: Mutex<Actions>,
    pub clients: AtomicU32,
    pub shutting_down: AtomicBool,
    pub shutdown: Notify,
    /// Canonical mirrors of the current connection, if connected.
    pub mirrors: tokio::sync::RwLock<Option<mirror::MirrorHost>>,
    /// One input delivery at a time per pane, so a large paste is never
    /// interleaved with other input to that pane, and never holds up input
    /// to another pane.
    pub input: Mutex<std::collections::HashMap<u32, Arc<Mutex<()>>>>,
    /// The latest topology and its revision, for `tmux.watch` connections.
    /// A watch channel: a slow watcher only ever sees the newest.
    pub topology: tokio::sync::watch::Sender<Option<Arc<api::TopologyUpdate>>>,
    /// Who owns each tmux window's size, and every client's latest request
    /// (most recent last), so ownership can pass on disconnect.
    pub sizing: Mutex<std::collections::HashMap<u32, Sizing>>,
    /// The client a person turned to last (`SizeWindow.claim`), which owns
    /// every window it asks a size for; 0 when none has claimed.
    pub sizer: std::sync::atomic::AtomicU64,
    /// Pastes arriving in parts, by (pane, paste id), until the last part.
    /// Pastes still arriving in parts, by pane and paste id, with when
    /// their last part came. Bounded: see [`PASTE_IDLE`] and
    /// [`pending_paste_limit`].
    pub pastes: Mutex<Pastes>,
    /// Interaction leases for automated input.
    pub leases: crate::leases::Leases,
    /// Panes each connection created, and actions waiting for approval.
    pub approvals: crate::approvals::Approvals,
    /// `remote.outbound` in force: what `forward.open` may connect to for
    /// a coordinator. Changed live by the configuration (`config_watch`).
    pub outbound: crate::forward::OutboundRule,
    /// The terminal defaults in force (theme, cursor). The terminal's
    /// colors are the daemon's to set: it owns the canonical mirrors, and
    /// views get them through checkpoints. Changed live by the
    /// configuration (`config_watch`).
    pub terminal: Mutex<mirror::TerminalDefaults>,
    /// When panes nothing follows go Cold (`tiers:` in the settings),
    /// changed live by the configuration.
    pub tiers: Mutex<mirror::TierPolicy>,
    /// The pinned panes configured (`pinned:`), changed live by the
    /// configuration.
    pub pins: std::sync::Mutex<Vec<workspace_config::pins::Pin>>,
    /// The pinned apps' checks (`app:` pins).
    pub pinned_apps: crate::pinned_apps::PinnedApps,
    /// The instances and view panes, kept for a restart.
    pub record: crate::record::Record,
    /// The host usage sampler (`system.usage`).
    pub usage: Arc<crate::usage::Usage>,
    /// When view subscriptions switch between the stream and screen
    /// frames (`render.frames_*`), changed live by the configuration.
    pub frames: crate::feeds::Shared,
    /// Connection epochs: each new control connection gets the next one.
    pub epochs: std::sync::atomic::AtomicU64,
    /// Outbound connections to other hosts' daemons (the coordinator role).
    pub hosts: crate::hosts::Hosts,
    /// Pane app launches waiting for registration.
    pub apps: crate::apps::Apps,
    /// App instances the daemon runs and supervises (`apps.start`).
    pub instances: crate::instances::Instances,
    /// Desktops that make images of app panes, and the requests for them.
    pub captures: crate::captures::Captures,
    /// The event log `events.subscribe` follows.
    pub events: Arc<crate::events::Events>,
    /// Structured messages between connections.
    pub broker: Arc<crate::messages::Broker>,
    /// Supervised extensions.
    pub extensions: crate::extensions::Extensions,
    /// Loaded scripts.
    pub scripts: crate::scripts::Scripts,
    /// Installed filters.
    pub filters: crate::filters::Filters,
    /// Collectors and their tables.
    pub collectors: crate::collectors::Collectors,
    /// Durable memory, through the configured provider.
    pub memory: crate::memories::Memory,
    /// Marks filters put on lines, for clients to draw.
    pub decorations: crate::decorations::Decorations,
    /// What provider hooks report about their sessions.
    pub agents: crate::agents::Agents,
    /// What harnesses told the user (`agents.notifications`).
    pub notes: Arc<crate::notifications::Notifications>,
    /// Agent sessions over harnesses the daemon runs.
    pub sessions: Arc<crate::sessions::Sessions>,
    /// The key scheme on Dreamer's own tmux server (`dream keys`).
    pub keys: crate::keys::Keys,
}

#[derive(Debug, Clone)]
pub struct DaemonService(pub Arc<State>);

/// Methods that act as the calling connection are answered there.
fn for_a_connection(method: &str) -> RpcError {
    RpcError::new(
        code::INVALID_REQUEST,
        format!("{method} needs a streaming connection to the daemon"),
    )
}

/// A desktop answered a web method with another method's result.
fn unexpected() -> RpcError {
    RpcError::new(code::INTERNAL, "the desktop answered another method")
}

fn unavailable(msg: String) -> RpcError {
    RpcError::new(code::UNAVAILABLE, msg)
}

/// Typing is about to go to `pane`: if tmux has it in view mode (to show
/// that a hook's command failed, for example), leave the mode first.
/// tmux would give the keys to the mode, and no Dreamer view draws it, so
/// the pane would look as usual and take no typing. What tmux was showing
/// goes to the log, since leaving the mode discards it.
async fn left_view_mode(
    conn: &tmux_backend::Connection,
    pane: domain::TmuxPaneId,
) -> Result<(), RpcError> {
    let shown = tmux_backend::ops::leave_view_mode(conn, pane)
        .await
        .map_err(|e| unavailable(tmux_backend::ops::failure_message(&e)))?;
    if let Some(lines) = shown {
        // The end of it: a failed command's status is its last line.
        let lines = tmux_backend::ops::view_mode_excerpt(&lines);
        log::info(format!(
            "pane %{} was in tmux's view mode, which takes the pane's keys; left it to type. tmux showed: {}",
            pane.0,
            if lines.is_empty() {
                "nothing".to_owned()
            } else {
                lines.join(" | ")
            }
        ));
    }
    Ok(())
}

impl State {
    /// The endpoint, connecting on first use and after its link dropped.
    pub(crate) async fn endpoint(
        self: &Arc<Self>,
    ) -> Result<tokio::sync::MutexGuard<'_, Option<Endpoint>>, RpcError> {
        let mut guard = self.endpoint.lock().await;
        let live = guard
            .as_ref()
            .is_some_and(|e| !matches!(e.conn.state(), LinkState::Failed));
        if !live {
            // The tmux server the lost link was to: window ids, and so the
            // sizes kept for them, mean something only there.
            let before = guard.as_ref().map(|e| e.tracker.inventory().server.clone());
            *guard = None;
            let cfg = &self.endpoint_config;
            // Test harnesses set this so no test can reach the user's own
            // tmux server, even by forgetting to name an isolated socket.
            if let Some(why) = tmux_backend::choice::forbidden(&cfg.socket) {
                return Err(unavailable(why.into()));
            }
            let sessions = || async {
                let out = cfg
                    .command()
                    .args(["list-sessions", "-F", ATTACH_FORMAT])
                    .output()
                    .await
                    .map_err(|e| {
                        unavailable(format!("cannot run {}: {e}", cfg.program.display()))
                    })?;
                Ok::<_, RpcError>(
                    out.status
                        .success()
                        .then(|| attach_session(&String::from_utf8_lossy(&out.stdout)))
                        .flatten(),
                )
            };
            let mut chosen = sessions().await?;
            if chosen.is_none() && cfg.own {
                // Dreamer's own server: start it, as a terminal starts its
                // first shell.
                cfg.start_own().await.map_err(|e| {
                    unavailable(format!("cannot start tmux {}: {e}", cfg.describe()))
                })?;
                chosen = sessions().await?;
                // It has read its configuration file; the key scheme in
                // use comes after it.
                crate::keys::settle(cfg, &self.keys, crate::keys::Why::Started).await;
            } else if chosen.is_some() {
                // Running already, maybe started with another file: the
                // file is read again, unless a key scheme is in use over
                // the file as it is.
                crate::keys::settle(cfg, &self.keys, crate::keys::Why::Attached).await;
                cfg.name_own().await;
            }
            let Some(session) = chosen else {
                return Err(unavailable(format!(
                    "no tmux server with sessions on endpoint `{}` (tmux {})",
                    cfg.name,
                    cfg.describe()
                )));
            };
            let primary = session
                .strip_prefix('$')
                .and_then(|n| n.parse::<u32>().ok())
                .ok_or_else(|| unavailable(format!("tmux named a session `{session}`")))?;
            let mut config =
                ConnectionConfig::new(cfg.program.clone(), cfg.socket.clone(), session);
            config.config_file = None;
            // tmux sends a control client output only for panes in its
            // session, so the mirrors keep a client on every other session
            // too. They never size a window (`ignore-size`); `read-only`
            // is not used, as tmux 3.8 then sends a control client no
            // pane output at all.
            let mut each = config.clone();
            each.attach_flags = Some("ignore-size".into());
            let (conn, events) = Connection::spawn(config).await.map_err(|e| {
                unavailable(format!("cannot attach to tmux {}: {e}", cfg.describe()))
            })?;
            // The mirrors take the event stream first: responses to the
            // commands below only arrive while events keep flowing.
            let epoch = domain::ConnectionEpoch(self.epochs.fetch_add(1, Ordering::SeqCst) + 1);
            let mut mc = mirror_config();
            // The terminal defaults in force: from the configuration when
            // the daemon started, or as a later valid change left them.
            mc.terminal = *self.terminal.lock().await;
            mc.sessions = Some(mirror::SessionClients {
                connection: each,
                primary,
            });
            let (host, changes) = mirror::MirrorHost::start(conn.clone(), events, epoch, mc)
                .await
                .map_err(|e| unavailable(format!("cannot start mirror workers: {e}")))?;
            let (tracker, _) = InventoryTracker::start(
                conn.clone(),
                ServerKey(cfg.name.clone()),
                cfg.name.clone(),
            )
            .await
            .map_err(|e| unavailable(format!("cannot read tmux {}: {e}", cfg.describe())))?;
            log::info(format!(
                "attached to tmux endpoint `{}` ({})",
                cfg.name,
                cfg.describe()
            ));
            host.sync_placed(
                tracker.inventory().server.clone(),
                mirrored_panes(&tracker),
                placement(tracker.inventory()),
            )
            .await;
            *self.mirrors.write().await = Some(host.clone());
            tokio::spawn(follow_buffers(Arc::downgrade(self), host.clone()));
            tokio::spawn(reconcile(Arc::downgrade(self), host, changes));
            *guard = Some(Endpoint {
                name: cfg.name.clone(),
                conn,
                tracker,
            });
            // Pins for the windows there now (the first window of a server
            // Dreamer started, `existing: true` pins); later windows come
            // through `reconcile`.
            if let Some(ep) = guard.as_mut() {
                // What an older Dreamer's harness drawer parked becomes
                // ordinary windows before anything is drawn.
                crate::harness::adopt_drawers(ep).await;
                // What the last daemon ran comes back first, so a pinned
                // app's panes find their instance.
                crate::record::restore(self, ep).await;
                crate::pins::sync(self, ep, true).await;
                if before.as_ref() == Some(&ep.tracker.inventory().server) {
                    reapply_sizes(self, ep).await;
                }
            }
        }
        Ok(guard)
    }
}

/// Set on Dreamer's own tmux server once its first session has its name
/// (`name_own`).
const NAMED: &str = "@dreamer_named";

/// One `list-sessions` row: id, attached clients, last activity (Unix
/// seconds), then the name, which may hold spaces and so comes last.
const ATTACH_FORMAT: &str = "#{session_id} #{session_attached} #{session_activity} #{session_name}";

/// Sessions Dreamer made for itself: the holding session an older
/// Dreamer's harness drawer left, until its panes are moved out of it.
const OWN_SESSION_PREFIX: &str = "_dreamer_";

/// The session the daemon's main control client (the one commands go
/// through) attaches to, from [`ATTACH_FORMAT`] rows. The link fails when
/// that session is killed, so it should be the one the user works in:
/// never one of Dreamer's own while another exists, then one a client is
/// attached to, then the most recently active, then the lowest id. Every
/// other session gets a control client of its own for the mirrors.
fn attach_session(rows: &str) -> Option<String> {
    let mut best: Option<(bool, bool, u64, std::cmp::Reverse<u32>, &str)> = None;
    for row in rows.lines() {
        let mut f = row.splitn(4, ' ');
        let (Some(id), Some(attached), Some(activity), name) =
            (f.next(), f.next(), f.next(), f.next())
        else {
            continue;
        };
        let Some(n) = id.strip_prefix('$').and_then(|n| n.parse::<u32>().ok()) else {
            continue;
        };
        let key = (
            !name.unwrap_or("").starts_with(OWN_SESSION_PREFIX),
            attached.parse::<u32>().is_ok_and(|a| a > 0),
            activity.parse::<u64>().unwrap_or(0),
            std::cmp::Reverse(n),
            id,
        );
        if best.as_ref().is_none_or(|b| key > *b) {
            best = Some(key);
        }
    }
    best.map(|b| b.4.to_owned())
}

/// Report each change to tmux's paste buffers as a `clipboard.tmux_buffer`
/// event, except Dreamer's own writes, for as long as the host lives.
async fn follow_buffers(state: std::sync::Weak<State>, host: mirror::MirrorHost) {
    let mut rx = host.buffers();
    while rx.changed().await.is_ok() {
        let name = rx.borrow_and_update().1.clone();
        let Some(state) = state.upgrade() else {
            return;
        };
        let own = host
            .buffer_get(Some(&name))
            .await
            .is_some_and(|text| host.is_own_buffer(&text));
        if !own {
            state.events.tmux_buffer(&name);
        }
    }
}

/// Mirror settings: the defaults, with journal limits from
/// `DREAMER_JOURNAL_PANE_BYTES` and `DREAMER_JOURNAL_HOST_BYTES` if set.
fn mirror_config() -> mirror::MirrorConfig {
    let mut c = mirror::MirrorConfig::default();
    let env = |name: &str| {
        std::env::var(name)
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
    };
    if let Some(b) = env("DREAMER_JOURNAL_PANE_BYTES") {
        c.retention.per_pane_bytes = b;
    }
    if let Some(b) = env("DREAMER_JOURNAL_HOST_BYTES") {
        c.retention.host_bytes = b;
    }
    // Tests put panes on one worker to measure fairness on a shared owner.
    if let Some(n) = env("DREAMER_MIRROR_WORKERS") {
        c.workers = n.max(1);
    }
    c
}

/// Every pane execution the inventory knows, for the mirrors.
fn mirrored_panes(tracker: &InventoryTracker) -> Vec<(domain::TmuxPaneId, domain::PaneGeneration)> {
    tracker
        .inventory()
        .panes
        .keys()
        .filter_map(|p| tracker.generation(*p).map(|g| (*p, g)))
        .collect()
}

/// Where every pane lives: the sessions holding its window. Each session's
/// control client streams the panes the mirrors take from it.
fn placement(inv: &tmux_backend::Inventory) -> mirror::Placement {
    mirror::Placement {
        sessions: inv.sessions.keys().map(|s| s.0).collect(),
        homes: inv
            .panes
            .iter()
            .map(|(p, info)| {
                let sessions = inv
                    .windows
                    .get(&info.window)
                    .map(|w| w.sessions.iter().map(|s| s.0).collect())
                    .unwrap_or_default();
                (*p, sessions)
            })
            .collect(),
    }
}

/// Keep the mirrors in step with tmux: whenever tmux reports a structural
/// change (windows, layouts, pane processes), re-read the inventory and
/// attach, re-attach, or drop mirrors. Ends with its connection.
async fn reconcile(
    state: std::sync::Weak<State>,
    host: mirror::MirrorHost,
    mut changes: tokio::sync::watch::Receiver<u64>,
) {
    while changes.changed().await.is_ok() {
        // Let a burst of notifications settle into one re-read.
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        changes.borrow_and_update();
        let Some(state) = state.upgrade() else { return };
        let mut guard = state.endpoint.lock().await;
        let Some(ep) = guard.as_mut() else { return };
        if ep.conn.state() == LinkState::Failed {
            return;
        }
        if let Err(e) = ep.tracker.refresh().await {
            log::warn(format!("re-reading tmux for mirrors: {e}"));
            continue;
        }
        crate::pins::sync(&state, ep, false).await;
        // A window app whose last view pane closed stops.
        state.instances.reap(&state, ep.tracker.inventory());
        {
            let inv = ep.tracker.inventory();
            state
                .record
                .prune(&|pane| inv.panes.contains_key(&domain::TmuxPaneId(pane)));
        }
        publish_topology(&state, ep);
        let tmux = ep.tracker.inventory().server.clone();
        let panes = mirrored_panes(&ep.tracker);
        let placed = placement(ep.tracker.inventory());
        drop(guard);
        host.sync_placed(tmux, panes, placed).await;
    }
}

/// A tmux window's sizing: its owner and the latest request per client.
#[derive(Debug, Default)]
pub struct Sizing {
    pub owner: Option<u64>,
    /// (client, cols, rows), most recent last.
    pub requests: Vec<(u64, u16, u16)>,
}

/// Clients whose connection closed give up the windows they own; the most
/// recent other requester takes over and its size is applied once. With no
/// other requester, the window's size is cleared, so tmux sizes it from its
/// other clients (the user's terminal) again; with no such client either,
/// the window keeps its size.
pub async fn release_sizing(state: &State, clients: &[u64]) {
    release_sizes(state, clients, None).await
}

/// [`release_sizing`], for every window the clients size or for `only`
/// one of them.
async fn release_sizes(state: &State, clients: &[u64], only: Option<u32>) {
    if clients.is_empty() {
        return;
    }
    let mut apply = Vec::new();
    let mut clear = Vec::new();
    let mut stop_sizing = false;
    if only.is_none() {
        let _ = state
            .sizer
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |c| {
                clients.contains(&c).then_some(0)
            });
    }
    {
        let mut sizing = state.sizing.lock().await;
        for (window, s) in sizing.iter_mut() {
            if only.is_some_and(|w| w != *window) {
                continue;
            }
            s.requests.retain(|(c, _, _)| !clients.contains(c));
            if s.owner.is_some_and(|o| clients.contains(&o)) {
                s.owner = s.requests.last().map(|(c, _, _)| *c);
                match s.requests.last() {
                    Some((_, cols, rows)) => apply.push((*window, *cols, *rows)),
                    None => clear.push(*window),
                }
            }
        }
        sizing.retain(|_, s| s.owner.is_some());
        // No Dreamer window sizes anything any more: let tmux size every
        // window from the other clients (the user's terminal) again.
        if sizing.is_empty() {
            stop_sizing = true;
        }
    }
    let still: Vec<u32> = state.sizing.lock().await.keys().copied().collect();
    let guard = state.endpoint.lock().await;
    let Some(ep) = guard.as_ref() else { return };
    for (window, cols, rows) in apply {
        let (conn, _) = sizer(state, ep, window).await;
        let _ =
            tmux_backend::ops::size_window(&conn, domain::TmuxWindowId(window), cols, rows).await;
    }
    for window in clear {
        let (conn, of_session) = sizer(state, ep, window).await;
        // Cleared with no other client to size it from, tmux would shrink
        // the window to its `default-size` (80x24) and squeeze every pane,
        // and the next Dreamer window would grow them back out of
        // proportion. With none, the window keeps the size it was drawn at.
        let sessions: Vec<domain::TmuxSessionId> = sessions_of(ep, window)
            .into_iter()
            .map(domain::TmuxSessionId)
            .collect();
        if tmux_backend::ops::others_size(&conn, &sessions)
            .await
            .unwrap_or(true)
        {
            let _ = tmux_backend::ops::clear_window_size(&conn, domain::TmuxWindowId(window)).await;
        }
        // A session's client counts for sizes only while it sizes a
        // window: with none left in its sessions, tmux leaves it out
        // again. The main connection too: Dreamer may still size a window
        // of another session, through that session's client, and the
        // main connection would otherwise go on counting in its own
        // session with its default size.
        if of_session {
            let mine = sessions_of(ep, window);
            let sizes_another = still
                .iter()
                .any(|w| sessions_of(ep, *w).iter().any(|s| mine.contains(s)));
            if !sizes_another {
                let _ = tmux_backend::ops::set_ignore_size(&conn, true).await;
            }
        }
    }
    if stop_sizing {
        let _ = tmux_backend::ops::set_ignore_size(&ep.conn, true).await;
    }
}

/// The daemon attached to the same tmux server again. Its new control
/// clients have no window sizes, so tmux has sized every window Dreamer
/// was sizing from what is left: the new client's default 80x24, or
/// another client. Each window's owner gets its size back, as its last
/// request recorded it. Only the owner's: this changes no ownership and
/// applies nothing a request did not already apply, so it can no more set
/// two views against each other than the request itself did.
async fn reapply_sizes(state: &State, ep: &Endpoint) {
    let owned: Vec<(u32, u16, u16)> = state
        .sizing
        .lock()
        .await
        .iter()
        .filter_map(|(window, s)| {
            let owner = s.owner?;
            let (_, cols, rows) = s.requests.iter().rev().find(|(c, _, _)| *c == owner)?;
            Some((*window, *cols, *rows))
        })
        .collect();
    for (window, cols, rows) in owned {
        let id = domain::TmuxWindowId(window);
        if !ep.tracker.inventory().windows.contains_key(&id) {
            continue;
        }
        let (conn, _) = sizer(state, ep, window).await;
        let _ = tmux_backend::ops::set_ignore_size(&conn, false).await;
        if let Err(e) = tmux_backend::ops::size_window(&conn, id, cols, rows).await {
            log::warn(format!(
                "window @{window} did not get its {cols}x{rows} back after attaching to tmux again: {}",
                tmux_backend::ops::failure_message(&e)
            ));
        }
    }
}

/// The sessions window `window` is linked into, as last read from tmux.
fn sessions_of(ep: &Endpoint, window: u32) -> Vec<u32> {
    ep.tracker
        .inventory()
        .windows
        .get(&domain::TmuxWindowId(window))
        .map(|w| w.sessions.iter().map(|s| s.0).collect())
        .unwrap_or_default()
}

/// The control client that sizes `window`, and whether it is the client
/// of a session that holds the window. tmux counts a control client's
/// window size only for the windows of the session it is attached to, so
/// a window outside the main connection's session is sized through the
/// client the mirrors keep on its own session. A window tmux does not
/// know (yet), or whose session's client is not up, falls to the main
/// connection, as before, which is then not known to be in a session of
/// the window.
async fn sizer(state: &State, ep: &Endpoint, window: u32) -> (tmux_backend::Connection, bool) {
    let sessions = sessions_of(ep, window);
    let mirrors = state.mirrors.read().await.clone();
    let found = match mirrors {
        Some(host) if !sessions.is_empty() => host.client_for(sessions).await,
        _ => None,
    };
    match found {
        Some((conn, _)) => (conn, true),
        None => (ep.conn.clone(), false),
    }
}

/// The endpoint's topology, with its app panes marked.
pub fn topology_of(state: &State, ep: &Endpoint) -> api::Topology {
    let mut t = workspace_host::topology(&ep.name, &ep.tracker);
    state.apps.annotate(&mut t);
    t
}

/// Publish the endpoint's topology to watchers if it changed.
pub fn publish_topology(state: &State, ep: &Endpoint) {
    let topology = topology_of(state, ep);
    state.topology.send_if_modified(|current| {
        if current
            .as_ref()
            .is_some_and(|c| c.topology.as_ref() == Some(&topology))
        {
            return false;
        }
        let revision = current.as_ref().map_or(1, |c| c.revision + 1);
        *current = Some(Arc::new(api::TopologyUpdate {
            revision,
            topology: Some(topology),
        }));
        state.events.topology(revision);
        true
    });
}

/// The runs in a process list, each with how many processes serve it.
/// The pane process `pid` runs in: the one whose own process is `pid`
/// or one of its ancestors.
async fn pane_of_process(state: &State, pid: u32) -> Option<u32> {
    let panes: Vec<(u32, u32)> = {
        let guard = state.endpoint.lock().await;
        let ep = guard.as_ref()?;
        ep.tracker
            .inventory()
            .panes
            .iter()
            .map(|(id, p)| (id.0, p.pid))
            .collect()
    };
    tokio::task::spawn_blocking(move || {
        panes
            .into_iter()
            .find(|(_, root)| *root != 0 && crate::apps::descends_from(pid, *root))
            .map(|(pane, _)| pane)
    })
    .await
    .ok()
    .flatten()
}

fn runs_of(
    list: &api::ProcessList,
    host: Option<&str>,
    provider: Option<&str>,
) -> Vec<api::AgentRun> {
    list.processes
        .iter()
        .filter(|p| p.provider.is_some())
        .filter(|p| provider.is_none_or(|w| p.provider.as_deref() == Some(w)))
        .map(|p| api::AgentRun {
            host: host.map(str::to_owned),
            pid: p.pid,
            started_unix_ms: p.started_unix_ms,
            provider: p.provider.clone().unwrap_or_default(),
            pane: p.pane,
            cwd: p.cwd.clone(),
            age_ms: list.taken_unix_ms.saturating_sub(p.started_unix_ms),
            cpu_permille: p.cpu_permille,
            rss_kib: p.rss_kib,
            confidence: p.confidence.clone().unwrap_or_default(),
            evidence: p.evidence.clone().unwrap_or_default(),
            instrumentation: "passive".into(),
            state: "running".into(),
            session_id: None,
            last_event_unix_ms: None,
            helpers: list
                .processes
                .iter()
                .filter(|h| h.helper_of == Some(p.pid))
                .count() as u32,
        })
        .collect()
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

pub fn version_info(identity: &wire::Identity) -> api::VersionInfo {
    api::VersionInfo {
        protocol_major: u32::from(wire::PROTOCOL_MAJOR),
        protocol_minor: u32::from(wire::PROTOCOL_MINOR),
        daemon_version: identity.software_version.clone(),
        build_family: identity.build_family.clone(),
        ghostty_commit: terminal_core::family::GHOSTTY_COMMIT.into(),
        platform: format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS),
        api_major: api::PROTOCOL_MAJOR,
        api_minor: api_minor(),
    }
}

/// The API's minor version; `DREAMER_TEST_API_MINOR` stands in for an
/// older daemon's in tests of how a newer one treats it.
fn api_minor() -> u32 {
    std::env::var("DREAMER_TEST_API_MINOR")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(api::PROTOCOL_MINOR)
}

impl api::Service for DaemonService {
    async fn daemon_version(&self, _: api::Empty) -> Result<api::VersionInfo, RpcError> {
        Ok(version_info(&self.0.identity))
    }

    async fn daemon_status(&self, _: api::Empty) -> Result<api::DaemonStatus, RpcError> {
        let s = &self.0;
        let cfg = &s.endpoint_config;
        let (state, detail) = match s.endpoint.try_lock() {
            Ok(guard) => match guard.as_ref().map(|e| e.conn.state()) {
                Some(LinkState::Ready) => (api::LinkState::Live, None),
                Some(LinkState::Recovering) => (
                    api::LinkState::Live,
                    Some("draining late responses after a timeout".to_owned()),
                ),
                Some(LinkState::Failed) => (
                    api::LinkState::Failed,
                    Some("the control connection ended; reconnects on next use".to_owned()),
                ),
                None => (
                    api::LinkState::Unspecified,
                    Some("not connected yet; connects on first use".to_owned()),
                ),
            },
            // Busy running an action: it is connected.
            Err(_) => (api::LinkState::Live, None),
        };
        let tmux_version = cfg
            .command()
            .arg("-V")
            .output()
            .await
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned());
        Ok(api::DaemonStatus {
            pid: std::process::id(),
            started_unix_ms: s.started_unix_ms,
            uptime_ms: s.started.elapsed().as_millis() as u64,
            socket_path: s.socket.display().to_string(),
            log_path: s.log.display().to_string(),
            endpoints: vec![api::EndpointStatus {
                name: cfg.name.clone(),
                socket: cfg.describe(),
                state: state as i32,
                tmux_version,
                detail,
            }],
            version: Some(version_info(&s.identity)),
            clients: s.clients.load(Ordering::Relaxed),
            heap_in_use: platform::heap_in_use(),
            desktops: s.captures.desktops(),
        })
    }

    async fn daemon_diagnostics(&self, _: api::Empty) -> Result<api::Diagnostics, RpcError> {
        Ok(self.diagnostics().await)
    }

    async fn daemon_set_diagnostics(
        &self,
        p: api::DiagnosticsSettings,
    ) -> Result<api::Diagnostics, RpcError> {
        if p.reset {
            perf::reset();
        }
        if p.enabled != perf::on() {
            perf::set_enabled(p.enabled);
            log::info(if p.enabled {
                "performance diagnostics on"
            } else {
                "performance diagnostics off"
            });
        }
        Ok(self.diagnostics().await)
    }

    async fn daemon_shutdown(&self, _: api::Empty) -> Result<api::ShutdownResult, RpcError> {
        self.0.shutting_down.store(true, Ordering::SeqCst);
        log::info("shutdown requested by a client");
        Ok(api::ShutdownResult {
            effect:
                "dreamerd is stopping. tmux sessions, windows, panes, and the programs in them \
                     keep running; no jobs or extensions run under this version of the daemon. \
                     Start it again with `dream ensure-running`."
                    .into(),
        })
    }

    async fn clipboard_read_tmux_buffer(
        &self,
        p: api::TmuxBufferRead,
    ) -> Result<api::TmuxBuffer, RpcError> {
        let host = self.mirror_host(p.endpoint.as_deref()).await?;
        Ok(match host.buffer_get(p.name.as_deref()).await {
            Some(text) => api::TmuxBuffer { found: true, text },
            None => api::TmuxBuffer::default(),
        })
    }

    async fn clipboard_write_tmux_buffer(
        &self,
        p: api::TmuxBufferWrite,
    ) -> Result<api::Empty, RpcError> {
        let host = self.mirror_host(p.endpoint.as_deref()).await?;
        host.buffer_set(&p.text)
            .await
            .map(|()| api::Empty {})
            .map_err(|e| RpcError::new(code::INVALID_PARAMS, e))
    }

    async fn clipboard_list_tmux_buffers(
        &self,
        p: api::TmuxBufferListParams,
    ) -> Result<api::TmuxBufferList, RpcError> {
        let conn = self.tmux_conn(p.endpoint.as_deref()).await?;
        let buffers = tmux_backend::ops::list_buffers(&conn)
            .await
            .map_err(|e| unavailable(format!("cannot list tmux buffers: {e}")))?;
        Ok(api::TmuxBufferList {
            buffers: buffers
                .into_iter()
                .map(|b| api::TmuxBufferInfo {
                    name: b.name,
                    size: b.size,
                    sample: b.sample,
                })
                .collect(),
        })
    }

    async fn tmux_key_options(
        &self,
        p: api::KeyOptionsParams,
    ) -> Result<api::KeyOptions, RpcError> {
        let conn = self.tmux_conn(p.endpoint.as_deref()).await?;
        let o = tmux_backend::ops::key_options(&conn)
            .await
            .map_err(|e| unavailable(format!("cannot read tmux options: {e}")))?;
        Ok(api::KeyOptions {
            prefix: o.prefix,
            prefix2: o.prefix2,
            mode_keys: o.mode_keys,
            mode_style: o.mode_style,
            asking: o.asking,
            everyday: o
                .everyday
                .into_iter()
                .map(|(key, action)| api::EverydayKey {
                    key,
                    action: action.into(),
                })
                .collect(),
            root: o.root,
            windows: o
                .windows
                .into_iter()
                .map(|(key, to)| api::WindowKey {
                    key,
                    to: match to {
                        tmux_backend::ops::WindowKey::Index(n) => n.to_string(),
                        tmux_backend::ops::WindowKey::Next => "next".into(),
                        tmux_backend::ops::WindowKey::Previous => "previous".into(),
                    },
                })
                .collect(),
            status_position: o.status_position,
        })
    }

    async fn tmux_prefix_key(&self, p: api::PrefixKey) -> Result<api::PrefixKeyResult, RpcError> {
        if p.key.is_empty() || p.key.len() > 32 || p.key.contains(char::is_whitespace) {
            return Err(RpcError::new(
                code::INVALID_PARAMS,
                "the key must be one tmux key name, such as c, C-o, or PPage",
            ));
        }
        if p.answer
            .as_deref()
            .is_some_and(|a| a.len() > 1024 || a.contains(char::is_control))
        {
            return Err(RpcError::new(
                code::INVALID_PARAMS,
                "the answer must be one line of at most 1024 bytes",
            ));
        }
        if p.table.as_deref().is_some_and(|t| {
            t.is_empty()
                || t.len() > 64
                || t.contains(|c: char| c.is_whitespace() || c.is_control())
        }) {
            return Err(RpcError::new(
                code::INVALID_PARAMS,
                "the table must be one tmux key table name, such as root",
            ));
        }
        self.check_endpoint(p.endpoint.as_deref())?;
        {
            let guard = self.0.endpoint().await?;
            let ep = guard
                .as_ref()
                .ok_or_else(|| unavailable("endpoint not connected".into()))?;
            if !ep
                .tracker
                .inventory()
                .panes
                .contains_key(&domain::TmuxPaneId(p.pane))
            {
                return Err(RpcError::new(
                    code::NOT_FOUND,
                    format!("pane %{} does not exist", p.pane),
                ));
            }
        }
        let cfg = &self.0.endpoint_config;
        let config = tmux_backend::ConnectionConfig::new(
            cfg.program.clone(),
            cfg.socket.clone(),
            String::new(),
        );
        let out = tmux_backend::ops::typed_key(
            &config,
            domain::TmuxPaneId(p.pane),
            &p.key,
            tmux_backend::ops::KeyTable {
                table: p.table.as_deref(),
                repeating: p.repeating.unwrap_or(false),
            },
            p.answer.as_deref(),
        )
        .await
        .map_err(unavailable)?;
        use tmux_backend::ops::PromptKind;
        Ok(api::PrefixKeyResult {
            mode_cancelled: out.mode_cancelled,
            prompt: out.prompt.map(|q| api::PrefixPrompt {
                kind: match q.kind {
                    PromptKind::Text => "text",
                    PromptKind::Key => "key",
                    PromptKind::Confirm => "confirm",
                }
                .to_owned(),
                label: q.label,
                initial: q.initial,
            }),
            unsupported: out.unsupported,
            message: out.message,
            table: out.table,
            repeat_ms: out
                .repeat
                .map(|d| u32::try_from(d.as_millis()).unwrap_or(u32::MAX)),
            unbound: out.unbound.then_some(true),
            active_pane: out.active.map(|p| p.0),
        })
    }

    async fn tmux_topology(&self, p: api::TopologyParams) -> Result<api::Topology, RpcError> {
        self.check_endpoint(p.endpoint.as_deref())?;
        let mut guard = self.0.endpoint().await?;
        let ep = guard
            .as_mut()
            .ok_or_else(|| unavailable("endpoint not connected".into()))?;
        ep.tracker
            .refresh()
            .await
            .map_err(|e| unavailable(format!("cannot read tmux: {e}")))?;
        publish_topology(&self.0, ep);
        Ok(topology_of(&self.0, ep))
    }

    async fn tmux_size_window(&self, p: api::SizeWindow) -> Result<api::SizeResult, RpcError> {
        self.check_endpoint(p.endpoint.as_deref())?;
        let mut sizing = self.0.sizing.lock().await;
        if p.release {
            drop(sizing);
            // Hand this window over as if the client had disconnected; the
            // other windows it sizes stay its own.
            release_sizes(&self.0, &[p.client], Some(p.window)).await;
            let owner = self
                .0
                .sizing
                .lock()
                .await
                .get(&p.window)
                .and_then(|s| s.owner);
            return Ok(api::SizeResult {
                owner: false,
                applied: false,
                owner_client: owner,
            });
        }
        let (cols, rows) = match (u16::try_from(p.cols), u16::try_from(p.rows)) {
            (Ok(c), Ok(r)) if (2..=10_000).contains(&c) && (2..=10_000).contains(&r) => (c, r),
            _ => {
                return Err(RpcError::new(
                    code::INVALID_PARAMS,
                    format!("{}x{} is not a usable window size", p.cols, p.rows),
                ));
            }
        };
        // The view a person turned to last sizes what it shows: it takes
        // this window over, and every window it asks for later.
        if p.claim {
            self.0.sizer.store(p.client, Ordering::Relaxed);
        }
        let in_use = self.0.sizer.load(Ordering::Relaxed) == p.client;
        let s = sizing.entry(p.window).or_default();
        s.requests.retain(|(c, _, _)| *c != p.client);
        s.requests.push((p.client, cols, rows));
        if in_use {
            s.owner = Some(p.client);
        }
        let owner = *s.owner.get_or_insert(p.client);
        drop(sizing);
        if owner != p.client {
            return Ok(api::SizeResult {
                owner: false,
                applied: false,
                owner_client: Some(owner),
            });
        }
        let guard = self.0.endpoint().await?;
        let ep = guard
            .as_ref()
            .ok_or_else(|| unavailable("endpoint not connected".into()))?;
        // Through a client of a session that holds the window. A size of
        // ours counts again (it may have been set aside when no Dreamer
        // window was sizing anything; another session's client is attached
        // not to count at all).
        let (conn, _) = sizer(&self.0, ep, p.window).await;
        let _ = tmux_backend::ops::set_ignore_size(&conn, false).await;
        tmux_backend::ops::size_window(&conn, domain::TmuxWindowId(p.window), cols, rows)
            .await
            .map_err(|e| {
                RpcError::new(code::INVALID_PARAMS, tmux_backend::ops::failure_message(&e))
            })?;
        Ok(api::SizeResult {
            owner: true,
            applied: true,
            owner_client: Some(owner),
        })
    }

    async fn tmux_watch(&self, p: api::TopologyParams) -> Result<api::TopologyUpdate, RpcError> {
        // Read tmux now, so the reply is current; the connection then
        // follows `State::topology` (see conn.rs).
        self.tmux_topology(p).await?;
        let current = self.0.topology.borrow().clone();
        current
            .map(|u| (*u).clone())
            .ok_or_else(|| unavailable("no topology yet".into()))
    }

    async fn actions_submit(&self, p: api::SubmitAction) -> Result<api::ActionRecord, RpcError> {
        self.check_endpoint(p.endpoint.as_deref())?;
        let mut guard = self.0.endpoint().await?;
        let ep = guard
            .as_mut()
            .ok_or_else(|| unavailable("endpoint not connected".into()))?;
        let mut actions = self.0.actions.lock().await;
        let pane = crate::grants::single_pane(&api::Request::ActionsSubmit(p.clone()));
        {
            use api::action::Kind;
            let input = match p.action.as_ref().and_then(|a| a.kind.as_ref()) {
                Some(Kind::SendInput(a)) => Some((a.pane, a.lease.as_deref())),
                Some(Kind::SendKeys(a)) => Some((a.pane, a.lease.as_deref())),
                _ => None,
            };
            if let Some((target, lease)) = input {
                let lane = Arc::clone(self.0.input.lock().await.entry(target).or_default());
                let _serial = lane.lock().await;
                self.0
                    .leases
                    .admit(target, lease, crate::leases::caller(), true)?;
            }
        }
        let r = actions.submit(ep, p).await?;
        if let (Some(new), Some(c)) = (r.new_pane, crate::leases::caller()) {
            self.0.approvals.created(c.conn, new);
        }
        self.0.events.action(&r, pane);
        log::info(format!(
            "action {} {}{}",
            r.id,
            workspace_host::ledger::state_name(r.state),
            r.reason
                .as_deref()
                .map(|why| format!(": {why}"))
                .unwrap_or_default()
        ));
        Ok(r)
    }

    async fn terminal_read(&self, p: api::ReadParams) -> Result<api::TerminalText, RpcError> {
        self.check_endpoint(p.endpoint.as_deref())?;
        drop(self.0.endpoint().await?);
        let host = self
            .0
            .mirrors
            .read()
            .await
            .clone()
            .ok_or_else(|| unavailable("no mirrors yet".into()))?;
        let pane = domain::TmuxPaneId(p.pane);
        let history = p.history.unwrap_or(0).min(10_000) as usize;
        let mut read = host.read(pane, history).await;
        if read.is_none() {
            // A pane that exists in tmux but is still attaching (or so new
            // the mirrors have not seen it yet, such as an app's own pane
            // right after launch) is worth a short wait. A pane tmux does
            // not know fails at once.
            let exists = {
                let guard = self.0.endpoint().await?;
                match guard.as_ref() {
                    Some(ep) => tmux_backend::ops::pane_pid(&ep.conn, pane).await.is_ok(),
                    None => false,
                }
            };
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            while exists && std::time::Instant::now() < deadline {
                if host.status().await.iter().any(|s| s.pane == pane) {
                    let left = deadline.saturating_duration_since(std::time::Instant::now());
                    if host.wait_live(&[pane], left).await {
                        read = host.read(pane, history).await;
                    }
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        }
        let r = read
            .ok_or_else(|| {
                RpcError::new(code::NOT_FOUND, format!("pane %{} is not mirrored", p.pane))
            })?
            .map_err(|e| RpcError::new(code::INTERNAL, e))?;
        Ok(api::TerminalText {
            pane: r.pane.pane.0,
            generation: r.generation.0,
            epoch: r.epoch.0,
            sequence: r.sequence,
            cols: u32::from(r.cols),
            rows: u32::from(r.rows),
            cursor_x: u32::from(r.cursor.0),
            cursor_y: u32::from(r.cursor.1),
            history_lines: r.history as u32,
            lines: r.lines,
        })
    }

    async fn terminal_mirrors(&self, p: api::TopologyParams) -> Result<api::MirrorList, RpcError> {
        self.check_endpoint(p.endpoint.as_deref())?;
        drop(self.0.endpoint().await?);
        let host = self.0.mirrors.read().await.clone();
        let Some(host) = host else {
            return Ok(api::MirrorList::default());
        };
        let mut mirrors: Vec<api::MirrorStatus> = host
            .status()
            .await
            .into_iter()
            .map(|m| {
                let (state, detail) = match &m.state {
                    mirror::MirrorState::Attaching => (api::MirrorState::Attaching, None),
                    mirror::MirrorState::Live => (api::MirrorState::Live, None),
                    mirror::MirrorState::Failed(e) => (api::MirrorState::Failed, Some(e.clone())),
                    mirror::MirrorState::Cold => (api::MirrorState::Cold, None),
                    mirror::MirrorState::Stale => (api::MirrorState::Stale, None),
                };
                let cold = m.state == mirror::MirrorState::Cold;
                api::MirrorStatus {
                    pane: m.pane.0,
                    generation: m.generation.0,
                    epoch: host.epoch().0,
                    state: state as i32,
                    sequence: m.live.as_ref().map_or(0, |l| l.sequence),
                    ingested_bytes: m.live.as_ref().map_or(0, |l| l.ingested),
                    worker: m.worker as u32,
                    cols: m.live.as_ref().map_or(0, |l| u32::from(l.cols)),
                    rows: m.live.as_ref().map_or(0, |l| u32::from(l.rows)),
                    detail,
                    tier: match m.live.as_ref().map(|l| l.tier) {
                        _ if cold => api::Tier::Cold,
                        Some(mirror::Tier::Hot) => api::Tier::Hot,
                        Some(mirror::Tier::Warm) => api::Tier::Warm,
                        None => api::Tier::Unspecified,
                    } as i32,
                    journal_bytes: m.live.as_ref().map_or(0, |l| l.journal_bytes as u64),
                    journal_first_sequence: m.live.as_ref().map_or(0, |l| l.journal_first),
                    journal_records: m.live.as_ref().map_or(0, |l| l.journal_records as u32),
                    title: m.live.as_ref().and_then(|l| l.title.clone()),
                    cwd: m.live.as_ref().and_then(|l| l.cwd.clone()),
                    reattaches: m.live.as_ref().map_or(0, |l| l.reattaches),
                }
            })
            .collect();
        mirrors.sort_by_key(|m| m.pane);
        let r = host.retention();
        Ok(api::MirrorList {
            mirrors,
            workers: mirror_config().workers as u32,
            host_journal_bytes: host.host_journal_bytes() as u64,
            journal_pane_limit: r.per_pane_bytes as u64,
            journal_host_limit: r.host_bytes as u64,
            journal_max_age_ms: r.max_age.as_millis() as u64,
        })
    }

    async fn terminal_set_tier(&self, p: api::SetTier) -> Result<api::Empty, RpcError> {
        self.check_endpoint(p.endpoint.as_deref())?;
        let tier = match api::Tier::try_from(p.tier) {
            Ok(api::Tier::Hot) => mirror::Tier::Hot,
            Ok(api::Tier::Warm) => mirror::Tier::Warm,
            Ok(api::Tier::Cold) => {
                let host = self.0.mirrors.read().await.clone();
                let Some(h) = host else {
                    return Err(RpcError::new(code::UNAVAILABLE, "no tmux connection"));
                };
                return h
                    .set_cold(domain::TmuxPaneId(p.pane))
                    .await
                    .map(|()| api::Empty {})
                    .map_err(|e| RpcError::new(code::PRECONDITION, e));
            }
            _ => {
                return Err(RpcError::new(
                    code::INVALID_PARAMS,
                    "the tier is hot, warm, or cold",
                ));
            }
        };
        let host = self.0.mirrors.read().await.clone();
        match host {
            Some(h) if h.set_tier(domain::TmuxPaneId(p.pane), tier).await => Ok(api::Empty {}),
            _ => Err(RpcError::new(
                code::NOT_FOUND,
                format!("pane %{} has no live mirror", p.pane),
            )),
        }
    }

    // Subscriptions push data on their connection, so the connection layer
    // (conn.rs) serves them; this path is only reached without one.
    async fn terminal_subscribe(
        &self,
        _: api::TerminalSubscribe,
    ) -> Result<api::Subscription, RpcError> {
        Err(RpcError::new(
            code::INVALID_REQUEST,
            "terminal.subscribe needs a streaming connection to the daemon",
        ))
    }

    async fn terminal_unsubscribe(&self, _: api::Unsubscribe) -> Result<api::Empty, RpcError> {
        Err(RpcError::new(
            code::INVALID_REQUEST,
            "terminal.unsubscribe needs a streaming connection to the daemon",
        ))
    }

    async fn terminal_set_feed(&self, _: api::SetFeed) -> Result<api::FeedSwitch, RpcError> {
        Err(RpcError::new(
            code::INVALID_REQUEST,
            "terminal.set_feed needs a streaming connection to the daemon",
        ))
    }

    async fn terminal_hold_feed(&self, _: api::HoldFeed) -> Result<api::Empty, RpcError> {
        Err(RpcError::new(
            code::INVALID_REQUEST,
            "terminal.hold_feed needs a streaming connection to the daemon",
        ))
    }

    async fn terminal_input(&self, p: api::TerminalInput) -> Result<api::InputResult, RpcError> {
        use api::terminal_input::Event;
        let received = perf::start();
        let host = self.mirror_host(p.endpoint.as_deref()).await?;
        let pane = domain::TmuxPaneId(p.pane);
        let typed = matches!(
            p.event,
            Some(Event::Key(_) | Event::Text(_) | Event::Paste(_))
        );
        let event = match p.event {
            Some(Event::Key(k)) => mirror::InputEvent::Key {
                key: k.key,
                text: k.text,
                mods: u16::try_from(k.mods)
                    .map_err(|_| RpcError::new(code::INVALID_PARAMS, "mods out of range"))?,
                held: k.held,
            },
            Some(Event::Text(t)) => mirror::InputEvent::Text(t.text),
            Some(Event::Paste(v)) => {
                // Gather parts; encode the whole paste once, on the last.
                // A paste whose sender stopped (it left, or never sent the
                // last part) is dropped after a while, and what all
                // unfinished pastes hold together is capped.
                const MAX_PASTE: usize = 64 << 20;
                let mut pastes = self.0.pastes.lock().await;
                let now = std::time::Instant::now();
                pastes.retain(|_, (_, at)| now.duration_since(*at) < PASTE_IDLE);
                let key = (p.pane, v.id);
                let held: usize = pastes
                    .iter()
                    .filter(|(k, _)| **k != key)
                    .map(|(_, (b, _))| b.len())
                    .sum();
                let mine = pastes.get(&key).map_or(0, |(b, _)| b.len());
                if mine + v.data.len() > MAX_PASTE {
                    pastes.remove(&key);
                    return Err(RpcError::new(
                        code::INVALID_PARAMS,
                        "a paste is limited to 64 MiB",
                    ));
                }
                if held + mine + v.data.len() > pending_paste_limit() {
                    pastes.remove(&key);
                    return Err(RpcError::new(
                        code::UNAVAILABLE,
                        "too many pastes are still arriving; try again when they finish",
                    ));
                }
                let entry = pastes.entry(key).or_insert_with(|| (Vec::new(), now));
                entry.0.extend_from_slice(&v.data);
                entry.1 = now;
                if v.more {
                    return Ok(api::InputResult {
                        bytes: 0,
                        batches: 0,
                    });
                }
                mirror::InputEvent::Paste(pastes.remove(&key).map(|(b, _)| b).unwrap_or_default())
            }
            Some(Event::Focus(f)) => mirror::InputEvent::Focus(f.gained),
            Some(Event::Mouse(m)) => {
                use api::{MouseAction as A, MouseButton as B};
                let action = match A::try_from(m.action) {
                    Ok(A::Press) => mirror::MouseAction::Press,
                    Ok(A::Release) => mirror::MouseAction::Release,
                    Ok(A::Motion) => mirror::MouseAction::Motion,
                    _ => {
                        return Err(RpcError::new(
                            code::INVALID_PARAMS,
                            "mouse input needs an action",
                        ));
                    }
                };
                let button = match B::try_from(m.button) {
                    Ok(B::None) => None,
                    Ok(B::Left) => Some(mirror::MouseButton::Left),
                    Ok(B::Middle) => Some(mirror::MouseButton::Middle),
                    Ok(B::Right) => Some(mirror::MouseButton::Right),
                    Ok(B::WheelUp) => Some(mirror::MouseButton::WheelUp),
                    Ok(B::WheelDown) => Some(mirror::MouseButton::WheelDown),
                    Err(_) => {
                        return Err(RpcError::new(code::INVALID_PARAMS, "unknown mouse button"));
                    }
                };
                let clamp = |v: u32| u16::try_from(v).unwrap_or(u16::MAX);
                mirror::InputEvent::Mouse {
                    action,
                    button,
                    col: clamp(m.col),
                    row: clamp(m.row),
                    mods: u16::try_from(m.mods)
                        .map_err(|_| RpcError::new(code::INVALID_PARAMS, "mods out of range"))?,
                    buttons_held: m.buttons_held,
                }
            }
            None => return Err(RpcError::new(code::INVALID_PARAMS, "input needs an event")),
        };
        if !host
            .wait_live(&[pane], std::time::Duration::from_secs(3))
            .await
        {
            return Err(RpcError::new(
                code::NOT_FOUND,
                format!("pane %{} has no live mirror", p.pane),
            ));
        }
        let lane = Arc::clone(self.0.input.lock().await.entry(p.pane).or_default());
        let _serial = lane.lock().await;
        // Decided here, in the pane's lane: input queued behind a person's
        // keystroke finds its lease revoked.
        self.0
            .leases
            .admit(p.pane, p.lease.as_deref(), crate::leases::caller(), typed)?;
        let bytes = host
            .encode(
                pane,
                p.generation.map(domain::PaneGeneration),
                event,
                p.client,
            )
            .await
            .map_err(|e| {
                let c = if e.contains("was replaced") {
                    code::PRECONDITION
                } else if e.contains("no live mirror") {
                    code::NOT_FOUND
                } else {
                    code::INVALID_PARAMS
                };
                RpcError::new(c, e)
            })?;
        let (conn, in_mode) = self
            .0
            .endpoint
            .lock()
            .await
            .as_ref()
            .map(|e| {
                let mode = e.tracker.inventory().panes.get(&pane);
                (e.conn.clone(), mode.is_some_and(|p| p.mode.is_some()))
            })
            .ok_or_else(|| unavailable("endpoint not connected".into()))?;
        // A focus or mouse report for a pane tmux has in a mode is not
        // sent: tmux would read its bytes as keys of the mode (Escape
        // leaves a mode with emacs keys, a digit opens a prompt on this
        // client with vi keys), and the program would not get it anyway.
        if !typed && in_mode {
            return Ok(api::InputResult {
                bytes: 0,
                batches: 0,
            });
        }
        let batches = if bytes.is_empty() {
            0
        } else {
            if received.is_some() {
                perf::finish(perf::Stage::Input, received);
            }
            host.note_input(pane);
            if typed {
                left_view_mode(&conn, pane).await?;
            }
            tmux_backend::ops::send_bytes(&conn, pane, &bytes)
                .await
                .map_err(|e| {
                    RpcError::new(code::UNAVAILABLE, tmux_backend::ops::failure_message(&e))
                })?
        };
        Ok(api::InputResult {
            bytes: bytes.len() as u64,
            batches,
        })
    }

    async fn hosts_connect(&self, p: api::HostConnect) -> Result<api::HostStatus, RpcError> {
        self.0.hosts.connect(p).await
    }

    async fn hosts_list(&self, _: api::Empty) -> Result<api::HostList, RpcError> {
        Ok(self.0.hosts.list().await)
    }

    async fn hosts_disconnect(&self, p: api::HostRef) -> Result<api::HostStatus, RpcError> {
        self.0.hosts.disconnect(&p.name).await
    }

    async fn hosts_reconnect(&self, p: api::HostRef) -> Result<api::HostStatus, RpcError> {
        self.0.hosts.reconnect(&p.name).await
    }

    async fn hosts_subscribe(&self, _: api::HostSubscribe) -> Result<api::Subscription, RpcError> {
        Err(RpcError::new(
            code::INVALID_REQUEST,
            "hosts.subscribe needs a streaming connection to the daemon",
        ))
    }

    async fn hosts_watch(&self, p: api::HostRef) -> Result<api::TopologyUpdate, RpcError> {
        Ok(self.0.hosts.watch(&p.name).await?.0)
    }

    async fn hosts_install_plan(
        &self,
        p: api::InstallPlanParams,
    ) -> Result<api::InstallPlan, RpcError> {
        let remote = self.0.hosts.remote_of(&p.name).await?;
        crate::install::plan(&p.name, &remote, p.artifacts.as_deref()).await
    }

    async fn hosts_install(&self, p: api::InstallParams) -> Result<api::InstallResult, RpcError> {
        let remote = self.0.hosts.remote_of(&p.name).await?;
        crate::log::info(format!("hosts: installing a server on `{}`", p.name));
        crate::install::install(&p.name, &remote, p.artifacts.as_deref(), &p.plan_id).await
    }

    async fn hosts_upgrade(&self, p: api::UpgradeParams) -> Result<api::UpgradeResult, RpcError> {
        self.0.hosts.upgrade(p).await
    }

    async fn apps_launch(&self, mut p: api::LaunchApp) -> Result<api::LaunchedApp, RpcError> {
        crate::arrivals::app_allowed(&p.app_id)?;
        let caller = crate::leases::caller();
        // An app an agent launches acts at the agent's level at most.
        if let Some(c) = caller.filter(|c| !c.owner && c.level != 0) {
            let g = p.grant.get_or_insert_with(api::Grant::default);
            if g.level == api::ActLevel::Unspecified as i32 {
                g.level = c.level;
            }
        }
        // And reaches the agent's hosts at most.
        if let Ok(Some((mine, _))) = crate::grants::narrow_caller()
            && mine.0.hosts.is_some()
        {
            let g = p.grant.get_or_insert_with(api::Grant::default);
            if g.hosts.is_none() {
                g.hosts = mine.0.hosts.clone();
            }
        }
        let (id, env, expires) = self.0.apps.prepare(&p).await?;
        let launched = async {
            let guard = self.0.endpoint().await?;
            let ep = guard
                .as_ref()
                .ok_or_else(|| unavailable("endpoint not connected".into()))?;
            let launch = tmux_backend::ops::Launch {
                argv: p.argv.clone(),
                cwd: p.cwd.clone(),
                env,
                background: false,
            };
            let name = p.name.clone().unwrap_or_else(|| p.app_id.clone());
            if let Some(into) = p.into {
                if p.split.is_some() {
                    return Err(RpcError::new(
                        code::INVALID_PARAMS,
                        "`into` and `split` are exclusive",
                    ));
                }
                let pane = domain::TmuxPaneId(into);
                return tmux_backend::ops::respawn_launch(&ep.conn, pane, &launch)
                    .await
                    .map(|()| pane)
                    .map_err(|e| {
                        RpcError::new(code::INVALID_PARAMS, tmux_backend::ops::failure_message(&e))
                    });
            }
            match p.split {
                Some(beside) => {
                    tmux_backend::ops::split_pane(
                        &ep.conn,
                        domain::TmuxPaneId(beside),
                        tmux_backend::ops::Split::Horizontal,
                        None,
                        &launch,
                    )
                    .await
                }
                None => {
                    tmux_backend::ops::new_window(
                        &ep.conn,
                        domain::TmuxSessionId(p.session),
                        Some(&name),
                        &launch,
                    )
                    .await
                }
            }
            .map_err(|e| {
                RpcError::new(code::INVALID_PARAMS, tmux_backend::ops::failure_message(&e))
            })
        }
        .await;
        match launched {
            Ok(pane) => {
                self.0.apps.launched(&id, pane.0).await;
                // The connection that launched it owns the pane.
                if let Some(c) = caller {
                    self.0.approvals.created(c.conn, pane.0);
                }
                crate::log::info(format!("apps: launched `{}` in pane %{}", p.app_id, pane.0));
                Ok(api::LaunchedApp {
                    launch_id: id,
                    pane: pane.0,
                    expires_unix_ms: expires,
                })
            }
            Err(e) => {
                self.0.apps.abandon(&id).await;
                Err(e)
            }
        }
    }

    async fn events_subscribe(
        &self,
        _: api::EventSubscribe,
    ) -> Result<api::EventSubscription, RpcError> {
        Err(RpcError::new(
            code::INVALID_REQUEST,
            "events.subscribe needs a streaming connection to the daemon",
        ))
    }

    async fn events_unsubscribe(&self, _: api::Unsubscribe) -> Result<api::Empty, RpcError> {
        Err(RpcError::new(
            code::INVALID_REQUEST,
            "events.unsubscribe needs a streaming connection to the daemon",
        ))
    }

    async fn messages_publish(&self, _: api::MessagePublish) -> Result<api::MessageSent, RpcError> {
        Err(for_a_connection("messages.publish"))
    }

    async fn messages_request(
        &self,
        _: api::MessageRequest,
    ) -> Result<api::MessageEnvelope, RpcError> {
        Err(for_a_connection("messages.request"))
    }

    async fn messages_reply(&self, _: api::MessageReply) -> Result<api::MessageSent, RpcError> {
        Err(for_a_connection("messages.reply"))
    }

    async fn messages_subscribe(
        &self,
        _: api::MessageSubscribe,
    ) -> Result<api::MessageSubscription, RpcError> {
        Err(for_a_connection("messages.subscribe"))
    }

    async fn messages_unsubscribe(&self, _: api::Unsubscribe) -> Result<api::Empty, RpcError> {
        Err(for_a_connection("messages.unsubscribe"))
    }

    async fn processes_list(&self, p: api::ProcessQuery) -> Result<api::ProcessList, RpcError> {
        // Pane programs, when tmux is connected; processes are listed
        // either way.
        let panes: Vec<procreg::Pane> = match self.0.endpoint().await {
            Ok(guard) => guard
                .as_ref()
                .map(|ep| {
                    workspace_host::topology(&ep.name, &ep.tracker)
                        .panes
                        .iter()
                        .filter_map(|pn| pn.pid.map(|pid| procreg::Pane { id: pn.id, pid }))
                        .collect()
                })
                .unwrap_or_default(),
            Err(_) => Vec::new(),
        };
        let taken = now_ms();
        let procs = tokio::task::spawn_blocking(procreg::snapshot)
            .await
            .map_err(|e| RpcError::new(code::INTERNAL, e.to_string()))?
            .map_err(|e| RpcError::new(code::UNAVAILABLE, e))?;
        let want_provider = p.provider.clone();
        let entries: Vec<procreg::Entry> = procreg::registry(&procs, &panes)
            .into_iter()
            .filter(|e| p.panes.is_empty() || e.pane.is_some_and(|(id, _)| p.panes.contains(&id)))
            .filter(|e| !p.runs_only || e.run.is_some())
            .filter(|e| {
                want_provider
                    .as_deref()
                    .is_none_or(|w| e.run.is_some_and(|r| r.0.name() == w))
            })
            .collect();
        // Working directories, for runs only (each costs a lookup).
        let run_pids: Vec<u32> = entries
            .iter()
            .filter(|e| e.run.is_some())
            .map(|e| e.proc.pid)
            .take(32)
            .collect();
        let cwds: std::collections::HashMap<u32, String> = tokio::task::spawn_blocking(move || {
            run_pids
                .into_iter()
                .filter_map(|pid| procreg::cwd(pid).map(|c| (pid, c)))
                .collect()
        })
        .await
        .unwrap_or_default();
        let cut = |s: &str| {
            let mut n = s.len().min(1024);
            while !s.is_char_boundary(n) {
                n -= 1;
            }
            s[..n].to_owned()
        };
        let processes = entries
            .into_iter()
            .map(|e| api::ProcessRecord {
                pid: e.proc.pid,
                started_unix_ms: e.proc.started_unix_s * 1000,
                ppid: e.proc.ppid,
                pgid: e.proc.pgid,
                tty: e.proc.tty.clone(),
                command: e.proc.command().to_owned(),
                args: cut(&e.proc.args),
                cwd: cwds.get(&e.proc.pid).cloned(),
                pane: e.pane.map(|(id, _)| id),
                pane_evidence: e.pane.map(|(_, ev)| {
                    match ev {
                        procreg::PaneEvidence::Ancestry => "ancestry",
                        procreg::PaneEvidence::Terminal => "terminal",
                    }
                    .to_owned()
                }),
                provider: e.run.map(|r| r.0.name().to_owned()),
                confidence: e.run.map(|r| {
                    match r.1 {
                        procreg::Confidence::High => "high",
                        procreg::Confidence::Medium => "medium",
                        procreg::Confidence::Low => "low",
                    }
                    .to_owned()
                }),
                evidence: e.run.map(|r| r.2.to_owned()),
                helper_of: e.helper_of,
                cpu_permille: e.proc.cpu_permille,
                rss_kib: e.proc.rss_kib,
            })
            .collect();
        Ok(api::ProcessList {
            processes,
            taken_unix_ms: taken,
        })
    }

    async fn agents_event(&self, e: api::AgentEvent) -> Result<api::Empty, RpcError> {
        if e.session_id.is_empty() || e.provider.is_empty() {
            return Err(RpcError::new(
                code::INVALID_PARAMS,
                "a report needs a provider and a session",
            ));
        }
        // What the report tells the user, if anything.
        let told = crate::notifications::of_hook(&e.event, e.detail.as_deref());
        let (provider, session, hook, message, detail) = (
            e.provider.clone(),
            e.session_id.clone(),
            e.hook_pid,
            e.message.clone(),
            e.detail.clone(),
        );
        let idle_prompt = e.event == "Notification" && detail.as_deref() == Some("idle_prompt");
        let pane = pane_of_process(&self.0, hook).await;
        if self.0.agents.report_from(e, pane).await {
            // At work again: what waited for the user no longer does.
            self.0.notes.answered(&provider, &session);
        }
        if let Some(kind) = told {
            use crate::notifications::kind as k;
            // A session that ended says how, in words; the rest say their
            // message.
            let text = match kind {
                k::ENDED => Some(crate::notifications::ended_text(detail.as_deref()).to_owned()),
                _ => message,
            };
            if idle_prompt {
                // "Waiting for your input" after a finished turn is that
                // turn's notification, said again.
                self.0
                    .notes
                    .waiting(&provider, &session, pane, text.as_deref());
            } else {
                self.0
                    .notes
                    .push(&provider, &session, pane, kind, text.as_deref());
            }
        }
        Ok(api::Empty {})
    }

    async fn agents_notifications(
        &self,
        p: api::AgentNotificationQuery,
    ) -> Result<api::AgentNotificationList, RpcError> {
        Ok(self.0.notes.list(p.after))
    }

    async fn agents_clear_notifications(
        &self,
        p: api::AgentNotificationClear,
    ) -> Result<api::Empty, RpcError> {
        self.0.notes.clear(p.through);
        Ok(api::Empty {})
    }

    async fn agents_runs(&self, p: api::AgentRunQuery) -> Result<api::AgentRunList, RpcError> {
        let mut out = api::AgentRunList::default();
        let here = self.processes_list(api::ProcessQuery::default()).await?;
        for mut run in runs_of(&here, None, p.provider.as_deref()) {
            // What its hooks say, when they report.
            if let Some(s) = self
                .0
                .agents
                .for_run(&run.provider, run.pid, run.started_unix_ms)
            {
                run.instrumentation = "hooks".into();
                run.state = s.state.into();
                run.session_id = Some(s.session_id);
                run.last_event_unix_ms = Some(s.last_unix_ms);
                if run.cwd.is_none() {
                    run.cwd = s.cwd;
                }
            }
            out.runs.push(run);
        }
        let hosts: Vec<String> = if p.hosts.iter().any(|h| h == "*") {
            self.0
                .hosts
                .list()
                .await
                .hosts
                .into_iter()
                .filter(|h| h.state == api::LinkState::Live as i32)
                .map(|h| h.name)
                .collect()
        } else {
            p.hosts.clone()
        };
        for name in hosts {
            // Only the hosts the caller's grant names (`*` is those of
            // them that are live).
            if !crate::grants::caller_asks(&name) {
                continue;
            }
            let call = self.0.hosts.call(api::HostCall {
                name: name.clone(),
                method: api::method::PROCESSES_LIST.into(),
                payload: prost::Message::encode_to_vec(&api::ProcessQuery::default()),
            });
            match tokio::time::timeout(std::time::Duration::from_secs(5), call).await {
                Ok(Ok(reply)) => {
                    match <api::ProcessList as prost::Message>::decode(reply.payload.as_slice()) {
                        Ok(list) => {
                            out.runs
                                .extend(runs_of(&list, Some(&name), p.provider.as_deref()))
                        }
                        Err(e) => out.notes.push(format!("host {name}: {e}")),
                    }
                }
                Ok(Err(e)) => out.notes.push(format!("host {name}: {}", e.message)),
                Err(_) => out.notes.push(format!("host {name}: no answer in time")),
            }
        }
        Ok(out)
    }

    async fn jobs_start(&self, p: api::JobStart) -> Result<api::JobRecord, RpcError> {
        let r = crate::jobs::start(&self.0, p).await?;
        if let Some(c) = crate::leases::caller() {
            self.0.approvals.created(c.conn, r.pane);
        }
        Ok(r)
    }

    async fn jobs_get(&self, p: api::JobRef) -> Result<api::JobRecord, RpcError> {
        crate::jobs::get(&p.id)
    }

    async fn jobs_list(&self, _: api::Empty) -> Result<api::JobList, RpcError> {
        Ok(crate::jobs::list())
    }

    async fn jobs_cancel(&self, p: api::JobRef) -> Result<api::JobRecord, RpcError> {
        crate::jobs::cancel(&p.id)
    }

    async fn jobs_artifacts(&self, p: api::JobRef) -> Result<api::JobArtifacts, RpcError> {
        crate::jobs::artifacts(&p.id)
    }

    async fn decorations_list(
        &self,
        p: api::DecorationQuery,
    ) -> Result<api::DecorationList, RpcError> {
        let host = self.mirror_host(None).await?;
        let id = domain::TmuxPaneId(p.pane);
        // Every line, from the top of history, to check each mark against.
        // A respawn or reflow (exactly when marks change) can rebuild the
        // mirror briefly: wait for it as taps.subscribe does.
        // A fresh mark whose line the mirror does not show yet waits for it
        // (the filter reads output a moment before the mirror applies it).
        let deadline = tokio::time::Instant::now()
            + std::time::Duration::from_secs(3).max(crate::decorations::SETTLE);
        let checked = loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if host.wait_live(&[id], remaining).await
                && let Some(r) = host.read(id, usize::MAX / 2).await
            {
                let r = r.map_err(|e| RpcError::new(code::UNAVAILABLE, e))?;
                let checked = self.0.decorations.check(
                    p.pane,
                    r.generation.0,
                    u32::from(r.cols),
                    &r.lines,
                    usize::from(r.rows),
                );
                if !checked.pending || tokio::time::Instant::now() >= deadline {
                    break checked;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                continue;
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(RpcError::new(
                    code::NOT_FOUND,
                    format!("pane %{} has no live mirror", p.pane),
                ));
            }
            // Live a moment ago but gone by the read: look again shortly.
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        };
        if checked.dropped {
            self.0.events.decorations_changed(p.pane);
        }
        let decorations = checked.listed;
        Ok(api::DecorationList {
            pane: p.pane,
            decorations,
        })
    }

    async fn filters_install(&self, p: api::FilterSpec) -> Result<api::FilterStatus, RpcError> {
        crate::filters::install(&self.0, p).await
    }

    async fn collect_create(
        &self,
        p: api::CollectorSpec,
    ) -> Result<api::CollectorStatus, RpcError> {
        crate::collectors::create(&self.0, p).await
    }

    async fn memory_recall(&self, p: api::MemoryRecall) -> Result<api::MemoryItems, RpcError> {
        self.0.memory.recall(p).await
    }

    async fn memory_remember(&self, p: api::MemoryRemember) -> Result<api::MemoryItem, RpcError> {
        self.0.memory.remember(p).await
    }

    async fn memory_list(&self, p: api::MemoryListQuery) -> Result<api::MemoryItems, RpcError> {
        self.0.memory.list(p).await
    }

    async fn memory_get(&self, p: api::MemoryRef) -> Result<api::MemoryItem, RpcError> {
        self.0.memory.get(p).await
    }

    async fn memory_update(&self, p: api::MemoryUpdate) -> Result<api::MemoryItem, RpcError> {
        self.0.memory.update(p).await
    }

    async fn memory_forget(&self, p: api::MemoryRef) -> Result<api::MemoryItem, RpcError> {
        self.0.memory.forget(p).await
    }

    async fn memory_import(
        &self,
        p: api::MemoryTransfer,
    ) -> Result<api::MemoryTransferred, RpcError> {
        self.0.memory.import(p).await
    }

    async fn memory_export(
        &self,
        p: api::MemoryTransfer,
    ) -> Result<api::MemoryTransferred, RpcError> {
        self.0.memory.export(p).await
    }

    async fn collect_list(&self, _: api::Empty) -> Result<api::CollectList, RpcError> {
        Ok(self.0.collectors.list())
    }

    async fn collect_query(&self, p: api::CollectQuery) -> Result<api::CollectResult, RpcError> {
        self.0.collectors.query(&p)
    }

    async fn collect_stop(&self, p: api::CollectRef) -> Result<api::CollectorStatus, RpcError> {
        crate::collectors::stop(&self.0, &p.name, p.delete).await
    }

    async fn apps_publish(&self, _: api::AppViewPublish) -> Result<api::Empty, RpcError> {
        Err(for_a_connection("apps.publish"))
    }

    async fn apps_view(&self, p: api::AppViewQuery) -> Result<api::AppView, RpcError> {
        self.0.apps.view(&p).await
    }

    async fn apps_publish_tree(&self, _: api::AppTreePublish) -> Result<api::Empty, RpcError> {
        Err(for_a_connection("apps.publish_tree"))
    }

    async fn apps_tree(&self, p: api::AppTreeQuery) -> Result<api::AppTree, RpcError> {
        self.0.apps.tree(&p).await
    }

    async fn apps_input(&self, p: api::AppInput) -> Result<api::Empty, RpcError> {
        self.0.apps.input(&p).map(|()| api::Empty {})
    }

    async fn apps_capture(&self, p: api::AppCapture) -> Result<api::AppCaptured, RpcError> {
        self.0.captures.capture(&p).await
    }

    async fn apps_capture_wait(
        &self,
        p: api::AppCaptureWait,
    ) -> Result<api::AppCaptureRequest, RpcError> {
        let conn = crate::leases::caller().ok_or_else(|| for_a_connection("apps.capture_wait"))?;
        self.0.captures.wait(conn.conn, &p).await
    }

    async fn apps_capture_done(&self, p: api::AppCaptureDone) -> Result<api::Empty, RpcError> {
        let conn = crate::leases::caller().ok_or_else(|| for_a_connection("apps.capture_done"))?;
        self.0.captures.done(conn.conn, &p).map(|()| api::Empty {})
    }

    async fn filters_list(&self, _: api::Empty) -> Result<api::FilterList, RpcError> {
        Ok(self.0.filters.list())
    }

    async fn filters_pause(&self, p: api::FilterRef) -> Result<api::FilterStatus, RpcError> {
        self.0.filters.pause(&p.name)
    }

    async fn filters_resume(&self, p: api::FilterRef) -> Result<api::FilterStatus, RpcError> {
        self.0.filters.resume(&p.name)
    }

    async fn filters_remove(&self, p: api::FilterRef) -> Result<api::FilterStatus, RpcError> {
        self.0.filters.remove(&p.name)
    }

    async fn terminal_query(&self, p: api::TerminalQuery) -> Result<api::QueryResult, RpcError> {
        // Hosts can be searched without a local tmux connection.
        let host = if p.panes.is_empty() && !p.hosts.is_empty() {
            self.mirror_host(None).await.ok()
        } else {
            Some(self.mirror_host(None).await?)
        };
        crate::query::query(&self.0, host, p).await
    }

    async fn taps_subscribe(&self, _: api::TapSubscribe) -> Result<api::TapSubscription, RpcError> {
        Err(for_a_connection("taps.subscribe"))
    }

    async fn taps_unsubscribe(&self, _: api::Unsubscribe) -> Result<api::Empty, RpcError> {
        Err(for_a_connection("taps.unsubscribe"))
    }

    async fn scripts_validate(&self, p: api::ScriptSource) -> Result<api::ScriptCheck, RpcError> {
        Ok(match script_runtime::check(&p.name, &p.source) {
            Ok(()) => api::ScriptCheck {
                ok: true,
                error: None,
            },
            Err(e) => api::ScriptCheck {
                ok: false,
                error: Some(e),
            },
        })
    }

    async fn scripts_load(&self, p: api::ScriptLoad) -> Result<api::ScriptStatus, RpcError> {
        crate::scripts::load(&self.0, p).await
    }

    async fn scripts_reload(&self, p: api::ScriptSource) -> Result<api::ScriptStatus, RpcError> {
        self.0.scripts.reload(p).await
    }

    async fn scripts_stop(&self, p: api::ScriptRef) -> Result<api::ScriptStatus, RpcError> {
        self.0.scripts.stop(&p.name).await
    }

    async fn scripts_list(&self, _: api::Empty) -> Result<api::ScriptList, RpcError> {
        Ok(self.0.scripts.list())
    }

    async fn env_held(&self, _: api::Empty) -> Result<api::EnvHeld, RpcError> {
        Ok(crate::arrivals::held())
    }

    async fn env_approve(&self, p: api::EnvApprove) -> Result<api::EnvHeld, RpcError> {
        crate::arrivals::approve(&self.0, p).await
    }

    async fn env_revoke(&self, p: api::EnvRef) -> Result<api::EnvHeld, RpcError> {
        crate::arrivals::revoke(&self.0, p).await
    }

    async fn env_status(&self, _: api::Empty) -> Result<api::EnvStatus, RpcError> {
        crate::env_api::status().await
    }

    async fn env_init(&self, _: api::Empty) -> Result<api::EnvStatus, RpcError> {
        crate::env_api::init(&self.0).await
    }

    async fn env_save(&self, p: api::EnvSaveRequest) -> Result<api::EnvSaved, RpcError> {
        crate::env_api::save(&self.0, p).await
    }

    async fn env_log(&self, p: api::EnvLogQuery) -> Result<api::EnvSaves, RpcError> {
        crate::env_api::log(p).await
    }

    async fn env_restore(&self, p: api::EnvRestore) -> Result<api::EnvRestored, RpcError> {
        crate::env_api::restore(&self.0, p).await
    }

    async fn scripts_source(&self, p: api::ScriptRef) -> Result<api::ScriptSource, RpcError> {
        self.0.scripts.source(&p.name)
    }

    async fn extensions_list(&self, _: api::Empty) -> Result<api::ExtensionList, RpcError> {
        Ok(self.0.extensions.list())
    }

    async fn extensions_restart(
        &self,
        p: api::ExtensionRef,
    ) -> Result<api::ExtensionStatus, RpcError> {
        self.0.extensions.restart(&p.name)
    }

    async fn leases_acquire(&self, p: api::LeaseAcquire) -> Result<api::Lease, RpcError> {
        let caller = crate::leases::caller().ok_or_else(|| {
            RpcError::new(code::INVALID_REQUEST, "a lease is held by a connection")
        })?;
        {
            let guard = self.0.endpoint().await?;
            let ep = guard
                .as_ref()
                .ok_or_else(|| unavailable("endpoint not connected".into()))?;
            if !ep
                .tracker
                .inventory()
                .panes
                .contains_key(&domain::TmuxPaneId(p.pane))
            {
                return Err(RpcError::new(
                    code::NOT_FOUND,
                    format!("pane %{} does not exist", p.pane),
                ));
            }
        }
        self.0.leases.acquire(p.pane, caller.conn, p.ttl_ms)
    }

    async fn leases_release(&self, p: api::LeaseRef) -> Result<api::Empty, RpcError> {
        let caller = crate::leases::caller().ok_or_else(|| {
            RpcError::new(code::INVALID_REQUEST, "a lease is held by a connection")
        })?;
        self.0.leases.release(&p.id, caller.conn)?;
        Ok(api::Empty::default())
    }

    async fn apps_call(&self, _: api::AppCall) -> Result<api::AppCallResult, RpcError> {
        Err(for_a_connection("apps.call"))
    }

    async fn grants_narrow(&self, _: api::Grant) -> Result<api::Grant, RpcError> {
        Err(for_a_connection("grants.narrow"))
    }

    async fn apps_register(&self, _: api::RegisterApp) -> Result<api::Registration, RpcError> {
        Err(RpcError::new(
            code::INVALID_REQUEST,
            "apps.register is answered for a connection",
        ))
    }

    async fn grants_call(&self, _: api::GrantedCall) -> Result<api::HostReply, RpcError> {
        Err(for_a_connection("grants.call"))
    }

    async fn grants_current(&self, _: api::Empty) -> Result<api::Grant, RpcError> {
        Err(RpcError::new(
            code::INVALID_REQUEST,
            "grants.current is answered for a connection",
        ))
    }

    async fn hosts_call(&self, p: api::HostCall) -> Result<api::HostReply, RpcError> {
        // The owner's call runs with this daemon's authority on the host.
        // Any other is checked there against the caller's grant.
        match crate::grants::narrow_caller()? {
            None => self.0.hosts.call(p).await,
            Some((grant, conn)) => {
                let forwarded = api::Request::HostsCall(p.clone());
                grant.check_owning(api::method::HOSTS_CALL, &forwarded, |_| false)?;
                self.0
                    .hosts
                    .call_granted(p, crate::grants::for_host(&grant.0), conn)
                    .await
            }
        }
    }

    async fn hosts_forward(&self, p: api::HostForward) -> Result<api::HostForwarded, RpcError> {
        let caller = crate::leases::caller().ok_or_else(|| for_a_connection("hosts.forward"))?;
        self.0.hosts.forward(p, caller.conn).await
    }

    async fn hosts_proxy(&self, p: api::HostProxy) -> Result<api::HostProxied, RpcError> {
        let caller = crate::leases::caller().ok_or_else(|| for_a_connection("hosts.proxy"))?;
        self.0.hosts.proxy(p, caller.conn).await
    }

    async fn hosts_unforward(&self, p: api::HostForwardRef) -> Result<api::Empty, RpcError> {
        let caller = crate::leases::caller().ok_or_else(|| for_a_connection("hosts.unforward"))?;
        self.0
            .hosts
            .forwards
            .release(p.forward, caller.conn)
            .await?;
        Ok(api::Empty {})
    }

    async fn forward_open(&self, _: api::ForwardOpen) -> Result<api::ForwardStream, RpcError> {
        Err(for_a_connection("forward.open"))
    }

    async fn forward_write(&self, _: api::ForwardData) -> Result<api::Empty, RpcError> {
        Err(for_a_connection("forward.write"))
    }

    async fn forward_ack(&self, _: api::ForwardAck) -> Result<api::Empty, RpcError> {
        Err(for_a_connection("forward.ack"))
    }

    async fn forward_close(&self, _: api::ForwardStream) -> Result<api::Empty, RpcError> {
        Err(for_a_connection("forward.close"))
    }

    async fn actions_get(&self, p: api::ActionQuery) -> Result<api::ActionRecord, RpcError> {
        self.0.actions.lock().await.get(&p.id)
    }

    async fn actions_list(&self, p: api::ActionListParams) -> Result<api::ActionList, RpcError> {
        let limit = p.limit.unwrap_or(50).clamp(1, 1000) as usize;
        Ok(api::ActionList {
            actions: self.0.actions.lock().await.list(limit),
        })
    }

    async fn terminal_list(&self, p: api::TopologyParams) -> Result<api::TerminalList, RpcError> {
        let host = self.mirror_host(p.endpoint.as_deref()).await.ok();
        crate::tools::list(&self.0, host).await
    }

    async fn terminal_watch(&self, p: api::TerminalWatch) -> Result<api::WatchResult, RpcError> {
        let host = self.mirror_host(None).await?;
        crate::tools::watch(&self.0, host, p).await
    }

    async fn terminal_run(&self, p: api::TerminalRun) -> Result<api::RunResult, RpcError> {
        let host = self.mirror_host(None).await?;
        crate::tools::run(&self.0, host, p).await
    }

    async fn approvals_list(&self, _: api::Empty) -> Result<api::ApprovalList, RpcError> {
        Ok(self.0.approvals.list())
    }

    async fn approvals_answer(&self, p: api::ApprovalAnswer) -> Result<api::Approval, RpcError> {
        let decision = api::ApprovalDecision::try_from(p.decision)
            .unwrap_or(api::ApprovalDecision::Unspecified);
        self.0.approvals.answer(&self.0, &p.id, decision)
    }

    async fn drawer_toggle(&self, _: api::DrawerRequest) -> Result<api::DrawerStatus, RpcError> {
        Err(crate::harness::drawer_retired())
    }

    async fn drawer_status(&self, _: api::DrawerRequest) -> Result<api::DrawerStatus, RpcError> {
        Err(crate::harness::drawer_retired())
    }

    async fn agents_open(&self, p: api::AgentOpen) -> Result<api::AgentOpened, RpcError> {
        self.check_endpoint(p.endpoint.as_deref())?;
        crate::harness::open(&self.0, p).await
    }

    async fn system_usage(&self, p: api::SystemUsageRequest) -> Result<api::SystemUsage, RpcError> {
        self.0.usage.get(p).await
    }

    async fn pins_list(&self, p: api::PinsRequest) -> Result<api::PinList, RpcError> {
        self.check_endpoint(p.endpoint.as_deref())?;
        crate::pins::list(&self.0).await
    }

    async fn pins_show(&self, p: api::PinsRequest) -> Result<api::PinChange, RpcError> {
        self.check_endpoint(p.endpoint.as_deref())?;
        crate::pins::change(&self.0, p, true).await
    }

    async fn pins_hide(&self, p: api::PinsRequest) -> Result<api::PinChange, RpcError> {
        self.check_endpoint(p.endpoint.as_deref())?;
        crate::pins::change(&self.0, p, false).await
    }

    async fn apps_start(&self, p: api::StartApp) -> Result<api::AppInstance, RpcError> {
        crate::arrivals::app_allowed(&p.app_id)?;
        self.0.instances.start(&self.0, p)
    }

    async fn apps_instances(&self, _: api::Empty) -> Result<api::AppInstances, RpcError> {
        Ok(self.0.instances.list(&self.0))
    }

    async fn apps_open_view(&self, p: api::AppViewOpen) -> Result<api::AppViewOpened, RpcError> {
        self.0.instances.open_view(&self.0, p).await
    }

    async fn apps_open_window(
        &self,
        p: api::OpenWindowApp,
    ) -> Result<api::AppWindowOpened, RpcError> {
        crate::arrivals::app_allowed(&p.app_id)?;
        self.0.instances.open_window(&self.0, p).await
    }

    async fn apps_restart(&self, p: api::AppRestart) -> Result<api::AppRestarted, RpcError> {
        Ok(api::AppRestarted {
            instances: self.0.instances.restart_app(&p.app_id),
        })
    }

    async fn apps_stop(&self, p: api::AppInstanceRef) -> Result<api::Empty, RpcError> {
        self.0.instances.stop(&self.0, &p.instance)?;
        // What showed it is closed with it: a view pane of a stopped
        // instance draws nothing.
        if !crate::pins::close_views(&self.0, &p.instance).await?
            && let Some(ep) = self.0.endpoint.lock().await.as_ref()
        {
            publish_topology(&self.0, ep);
        }
        Ok(api::Empty {})
    }

    async fn web_open(&self, p: api::WebOpen) -> Result<api::WebOpened, RpcError> {
        self.check_endpoint(p.endpoint.as_deref())?;
        let opened = crate::web::open(&self.0, p).await?;
        // An agent owns the pane it opened.
        if let Some(c) = crate::leases::caller() {
            self.0.approvals.created(c.conn, opened.pane);
        }
        Ok(opened)
    }

    async fn web_navigate(&self, p: api::WebNavigate) -> Result<api::Empty, RpcError> {
        self.check_endpoint(p.endpoint.as_deref())?;
        crate::web::navigate(&self.0, p).await
    }

    async fn web_component(&self, p: api::WebComponentState) -> Result<api::Empty, RpcError> {
        let conn = crate::leases::caller().ok_or_else(|| for_a_connection("web.component"))?;
        self.0
            .captures
            .report_web(conn.conn, p)
            .map(|()| api::Empty {})
    }

    async fn web_state(&self, p: api::WebState) -> Result<api::Empty, RpcError> {
        self.check_endpoint(p.endpoint.as_deref())?;
        crate::web::state(&self.0, p).await
    }

    async fn web_read(&self, p: api::WebRead) -> Result<api::WebPage, RpcError> {
        let (pane, wait) = (p.pane, p.wait_ms);
        match self
            .0
            .captures
            .web(pane, &api::Request::WebRead(p), wait)
            .await?
        {
            api::Response::WebRead(r) => Ok(r),
            _ => Err(unexpected()),
        }
    }

    async fn web_usage(&self, p: api::WebUsage) -> Result<api::WebPageUsage, RpcError> {
        let (pane, wait) = (p.pane, p.wait_ms);
        match self
            .0
            .captures
            .web(pane, &api::Request::WebUsage(p), wait)
            .await?
        {
            api::Response::WebUsage(r) => Ok(r),
            _ => Err(unexpected()),
        }
    }

    async fn web_screenshot(&self, p: api::WebScreenshot) -> Result<api::AppCaptured, RpcError> {
        let (pane, wait) = (p.pane, p.wait_ms);
        match self
            .0
            .captures
            .web(pane, &api::Request::WebScreenshot(p), wait)
            .await?
        {
            api::Response::WebScreenshot(r) => Ok(r),
            _ => Err(unexpected()),
        }
    }

    async fn web_click(&self, p: api::WebClick) -> Result<api::Empty, RpcError> {
        let (pane, wait) = (p.pane, p.wait_ms);
        self.0
            .captures
            .web(pane, &api::Request::WebClick(p), wait)
            .await
            .map(|_| api::Empty {})
    }

    async fn web_type(&self, p: api::WebType) -> Result<api::Empty, RpcError> {
        let (pane, wait) = (p.pane, p.wait_ms);
        self.0
            .captures
            .web(pane, &api::Request::WebType(p), wait)
            .await
            .map(|_| api::Empty {})
    }

    async fn agent_sessions_create(
        &self,
        _: api::AgentSessionCreate,
    ) -> Result<api::AgentSession, RpcError> {
        Err(for_a_connection("agent.sessions.create"))
    }

    async fn agent_sessions_send(
        &self,
        _: api::AgentSessionSend,
    ) -> Result<api::AgentSession, RpcError> {
        Err(for_a_connection("agent.sessions.send"))
    }

    async fn agent_sessions_events(
        &self,
        _: api::AgentSessionEventsQuery,
    ) -> Result<api::AgentSessionEvents, RpcError> {
        Err(for_a_connection("agent.sessions.events"))
    }

    async fn agent_sessions_cancel(
        &self,
        _: api::AgentSessionRef,
    ) -> Result<api::AgentSession, RpcError> {
        Err(for_a_connection("agent.sessions.cancel"))
    }

    async fn agent_sessions_approve(
        &self,
        _: api::AgentSessionAnswer,
    ) -> Result<api::AgentSession, RpcError> {
        Err(for_a_connection("agent.sessions.approve"))
    }

    async fn agent_sessions_deny(
        &self,
        _: api::AgentSessionAnswer,
    ) -> Result<api::AgentSession, RpcError> {
        Err(for_a_connection("agent.sessions.deny"))
    }

    async fn agent_sessions_list(&self, _: api::Empty) -> Result<api::AgentSessionList, RpcError> {
        Err(for_a_connection("agent.sessions.list"))
    }

    async fn agent_sessions_resume(
        &self,
        _: api::AgentSessionRef,
    ) -> Result<api::AgentSession, RpcError> {
        Err(for_a_connection("agent.sessions.resume"))
    }

    async fn agent_sessions_close(
        &self,
        _: api::AgentSessionRef,
    ) -> Result<api::AgentSession, RpcError> {
        Err(for_a_connection("agent.sessions.close"))
    }
}

impl DaemonService {
    /// The mirrors of the endpoint, connecting it first if needed.
    /// The daemon's diagnostics: what `perf` collected, and the mirror
    /// queues now. Never connects to tmux.
    async fn diagnostics(&self) -> api::Diagnostics {
        let snap = perf::snapshot();
        let n = |v: usize| u32::try_from(v).unwrap_or(u32::MAX);
        let parse_ns = snap.stage(perf::Stage::Parse).map_or(0, |s| s.total_ns);
        let parsed = snap.counter(perf::Counter::ParsedBytes);
        let mut d = api::Diagnostics {
            enabled: snap.enabled,
            collecting_ms: snap.collecting.as_millis() as u64,
            stages: snap
                .stages
                .iter()
                // The replica's stages are timed in the client.
                .filter(|s| !matches!(s.stage, perf::Stage::ReplicaParse | perf::Stage::Frame))
                .map(|s| api::StageTiming {
                    stage: s.stage.name().into(),
                    count: s.count,
                    total_ns: s.total_ns,
                    p50_ns: s.p50_ns,
                    p95_ns: s.p95_ns,
                    p99_ns: s.p99_ns,
                    max_ns: s.max_ns,
                })
                .collect(),
            tmux_bytes: snap.counter(perf::Counter::TmuxBytes),
            parsed_bytes: parsed,
            parser_bytes_per_second: if parse_ns == 0 {
                0
            } else {
                (u128::from(parsed) * 1_000_000_000 / u128::from(parse_ns)) as u64
            },
            records: snap.counter(perf::Counter::Records),
            transferred_bytes: snap.counter(perf::Counter::TransferredBytes),
            transferred_batches: snap.counter(perf::Counter::TransferredBatches),
            checkpoints: snap.counter(perf::Counter::Checkpoints),
            checkpoint_bytes: snap.counter(perf::Counter::CheckpointBytes),
            replays: snap.counter(perf::Counter::Replays),
            lagged_subscribers: snap.counter(perf::Counter::Lagged),
            reattaches: snap.counter(perf::Counter::Reattaches),
            cold_dropped_bytes: snap.counter(perf::Counter::ColdDroppedBytes),
            ..api::Diagnostics::default()
        };
        let host = self.0.mirrors.read().await.clone();
        if let Some(host) = host {
            let q = host.queues().await;
            d.event_queue = n(q.router.events);
            d.backlog_panes = n(q.router.backlog_panes);
            d.backlog_bytes = q.router.backlog_bytes as u64;
            d.attaching = n(q.router.attaching);
            d.attach_queue = n(q.router.attach_queue);
            d.worker_queues = q.workers.into_iter().map(n).collect();
            d.worker_queue_capacity = n(q.worker_capacity);
            d.subscribers = n(q.subscribers);
            d.subscriber_queue_max = n(q.subscriber_max);
            d.subscriber_queue_capacity = n(q.subscriber_capacity);
        }
        d.views = crate::feeds::views();
        d
    }

    pub async fn mirror_host(
        &self,
        endpoint: Option<&str>,
    ) -> Result<mirror::MirrorHost, RpcError> {
        self.check_endpoint(endpoint)?;
        drop(self.0.endpoint().await?);
        self.0
            .mirrors
            .read()
            .await
            .clone()
            .ok_or_else(|| unavailable("no mirrors yet".into()))
    }

    /// The endpoint's control connection, connecting it first if needed.
    async fn tmux_conn(
        &self,
        endpoint: Option<&str>,
    ) -> Result<tmux_backend::Connection, RpcError> {
        self.check_endpoint(endpoint)?;
        let guard = self.0.endpoint().await?;
        guard
            .as_ref()
            .map(|ep| ep.conn.clone())
            .ok_or_else(|| unavailable("endpoint not connected".into()))
    }

    fn check_endpoint(&self, name: Option<&str>) -> Result<(), RpcError> {
        match name {
            Some(n) if n != self.0.endpoint_config.name => Err(RpcError::new(
                code::NOT_FOUND,
                format!(
                    "no endpoint `{n}`; this daemon drives `{}`",
                    self.0.endpoint_config.name
                ),
            )),
            _ => Ok(()),
        }
    }
}

pub fn started_now() -> (Instant, u64) {
    (Instant::now(), now_ms())
}

#[cfg(test)]
mod tests {
    use super::attach_session;

    #[test]
    fn the_daemon_attaches_where_the_user_works() {
        // Dreamer's own session never wins while another exists, even
        // attached and sorting first.
        let rows = "$1 1 900 _dreamer_drawers\n$0 0 100 main\n";
        assert_eq!(attach_session(rows).as_deref(), Some("$0"));
        // Alone, it is still better than no session.
        assert_eq!(
            attach_session("$1 0 900 _dreamer_drawers\n").as_deref(),
            Some("$1")
        );
        // A session a client is attached to, then the most recent, then
        // the lowest id.
        let rows = "$0 0 500 main\n$2 1 100 work in progress\n$3 0 900 logs\n";
        assert_eq!(attach_session(rows).as_deref(), Some("$2"));
        let rows = "$0 0 500 main\n$3 0 900 logs\n";
        assert_eq!(attach_session(rows).as_deref(), Some("$3"));
        let rows = "$4 0 500 b\n$3 0 500 a\n";
        assert_eq!(attach_session(rows).as_deref(), Some("$3"));
        assert_eq!(attach_session(""), None);
    }
}
