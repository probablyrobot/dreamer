//! The workspace window: one tmux session, a narrow
//! tab strip of its windows, and the active window's panes, each drawn at
//! its tmux cell rectangle. tmux is authoritative for geometry; the view
//! follows `tmux.watch` and never assumes an action's result.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use gpui::{
    Context, Entity, FocusHandle, MouseButton, MouseDownEvent, Render, Window, div, font,
    prelude::*, px,
};
use replica::feed::Feed;
use replica::topology::TopologyFeed;
use terminal_render::cell_metrics;
use workspace_config::desktop_state::{DesktopState, DesktopStore};

use crate::theme::c;
use crate::{Shell, Smoke, load_frame, term_font};

/// The place strip's height, kept low so the terminals have the window.
/// On macOS it is the title bar too, at a title bar's height: the
/// window's buttons sit at its left, vertically centred.
const TAB_STRIP: f32 = if cfg!(target_os = "macos") {
    28.0
} else {
    26.0
};
/// Height of the window strip at the bottom: the session's tmux windows
/// and the status.
const WINDOW_STRIP: f32 = 22.0;
/// Room for the macOS window buttons at the strip's left.
const TITLE_BUTTONS: f32 = if cfg!(target_os = "macos") { 78.0 } else { 0.0 };
/// How far in from a window's edge a press resizes it, when the window has
/// no system frame (Linux, `window.decorations: none`).
const RESIZE_EDGE: f32 = 5.0;
/// Space between the window's sides and the panes: just enough that text
/// does not touch the window frame.
const PANE_INSET: f32 = 2.0;
/// Space inside a pane above its first row and below its last, so text
/// keeps clear of the pane's frame and of the strips. It is part of the
/// pane: the focus frame is drawn around it.
const PANE_PAD_ROWS: f32 = 6.0;
/// Command palette rows shown at once; the list scrolls with the selection.
const PALETTE_ROWS: usize = 12;
/// The command palette's width, centred under the tab strip.
const PALETTE_WIDTH: f32 = 460.0;

/// A visible pane: a terminal view with the feed that keeps it current;
/// for a pane whose program is a registered app host, the app drawn
/// natively from the model its host publishes; or, for a web pane, the
/// page Chromium draws over it.
#[derive(Clone)]
enum PaneView {
    Terminal(Entity<Shell>),
    App {
        view: Entity<crate::panel::AppPanel>,
        instance: String,
        /// For a view pane, the instance's view it shows.
        shows: Option<String>,
    },
    Web {
        view: Entity<crate::web::WebPane>,
        url: String,
    },
}

impl PaneView {
    fn shell(&self) -> Option<&Entity<Shell>> {
        match self {
            PaneView::Terminal(s) => Some(s),
            PaneView::App { .. } | PaneView::Web { .. } => None,
        }
    }

    fn focus(&self, cx: &gpui::App) -> FocusHandle {
        match self {
            PaneView::Terminal(s) => s.read(cx).focus.clone(),
            PaneView::App { view, .. } => view.read(cx).keys_to(cx),
            PaneView::Web { view, .. } => view.read(cx).focus.clone(),
        }
    }

    fn element(&self) -> gpui::AnyView {
        match self {
            PaneView::Terminal(s) => s.clone().into(),
            PaneView::App { view, .. } => view.clone().into(),
            PaneView::Web { view, .. } => view.clone().into(),
        }
    }

    /// The app instance drawn, and the view of it for a view pane; `None`
    /// for a terminal.
    fn app(&self) -> Option<(&str, Option<&str>)> {
        match self {
            PaneView::Terminal(_) | PaneView::Web { .. } => None,
            PaneView::App {
                instance, shows, ..
            } => Some((instance, shows.as_deref())),
        }
    }

    /// The web page drawn; `None` for a terminal or an app.
    fn web(&self) -> Option<&str> {
        match self {
            PaneView::Web { url, .. } => Some(url),
            PaneView::Terminal(_) | PaneView::App { .. } => None,
        }
    }

    fn web_pane(&self) -> Option<&Entity<crate::web::WebPane>> {
        match self {
            PaneView::Web { view, .. } => Some(view),
            PaneView::Terminal(_) | PaneView::App { .. } => None,
        }
    }

    /// tmux's question for a key typed in this pane, as it reads now:
    /// the pane holds it and answers it with the keys that follow, and
    /// the window shows it ([`Workspace::question`]).
    fn question(&self, cx: &gpui::App) -> Option<String> {
        let of_page = |p: &Entity<crate::web::WebPane>| {
            p.read(cx).ask.as_ref().map(crate::prefix::Ask::shown)
        };
        match self {
            PaneView::Terminal(s) => s.read(cx).ask.as_ref().map(crate::prefix::Ask::shown),
            PaneView::Web { view, .. } => of_page(view),
            PaneView::App { view, .. } => {
                let panel = view.read(cx);
                panel
                    .ask
                    .as_ref()
                    .map(crate::prefix::Ask::shown)
                    .or_else(|| panel.pages().iter().find_map(of_page))
            }
        }
    }

    /// What tmux said about a key typed in this pane, while it shows.
    fn said(&self, cx: &gpui::App) -> Option<String> {
        let of_page = |p: &Entity<crate::web::WebPane>| p.read(cx).said.clone();
        match self {
            PaneView::Terminal(s) => s.read(cx).said.clone(),
            PaneView::Web { view, .. } => of_page(view),
            PaneView::App { view, .. } => {
                let panel = view.read(cx);
                panel
                    .notice
                    .clone()
                    .or_else(|| panel.pages().iter().find_map(of_page))
            }
        }
    }

    /// Close tmux's question in this pane unanswered, as Escape does.
    fn drop_question(&self, cx: &mut gpui::App) {
        let close = |p: &Entity<crate::web::WebPane>, cx: &mut gpui::App| {
            p.update(cx, |p, cx| {
                if p.ask.take().is_some() {
                    cx.notify();
                }
            });
        };
        match self {
            PaneView::Terminal(s) => s.update(cx, |s, cx| {
                if s.ask.take().is_some() {
                    cx.notify();
                }
            }),
            PaneView::Web { view, .. } => close(view, cx),
            PaneView::App { view, .. } => {
                let pages = view.update(cx, |p, cx| {
                    if p.ask.take().is_some() {
                        cx.notify();
                    }
                    p.pages()
                });
                for page in &pages {
                    close(page, cx);
                }
            }
        }
    }

    /// Every page drawn: a web pane's, or an app pane's `web` nodes'.
    fn pages(&self, cx: &gpui::App) -> Vec<Entity<crate::web::WebPane>> {
        match self {
            PaneView::Web { view, .. } => vec![view.clone()],
            PaneView::App { view, .. } => view.read(cx).pages(),
            PaneView::Terminal(_) => Vec::new(),
        }
    }
}

/// Add `pin` to `pinned:` in `dreamer.yaml`, and save the environment
/// (`env.autosave`). Runs off the UI thread; a failure is logged.
fn pin_to_settings(pin: &workspace_config::edit::NewPin) {
    let Some(path) = workspace_config::settings_path() else {
        return;
    };
    if let Err(e) = workspace_config::edit::add_pin(&path, pin) {
        eprintln!("dreamer: not pinned: {e}");
        return;
    }
    let what = match pin {
        workspace_config::edit::NewPin::App(name) => format!("Pin app {name}"),
        workspace_config::edit::NewPin::Run(cmd) => format!("Pin {cmd}"),
    };
    if let Some(dir) = workspace_config::config_dir()
        && let Err(e) = environment::Environment::new(&dir).autosave(&["dreamer.yaml"], &what)
    {
        eprintln!("dreamer: the environment was not saved: {e}");
    }
}

/// Show (`pins.show`) or hide (`pins.hide`) pin `name` in tmux window
/// `window`, on a thread of its own; a failure is logged.
fn change_pin(socket: PathBuf, name: String, window: u32, show: bool) {
    std::thread::spawn(move || {
        let Ok(rt) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            return;
        };
        rt.block_on(async {
            let c = match client::Client::connect(&socket, "desktop-pins").await {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("dreamer: pins: {e}");
                    return;
                }
            };
            let req = api::PinsRequest {
                name: Some(name),
                window: Some(window),
                ..api::PinsRequest::default()
            };
            let r = if show {
                api::Request::PinsShow(req)
            } else {
                api::Request::PinsHide(req)
            };
            if let Err(e) = c.call(r).await {
                eprintln!("dreamer: pins: {e}");
            }
        });
    });
}

/// The app a pane's view draws instead of its terminal: the registered app
/// whose host is the pane's program, or for a view pane the instance and
/// the view it shows. The same on this machine and on a host, whose
/// daemon serves `apps.view` and `apps.tree` through the local one.
/// `None` draws the terminal.
fn app_drawn<'a>(p: &'a api::Pane, _via: &replica::Via) -> Option<(&'a str, Option<&'a str>)> {
    p.app
        .as_ref()
        .map(|a| (a.instance.as_str(), a.view_pane.then_some(a.view.as_str())))
}

/// The web page a pane's view draws instead of its terminal: its
/// placeholder's page. Pages run on this machine: in a host's session, a
/// page on the host's loopback is reached through a forward
/// ([`forwarded`]), and a `file:` page (the host's file, not one here) is
/// not drawn. Nor is an address of the host's that would reach this
/// machine's own loopback when loaded here, by a spelling the forward
/// does not take or one that cannot be read for sure. `None` draws the
/// terminal, which shows the placeholder's text.
fn web_drawn<'a>(p: &'a api::Pane, via: &replica::Via) -> Option<&'a str> {
    use workspace_config::browser::{loads_here_for_a_host, loopback_port};
    let url = p.web.as_deref()?;
    let file = url
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("file:"));
    let drawn = *via == replica::Via::Local
        || (!file && (loopback_port(url).is_some() || loads_here_for_a_host(url)));
    drawn.then_some(url)
}

/// The host and port a page in a host's session is forwarded from: a page
/// on that host's loopback. `None` for a local pane, for any other page,
/// and on a host whose pages all load through it (`through`): there a
/// page keeps its address, whatever port it moves to.
fn forwarded(url: &str, via: &replica::Via, through: bool) -> Option<(String, u16)> {
    let host = via.host().filter(|_| !through)?;
    let port = workspace_config::browser::loopback_port(url)?;
    Some((host.to_owned(), port))
}

/// How the refusal of a destination whose name does not resolve starts.
const UNRESOLVED: &str = "SSH cannot find this destination:";

/// Why SSH cannot find `destination`, when its name does not resolve
/// (asked of the user's own `ssh`, which reads their configuration, with
/// no questions and a short wait). `None` for anything else: a host that
/// is there but wants a host key or a passphrase is settled by the
/// visible first connection, and one that is only away is still a host.
fn unresolved_destination(destination: &str) -> Option<String> {
    let ssh = std::env::var("DREAMER_SSH").unwrap_or_else(|_| "ssh".into());
    let argv = client::ssh::probe_command(&ssh, destination).ok()?;
    let out = std::process::Command::new(&argv[0])
        .args(&argv[1..])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .output()
        .ok()?;
    client::ssh::unresolved(&String::from_utf8_lossy(&out.stderr))
}

/// The place after (or before) `now` among this machine and `hosts`, in
/// that order and around at the ends; `None` when there is nowhere else.
/// A host no longer listed steps as this machine does, and with no host
/// listed at all it steps back to this machine.
fn place_after(now: &replica::Via, hosts: &[String], next: bool) -> Option<replica::Via> {
    if hosts.is_empty() {
        return (*now != replica::Via::Local).then_some(replica::Via::Local);
    }
    let count = hosts.len() + 1;
    let at = now
        .host()
        .and_then(|h| hosts.iter().position(|n| n == h))
        .map_or(0, |i| i + 1);
    let to = if next {
        (at + 1) % count
    } else {
        (at + count - 1) % count
    };
    let via = match to {
        0 => replica::Via::Local,
        i => replica::Via::Host(hosts[i - 1].clone()),
    };
    (via != *now).then_some(via)
}

pub(crate) struct Workspace {
    /// The daemon's tmux options, for the fallback attach command.
    daemon_args: Vec<String>,
    /// The one-time line saying the user's tmux sessions are on their
    /// default server (ADR 0015): `None` until checked.
    tmux_hint: Option<bool>,
    /// The local daemon's tmux, or a host through its coordinator.
    pub(crate) via: replica::Via,
    /// The local daemon's remote hosts, for the place strip and sidebar.
    hosts: Option<Arc<replica::hosts::HostsFeed>>,
    topology: Arc<TopologyFeed>,
    socket: PathBuf,
    /// The latest topology, and the session this window shows.
    current: Option<api::Topology>,
    session: Option<u32>,
    panes: HashMap<u32, PaneView>,
    /// Views of panes shown lately and hidden now (another tab, or zoomed
    /// away), still following their feeds: the Warm client tier of spec
    /// 16.6. Showing one again paints its last frame at once instead of
    /// waiting for a new checkpoint. At most `HIDDEN_VIEWS`, the oldest
    /// hidden going first.
    hidden: HashMap<u32, (PaneView, std::time::Instant)>,
    /// The panes of the topology before this one; `None` until the first.
    /// A page whose pane is new and is not shown (opened by an agent or
    /// an app in a tab of its own) is loaded where it is; the pages that
    /// were there when this window opened load when they are first shown.
    known: Option<HashSet<u32>>,
    /// A tab clicked here and not yet confirmed by tmux: shown at once (its
    /// panes' last frames, when hidden views have them), until the
    /// topology reports it active or `SELECT_GRACE` passes. tmux stays
    /// authoritative: whatever it reports then is what the window shows.
    selecting: Option<(u32, std::time::Instant)>,
    /// The last line tmux showed over a pane of this window, in its view
    /// mode, which has ended (typing leaves it): said in the status strip
    /// for [`TMUX_SAID`], because tmux discards it with the mode.
    tmux_said: Option<(String, std::time::Instant)>,
    /// The pane keyboard input goes to (local; tmux is told on a click).
    focused: Option<u32>,
    /// Panes by when they had the focus, newest first: of several panes
    /// on one side, the pane last focused is the one beside.
    recent: Vec<u32>,
    /// tmux's active pane of the shown window as last seen: when tmux
    /// selects another (`select-pane` from any client, or the prefix and
    /// an arrow), focus follows it here.
    tmux_active: Option<u32>,
    pub(crate) focus: FocusHandle,
    title: String,
    /// The pane area in cells as last painted, the size last requested for
    /// a tmux window, and whether a (debounced) request is pending.
    area: Option<(u32, u32)>,
    requested: Option<(u32, u32, u32)>,
    size_pending: bool,
    /// Counts the size requests followed up ([`Workspace::check_size`]):
    /// only the latest is.
    size_checks: u64,
    /// Whether the latest is still being followed up. Not once tmux has
    /// shown the size or another view turned out to own it; from then on
    /// a topology that shows another size starts it again
    /// ([`Workspace::regain_size`]).
    size_followed: bool,
    /// How often tmux lost a size it had shown, for the waits.
    size_losses: SizeLosses,
    /// When a person last turned to this window or pressed a key or a
    /// button in it: the view in use takes a tmux window's size over from
    /// another desktop showing it.
    used: Option<std::time::Instant>,
    /// Where the pane area was painted and its cell size, for turning
    /// pointer positions into cells; and a divider drag in progress.
    origin: Option<gpui::Point<gpui::Pixels>>,
    cell: Option<(gpui::Pixels, gpui::Pixels)>,
    drag: Option<Drag>,
    /// Resize actions sent for divider drags (smoke evidence).
    pub(crate) resizes_sent: u32,
    /// The command palette while open, and where its keys go.
    pub(crate) palette: Option<crate::palette::Palette>,
    palette_focus: FocusHandle,
    /// A session's or window's name being edited in its place, where its
    /// keys go, and what ends it when the field loses them.
    pub(crate) rename: Option<crate::rename::Rename>,
    rename_focus: FocusHandle,
    rename_blur: Option<gpui::Subscription>,
    /// `--open-rename`: the shown session's name is opened for editing
    /// once there is one (a reference scene).
    rename_at_start: bool,
    /// `--open-tab-menu`: the active tab's menu, likewise.
    menu_at_start: bool,
    /// The theme being previewed from the palette, and its pending write.
    theme_preview: Option<(&'static str, gpui::Task<()>)>,
    /// A press on the title bar's empty space: the next move drags the
    /// window (macOS, where the tab strip is the title bar).
    title_drag: bool,
    /// The sidebar (sessions) is open.
    pub(crate) sidebar: bool,
    /// Where the arrangements of all windows are kept, this window's key
    /// there, what it was opened from, and whether the first topology has
    /// been matched against that yet.
    store: Option<Arc<DesktopStore>>,
    state_key: u64,
    saved: Option<DesktopState>,
    restored: bool,
    /// A window opened on a new session waits for it here.
    opening: Opening,
    /// The pane context menu, open where it was asked for.
    menu: Option<gpui::Point<gpui::Pixels>>,
    /// What the open context menu is about.
    menu_for: MenuFor,
    bounds: Option<[f32; 4]>,
    _bounds: Option<gpui::Subscription>,
    /// Activation reads tmux's key options again (the prefix layer).
    _activation: Option<gpui::Subscription>,
    /// A save is running, and the arrangement changed since it began.
    saving: bool,
    save_dirty: bool,
    /// Filters' marks for the panes shown (local panes only), and the
    /// panes whose marks are switched off in this view.
    decorations: Option<Arc<replica::decorations::DecorationsFeed>>,
    pub(crate) undecorated: std::collections::HashSet<u32>,
    /// An app package drawn as a native panel beside the panes.
    pub(crate) panel: Option<Entity<crate::panel::AppPanel>>,
    /// Installed packages' contributions (local windows only), and the
    /// latest of them drawn.
    contrib: Option<Arc<crate::contrib::Contributions>>,
    pub(crate) contributed: crate::contrib::Snapshot,
    /// The palette's contributed entries, as (package index, command index).
    palette_contributed: Vec<(usize, usize)>,
}

/// A window that shows a new session: what it waits for before choosing
/// one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Opening {
    /// The session is chosen as usual: saved, else the first.
    Ready,
    /// The daemon is making the new session.
    Asked,
    /// The new session's first pane, until the topology shows it (or the
    /// grace runs out and the window falls back to choosing as usual).
    Pane(u32, std::time::Instant),
}

/// How long a new session's first pane is waited for in the topology.
const OPENING_GRACE: std::time::Duration = std::time::Duration::from_secs(5);

/// A divider being dragged: where the pointer took hold of it and the
/// pane's size then, the size the pointer asks for, the last size sent to
/// tmux, and whether a throttled send is pending.
#[derive(Debug, Clone, Copy)]
struct Drag {
    divider: Divider,
    /// The pointer when the drag began, and the pane's size in cells.
    held: gpui::Point<gpui::Pixels>,
    from: u32,
    size: u32,
    sent: Option<u32>,
    throttling: bool,
}

/// How long after a size request tmux's answer is looked at, how many
/// times a request tmux has not honored is sent again at that pace (and
/// said in the log), and the longest wait between the later ones.
const SIZE_CHECK: std::time::Duration = std::time::Duration::from_secs(1);
const SIZE_RETRIES: u32 = 3;
const SIZE_CHECK_MAX: std::time::Duration = std::time::Duration::from_secs(30);

/// tmux's name for the mode it shows a message of its own in: the output
/// of `run-shell`, or `'command' returned 1` for a hook's failed command.
const VIEW_MODE: &str = "view-mode";

/// How long the status strip keeps what a view mode showed after the mode
/// ended.
const TMUX_SAID: std::time::Duration = std::time::Duration::from_secs(30);

/// How long the status strip says why a key did nothing: as long as a
/// pane's own notice stays.
const NOTICE: std::time::Duration = std::time::Duration::from_secs(4);

/// The banner across the top of a pane tmux has in a mode.
#[derive(Debug, PartialEq, Eq)]
struct ModeBanner {
    says: String,
    /// What tmux shows in the mode, when Dreamer shows it here.
    shown: Vec<String>,
    /// Whether the attach command follows, to use the mode in tmux.
    attach: bool,
}

/// What is said over a pane in tmux mode `mode`, of which the topology
/// gave `text`. A view mode is a message: it is shown here, and typing
/// leaves it. Any other mode is a screen to work in, in a tmux client:
/// the command for one is offered where there is one (`attachable`: this
/// machine's tmux, not a host's).
fn mode_banner(mode: &str, text: &[String], attachable: bool) -> ModeBanner {
    let (says, attach) = match (mode == VIEW_MODE, text.is_empty(), attachable) {
        (true, false, _) => (
            "tmux is showing this over the pane, where Dreamer does not draw it. Typing in the pane dismisses it:".to_owned(),
            false,
        ),
        (true, true, _) => (
            "tmux is showing a message over this pane, where Dreamer does not draw it. Typing in the pane dismisses it.".to_owned(),
            false,
        ),
        (false, _, true) => (
            format!("tmux {mode} is open in this pane; Dreamer does not draw tmux's own screens. To use it:"),
            true,
        ),
        (false, _, false) => (
            format!("tmux {mode} is open in this pane; Dreamer does not draw tmux's own screens."),
            false,
        ),
    };
    ModeBanner {
        says,
        shown: if mode == VIEW_MODE {
            text.to_vec()
        } else {
            Vec::new()
        },
        attach,
    }
}

/// What the status strip says once a view mode has ended: the last line
/// tmux showed in a pane of `shown` (the panes drawn until now) that `now`
/// no longer has in view mode. A failed command's status is its last line.
fn tmux_said(shown: &[api::Pane], now: &api::Topology) -> Option<String> {
    const CHARS: usize = 100;
    shown
        .iter()
        .filter(|p| p.mode.as_deref() == Some(VIEW_MODE))
        .filter(|p| {
            now.panes
                .iter()
                .any(|n| n.id == p.id && n.mode.as_deref() != Some(VIEW_MODE))
        })
        .filter_map(|p| p.mode_text.last())
        .next_back()
        .map(|l| match l.char_indices().nth(CHARS) {
            Some((at, _)) => format!("tmux showed: {}…", &l[..at]),
            None => format!("tmux showed: {l}"),
        })
}

/// The number beside each tab of the window strip, given each tab's tmux
/// number in the strip's order: tmux's own with one session, and with
/// `several` the tab's place, counted from the first tab's tmux number.
fn tab_numbers(indexes: &[u32], several: bool) -> Vec<u32> {
    match indexes.first() {
        Some(first) if several => (*first..).take(indexes.len()).collect(),
        _ => indexes.to_vec(),
    }
}

/// The key after tmux's prefix, typed in a pane of `window`: true when
/// the window's strip answers it in tmux's place
/// ([`Workspace::prefix_tab`]), and the pane then does not type it on
/// tmux. The strip acts once the pane is done with the key.
pub(crate) fn prefix_tab(window: &Window, cx: &mut gpui::App, key: &replica::keys::Key) -> bool {
    let Some(ws) = window.root::<Workspace>().flatten() else {
        return false;
    };
    let (via, several) = {
        let ws = ws.read(cx);
        (ws.via.clone(), ws.sessions().len() > 1)
    };
    let Some(tab) = crate::prefix::tab_key(&via, key).filter(|_| several) else {
        return false;
    };
    let handle = window.window_handle();
    cx.defer(move |cx| {
        let _ = handle.update(cx, |_, window, cx| {
            ws.update(cx, |ws, cx| ws.prefix_tab(tab, window, cx));
        });
    });
    true
}

/// The status strip's words for panes whose view is not current: `behind`
/// are resynchronizing, `gave_up` could not and are tried again now and
/// then. `None` when every pane follows.
fn panes_behind(behind: usize, gave_up: usize) -> Option<String> {
    let panes = |n: usize| match n {
        1 => "1 pane".to_owned(),
        n => format!("{n} panes"),
    };
    match (behind, gave_up) {
        (0, 0) => None,
        (b, 0) => Some(format!("{} catching up", panes(b))),
        (0, g) => Some(format!("{} not updating; trying again", panes(g))),
        (b, g) => Some(format!(
            "{} catching up, {} not updating; trying again",
            panes(b),
            panes(g)
        )),
    }
}

/// How long after the size request numbered `tries` (from 0) tmux's
/// answer is looked at: [`SIZE_CHECK`] for the first and its
/// [`SIZE_RETRIES`] repeats, then twice as long each time, up to
/// [`SIZE_CHECK_MAX`]. A host that keeps failing the request is asked
/// twice a minute, not every second.
fn size_wait(tries: u32) -> std::time::Duration {
    let doubled = tries.saturating_sub(SIZE_RETRIES).min(16);
    SIZE_CHECK.saturating_mul(1 << doubled).min(SIZE_CHECK_MAX)
}

/// Whether the size `asked` of a tmux window is asked for again, given
/// the size the topology shows for the window (`None`: it shows no such
/// window) and the daemon's answer to the last request (`None`: none yet).
///
/// Not when tmux shows the size, and not when another view owns the
/// window's size: this view then asks in vain, and the daemon keeps its
/// size for when the owner lets go. A request that failed is repeated,
/// since nothing remembers it; so is one tmux was given but does not show.
fn size_again(
    shown: Option<(u32, u32)>,
    asked: (u32, u32),
    answer: Option<replica::topology::SizeAnswer>,
) -> bool {
    use replica::topology::SizeAnswer;
    if shown == Some(asked) {
        return false;
    }
    match answer {
        Some(SizeAnswer::Follows) => false,
        Some(SizeAnswer::Failed) => true,
        Some(SizeAnswer::Applied) | None => shown.is_some(),
    }
}
/// Whether a size this view asked for, and no longer follows up, is
/// asked for again because the topology shows another (`shown`) for the
/// window: only when the daemon's last answer was that this view's size
/// was given to tmux, so the view owns the window's size and tmux showed
/// it and lost it (the daemon restarted and forgot who sized what, or
/// its host attached a fresh client). A view that follows another's size
/// sees sizes that are not its own all the time, and must not answer
/// them: that is two views taking a window from each other. A view whose
/// "applied" is out of date, because another has claimed the window
/// since, asks once without a claim, is answered that it follows, and
/// stops ([`size_again`]).
fn size_lost(
    shown: Option<(u32, u32)>,
    asked: (u32, u32),
    answer: Option<replica::topology::SizeAnswer>,
) -> bool {
    answer == Some(replica::topology::SizeAnswer::Applied) && shown.is_some_and(|s| s != asked)
}

/// How long a size tmux lost again within this time of the last loss
/// keeps the longer waits.
const SIZE_SETTLED: std::time::Duration = std::time::Duration::from_secs(60);

/// The losses of a size tmux had shown, for where in [`size_wait`]'s
/// waits the requests for it start: the first a second later, as a new
/// request's follow-up; one lost again within [`SIZE_SETTLED`] of the
/// last after waits that double from two seconds, up to
/// [`SIZE_CHECK_MAX`]. The daemon's client holds the owner's size while
/// the daemon runs, so asking again tells tmux nothing new and takes the
/// window from no tmux client. Should something take the size away each
/// time it comes back all the same, it is contested at most twice a
/// minute, not as often as it is taken.
#[derive(Debug, Default)]
struct SizeLosses {
    /// Losses in a row, each within [`SIZE_SETTLED`] of the one before.
    row: u32,
    last: Option<std::time::Instant>,
}

impl SizeLosses {
    /// A size was lost at `now`: the `tries` its requests start from.
    fn lost(&mut self, now: std::time::Instant) -> u32 {
        if self
            .last
            .is_none_or(|t| now.saturating_duration_since(t) >= SIZE_SETTLED)
        {
            self.row = 0;
        }
        self.last = Some(now);
        let tries = match self.row {
            0 => 0,
            n => SIZE_RETRIES.saturating_add(n),
        };
        self.row = self.row.saturating_add(1);
        tries
    }
}

/// How long after a key, a click, or turning to the window its view counts
/// as the one in use.
const IN_USE: std::time::Duration = std::time::Duration::from_secs(10);

/// How many panes are remembered by when they had the focus.
const RECENT_PANES: usize = 64;

/// Smallest pane a drag may leave, in cells.
const MIN_PANE: u32 = 2;
/// At most one resize per this interval while dragging.
const DRAG_THROTTLE: std::time::Duration = std::time::Duration::from_millis(60);

impl Workspace {
    pub(crate) fn new(
        cx: &mut Context<Self>,
        topology: Arc<TopologyFeed>,
        socket: PathBuf,
        daemon_args: Vec<String>,
    ) -> Workspace {
        Workspace {
            daemon_args,
            tmux_hint: None,
            via: replica::Via::Local,
            hosts: None,
            topology,
            socket,
            current: None,
            session: None,
            panes: HashMap::new(),
            hidden: HashMap::new(),
            known: None,
            selecting: None,
            tmux_said: None,
            focused: None,
            recent: Vec::new(),
            tmux_active: None,
            focus: cx.focus_handle(),
            title: String::new(),
            area: None,
            requested: None,
            size_pending: false,
            size_checks: 0,
            size_followed: false,
            size_losses: SizeLosses::default(),
            used: None,
            origin: None,
            cell: None,
            drag: None,
            resizes_sent: 0,
            palette: None,
            palette_focus: cx.focus_handle(),
            rename: None,
            rename_focus: cx.focus_handle(),
            rename_blur: None,
            rename_at_start: false,
            menu_at_start: false,
            theme_preview: None,
            title_drag: false,
            sidebar: false,
            store: None,
            state_key: 0,
            saved: None,
            restored: false,
            opening: Opening::Ready,
            menu: None,
            menu_for: MenuFor::Pane,
            bounds: None,
            _bounds: None,
            _activation: None,
            saving: false,
            save_dirty: false,
            decorations: None,
            undecorated: std::collections::HashSet::new(),
            panel: None,
            contrib: None,
            contributed: crate::contrib::Snapshot::default(),
            palette_contributed: Vec::new(),
        }
    }

    /// The workspace of `window`, showing `via`: its saved arrangement, and
    /// the window's moves and activation followed.
    #[allow(clippy::too_many_arguments)]
    fn fresh(
        cx: &mut Context<Self>,
        window: &mut Window,
        topology: Arc<TopologyFeed>,
        socket: PathBuf,
        daemon_args: Vec<String>,
        via: replica::Via,
        store: Option<Arc<DesktopStore>>,
        key: u64,
        saved: Option<DesktopState>,
    ) -> Workspace {
        let mut ws = Workspace::new(cx, topology, socket, daemon_args);
        ws.via = via;
        // A window on a host follows the hosts from the start, not from
        // the host's first topology: one that cannot be reached never
        // sends any, and the place strip is the way back.
        if ws.via != replica::Via::Local {
            ws.follow_hosts(cx);
        }
        ws.with_state(store, key, saved);
        // Remember where the window is.
        ws._bounds = Some(cx.observe_window_bounds(window, |ws, window, cx| {
            let b = window.bounds();
            ws.window_moved(
                [
                    f32::from(b.origin.x),
                    f32::from(b.origin.y),
                    f32::from(b.size.width),
                    f32::from(b.size.height),
                ],
                cx,
            );
        }));
        ws._activation = Some(cx.observe_window_activation(window, |ws, window, cx| {
            if window.is_window_active() {
                crate::prefix::refresh(cx, &ws.via);
                ws.turned_to(cx);
            }
        }));
        if window.is_window_active() {
            ws.used = Some(std::time::Instant::now());
        }
        ws
    }

    /// Once: when Dreamer drives its own tmux server and the user's default
    /// server has sessions, say where they went (ADR 0015), until
    /// dismissed. Reads the default server's session list only (never
    /// attaches), off the UI thread; never under
    /// `DREAMER_FORBID_DEFAULT_TMUX`.
    fn check_tmux_hint(&mut self, cx: &mut Context<Self>) {
        if self.tmux_hint.is_some() {
            return;
        }
        self.tmux_hint = Some(false);
        let chosen = self
            .daemon_args
            .iter()
            .any(|a| a == "--tmux-socket" || a == "--tmux-socket-path");
        let own = crate::live::with(|l| l.tmux_server.clone()).unwrap_or_default()
            == workspace_config::TmuxServerChoice::Own;
        if self.via != replica::Via::Local
            || chosen
            || !own
            || std::env::var_os("DREAMER_FORBID_DEFAULT_TMUX").is_some()
        {
            return;
        }
        let program = self
            .daemon_args
            .iter()
            .position(|a| a == "--tmux")
            .and_then(|i| self.daemon_args.get(i + 1))
            .cloned()
            .unwrap_or_else(|| "tmux".into());
        let task = cx.background_executor().spawn(async move {
            if tmux_hint_marker().is_none_or(|m| m.exists()) {
                return false;
            }
            std::process::Command::new(program)
                .args(["list-sessions", "-F", "x"])
                .stdin(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .output()
                .is_ok_and(|o| o.status.success() && !o.stdout.is_empty())
        });
        cx.spawn(async move |this, cx| {
            if task.await {
                let _ = this.update(cx, |ws, cx| {
                    ws.tmux_hint = Some(true);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Hide the tmux line for good.
    fn dismiss_tmux_hint(&mut self, cx: &mut Context<Self>) {
        self.tmux_hint = Some(false);
        cx.notify();
        cx.background_executor()
            .spawn(async {
                if let Some(m) = tmux_hint_marker() {
                    if let Some(d) = m.parent() {
                        let _ = std::fs::create_dir_all(d);
                    }
                    let _ = std::fs::write(m, "");
                }
            })
            .detach();
    }

    /// Follow installed packages' contributions from `<config dir>/apps`.
    pub(crate) fn follow_contributions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.via != replica::Via::Local || self.contrib.is_some() {
            return;
        }
        let apps = workspace_config::config_dir().map(|d| app_model::installed::apps_dir(&d));
        let taken = crate::keymap::SHORTCUTS
            .iter()
            .filter_map(crate::keymap::Shortcut::keys)
            .collect();
        let feed = Arc::new(crate::contrib::Contributions::start(
            apps,
            self.socket.clone(),
            taken,
        ));
        self.contrib = Some(feed.clone());
        let any = window.window_handle();
        cx.spawn(async move |this, cx| {
            while feed.wake.recv().await.is_ok() {
                let snapshot = feed.snapshot();
                let alive = cx.update_window(any, |_, _, cx| {
                    this.update(cx, |ws, cx| {
                        ws.contributed = snapshot;
                        cx.notify();
                    })
                    .is_ok()
                });
                if !matches!(alive, Ok(true)) {
                    return;
                }
            }
        })
        .detach();
    }

    /// Run the contributed command at (package, command): its package's
    /// command through the daemon, or open the package as a panel.
    fn run_contributed(&mut self, at: (usize, usize), window: &mut Window, cx: &mut Context<Self>) {
        let Some(pkg) = self.contributed.packages.get(at.0) else {
            return;
        };
        let Some(c) = pkg.manifest.contributes.commands.get(at.1) else {
            return;
        };
        match (&c.run, &self.contrib) {
            (Some(run), Some(feed)) => feed.run(&pkg.manifest.id, run, &c.title),
            _ => {
                let path = pkg.manifest_path.display().to_string();
                self.open_panel(&path, window, cx);
            }
        }
    }

    /// A key press that is a contributed command's binding runs it, before
    /// the focused pane sees it.
    fn contributed_key(
        &mut self,
        ev: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.contributed.packages.is_empty() {
            return;
        }
        let k = &ev.keystroke;
        let m = &k.modifiers;
        let mut parts: Vec<&str> = Vec::new();
        if m.platform {
            parts.push("cmd");
        }
        if m.control {
            parts.push("ctrl");
        }
        if m.alt {
            parts.push("alt");
        }
        if m.shift {
            parts.push("shift");
        }
        parts.push(k.key.as_str());
        let pressed = app_model::installed::normal_binding(&parts.join("-"));
        let found = self.contributed.commands().into_iter().find(|&(p, c)| {
            self.contributed.packages[p].manifest.contributes.commands[c]
                .key
                .as_deref()
                .is_some_and(|b| app_model::installed::normal_binding(b) == pressed)
        });
        if let Some(at) = found {
            self.run_contributed(at, window, cx);
            cx.stop_propagation();
        }
    }

    /// Follow the marks of the panes shown, starting the feed the first
    /// time. A host's panes have none here: its events are not relayed.
    fn follow_decorations(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.via != replica::Via::Local {
            return;
        }
        // What agents wait to have approved, asked in the tab strip.
        crate::approvals::start(self.socket.clone(), cx);
        crate::envview::start(self.socket.clone(), cx);
        if self.decorations.is_none() {
            let Ok(feed) = replica::decorations::DecorationsFeed::start(self.socket.clone()) else {
                return;
            };
            let feed = Arc::new(feed);
            self.decorations = Some(feed.clone());
            let any = window.window_handle();
            cx.spawn(async move |this, cx| {
                while feed.wake.recv().await.is_ok() {
                    let alive = cx.update_window(any, |_, _, cx| {
                        this.update(cx, |ws, cx| ws.apply_decorations(cx)).is_ok()
                    });
                    if !matches!(alive, Ok(true)) {
                        return;
                    }
                }
            })
            .detach();
        }
        if let Some(feed) = &self.decorations {
            feed.watch(self.panes.keys().copied());
        }
        self.apply_decorations(cx);
    }

    /// Hand each pane its current marks.
    fn apply_decorations(&mut self, cx: &mut Context<Self>) {
        let Some(feed) = self.decorations.clone() else {
            return;
        };
        for (id, view) in &self.panes {
            let Some(shell) = view.shell() else { continue };
            let shown = !self.undecorated.contains(id);
            let marks = feed.marks(*id);
            shell.update(cx, |s, cx| s.set_marks(marks, shown, cx));
        }
    }

    /// Show the app package whose manifest is at `path` as a panel, in
    /// place of any panel shown before, and give it the keyboard.
    pub(crate) fn open_panel(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let path = match path.strip_prefix("~/") {
            Some(rest) => std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_default()
                .join(rest),
            None => PathBuf::from(path),
        };
        let socket = self.socket.clone();
        let panel = cx.new(|cx| crate::panel::AppPanel::start(path, socket, cx));
        let focus = panel.read(cx).focus.clone();
        self.panel = Some(panel);
        window.focus(&focus, cx);
        cx.notify();
    }

    pub(crate) fn close_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel.take().is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    /// A person turned to this window: it sizes the tmux window it shows
    /// from now on, whichever desktop sized it before. Another desktop
    /// showing the window keeps its own size and draws what fits.
    fn turned_to(&mut self, cx: &mut Context<Self>) {
        self.used = Some(std::time::Instant::now());
        if let (Some((cols, rows)), Some(window)) = (self.area, self.active_window().map(|w| w.id))
        {
            self.requested = Some((window, cols, rows));
            self.topology.size_window(window, cols, rows, true);
            self.check_size(window, cols, rows, cx);
        }
    }

    /// Whether a person used this window a moment ago. Only then does a
    /// size it asks for take the tmux window over: two desktops left open
    /// on one window would otherwise take it from each other.
    fn in_use(&self) -> bool {
        self.used.is_some_and(|t| t.elapsed() < IN_USE)
    }

    /// The pane area was painted at `cols` x `rows` cells. When that, or
    /// the window shown, differs from the last request, ask tmux for it
    /// after the size has been still for a moment. Only this view's own
    /// size decides what is asked for; a topology change never does, and
    /// at most has the size this view was granted asked for again
    /// ([`Workspace::regain_size`]).
    fn area_painted(&mut self, cols: u32, rows: u32, cx: &mut Context<Self>) {
        self.area = Some((cols, rows));
        if self.size_pending {
            return;
        }
        let Some(window) = self.active_window().map(|w| w.id) else {
            return;
        };
        if self.requested == Some((window, cols, rows)) {
            return;
        }
        self.size_pending = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(150))
                .await;
            let _ = this.update(cx, |ws, cx| {
                ws.size_pending = false;
                let (Some((cols, rows)), Some(window)) =
                    (ws.area, ws.active_window().map(|w| w.id))
                else {
                    return;
                };
                if ws.requested != Some((window, cols, rows)) {
                    ws.requested = Some((window, cols, rows));
                    ws.topology.size_window(window, cols, rows, ws.in_use());
                    ws.check_size(window, cols, rows, cx);
                }
            });
        })
        .detach();
    }

    /// A size was asked for once and is not asked for again while this
    /// view keeps it, so a request that tmux never applied (it failed, or
    /// came before tmux knew the window) would leave the window at the
    /// size it was made with. A moment later, if this is still the size
    /// wanted and tmux still shows another, ask again, and go on asking,
    /// less and less often ([`size_wait`]), until tmux shows the size, the
    /// view wants another, or another view turns out to own the window's
    /// size ([`size_again`]).
    fn check_size(&mut self, window: u32, cols: u32, rows: u32, cx: &mut Context<Self>) {
        self.size_checks += 1;
        self.size_followed = true;
        self.check_size_after(window, cols, rows, 0, self.size_checks, cx);
    }

    /// A newer topology arrived. When the size last asked for is no
    /// longer followed up (tmux showed it) and the topology shows another
    /// for the window, the follow-ups start again if this view owns the
    /// window's size ([`size_lost`]): the size is asked for again as it
    /// was, never as a claim, a moment later and then as
    /// [`Workspace::check_size`] goes on. A size lost over and over is
    /// asked for less often ([`SizeLosses`]).
    fn regain_size(&mut self, cx: &mut Context<Self>) {
        if self.size_followed {
            return;
        }
        let Some((window, cols, rows)) = self.requested else {
            return;
        };
        let shown = self
            .current
            .as_ref()
            .and_then(|t| t.windows.iter().find(|w| w.id == window))
            .map(|w| (w.width, w.height));
        if !size_lost(shown, (cols, rows), self.topology.size_answer(window)) {
            return;
        }
        let tries = self.size_losses.lost(std::time::Instant::now());
        self.size_checks += 1;
        self.size_followed = true;
        self.check_size_after(window, cols, rows, tries, self.size_checks, cx);
    }

    /// [`Workspace::check_size`]'s follow-up numbered `tries`, of the
    /// request counted `check`.
    fn check_size_after(
        &mut self,
        window: u32,
        cols: u32,
        rows: u32,
        tries: u32,
        check: u64,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(size_wait(tries)).await;
            let _ = this.update(cx, |ws, cx| {
                // A later request has its own follow-ups.
                if ws.size_checks != check {
                    return;
                }
                if ws.requested != Some((window, cols, rows)) {
                    ws.size_followed = false;
                    return;
                }
                let shown = ws
                    .current
                    .as_ref()
                    .and_then(|t| t.windows.iter().find(|w| w.id == window))
                    .map(|w| (w.width, w.height));
                let answer = ws.topology.size_answer(window);
                if !size_again(shown, (cols, rows), answer) {
                    ws.size_followed = false;
                    return;
                }
                // Said while it is news; the later requests are quiet.
                if tries < SIZE_RETRIES {
                    eprintln!(
                        "dreamer: tmux window @{window} is still {shown:?}, not the {cols}x{rows} asked for; asking again"
                    );
                } else if tries == SIZE_RETRIES {
                    eprintln!(
                        "dreamer: tmux window @{window} is still {shown:?}, not the {cols}x{rows} asked for; asking again, less often from now on"
                    );
                }
                // A request that failed took nothing over, so it is made
                // again as it was; any other must not take the window
                // from the view that has it since.
                let claim =
                    answer == Some(replica::topology::SizeAnswer::Failed) && ws.in_use();
                ws.topology.size_window(window, cols, rows, claim);
                ws.check_size_after(window, cols, rows, tries + 1, check, cx);
            });
        })
        .detach();
    }

    /// `window.pane_gap` in pixels; `None` leaves tmux's cell between
    /// panes as it is.
    pub(crate) fn pane_gap() -> Option<f32> {
        match crate::live::with(|l| l.pane_gap).unwrap_or_default() {
            workspace_config::PaneGap::Pixels(n) => Some(f32::from(n)),
            workspace_config::PaneGap::Cell => None,
        }
    }

    /// Where the panes drawn now are, in pixels from the pane area's top
    /// left: a zoomed pane fills the window's area.
    pub(crate) fn placed(&self) -> HashMap<u32, Placed> {
        let (Some((cw, ch)), Some(w)) = (self.cell, self.active_window()) else {
            return HashMap::new();
        };
        let (cw, ch) = (f32::from(cw), f32::from(ch));
        let panes = self.visible();
        if w.zoomed {
            return panes
                .iter()
                .map(|p| {
                    (
                        p.id,
                        Placed {
                            left: 0.0,
                            top: 0.0,
                            width: cw * w.width as f32,
                            height: ch * w.height as f32,
                        },
                    )
                })
                .collect();
        }
        place_panes(&panes, cw, ch, Self::pane_gap())
    }

    /// A divider's hit zone on screen (see [`divider_zone`]).
    pub(crate) fn divider_zone(&self, d: &Divider) -> Option<Placed> {
        let (cw, ch) = self.cell?;
        divider_zone(
            d,
            &self.visible(),
            &self.placed(),
            f32::from(cw),
            f32::from(ch),
            Self::pane_gap(),
        )
    }

    /// The dividers of the window shown (none while zoomed).
    pub(crate) fn dividers(&self) -> Vec<Divider> {
        if self.active_window().is_some_and(|w| w.zoomed) {
            return Vec::new();
        }
        dividers(&self.visible())
    }

    pub(crate) fn start_drag(
        &mut self,
        divider: Divider,
        held: gpui::Point<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) {
        let size = self
            .visible()
            .iter()
            .find(|p| p.id == divider.pane)
            .map_or(MIN_PANE, |p| match divider.axis {
                Axis::Cols => p.width,
                Axis::Rows => p.height,
            });
        self.drag = Some(Drag {
            divider,
            held,
            from: size,
            size,
            sent: None,
            throttling: false,
        });
        cx.notify();
    }

    /// The pointer moved during a drag: preview now, resize tmux at most
    /// once per `DRAG_THROTTLE` with the latest size.
    pub(crate) fn drag_to(&mut self, at: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        let (Some((cw, ch)), Some(drag)) = (self.cell, self.drag.as_mut()) else {
            return;
        };
        // The pane grows or shrinks by the whole cells the pointer has
        // moved since it took hold, whatever is drawn between the panes.
        let moved = match drag.divider.axis {
            Axis::Cols => f32::from(at.x - drag.held.x) / f32::from(cw).max(1.0),
            Axis::Rows => f32::from(at.y - drag.held.y) / f32::from(ch).max(1.0),
        };
        let size = (i64::from(drag.from) + moved.round() as i64).max(i64::from(MIN_PANE)) as u32;
        if size == drag.size {
            return;
        }
        drag.size = size;
        cx.notify();
        if drag.throttling {
            return;
        }
        drag.throttling = true;
        self.send_resize();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DRAG_THROTTLE).await;
            let _ = this.update(cx, |ws, cx| {
                if let Some(drag) = ws.drag.as_mut() {
                    drag.throttling = false;
                }
                ws.send_resize();
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn end_drag(&mut self, cx: &mut Context<Self>) {
        self.send_resize();
        self.drag = None;
        cx.notify();
    }

    /// Send the drag's size if it is not the one last sent. The view keeps
    /// showing tmux's actual layout; only the preview line moves at once.
    fn send_resize(&mut self) {
        let Some(drag) = self.drag.as_mut() else {
            return;
        };
        if drag.sent == Some(drag.size) {
            return;
        }
        drag.sent = Some(drag.size);
        let (width, height) = match drag.divider.axis {
            Axis::Cols => (Some(drag.size), None),
            Axis::Rows => (None, Some(drag.size)),
        };
        self.resizes_sent += 1;
        self.topology
            .act(api::action::Kind::ResizePane(api::ResizePane {
                pane: drag.divider.pane,
                width,
                height,
            }));
    }

    pub(crate) fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette_contributed = self.contributed.commands();
        let labels = self
            .palette_contributed
            .iter()
            .map(|&(p, c)| {
                let m = &self.contributed.packages[p].manifest;
                let cmd = &m.contributes.commands[c];
                match &cmd.key {
                    Some(k) => format!("{}: {} ({k})", m.title, cmd.title),
                    None => format!("{}: {}", m.title, cmd.title),
                }
            })
            .collect();
        let (themes, current) =
            crate::live::with(|l| (l.themes.clone(), Some(l.scheme))).unwrap_or_default();
        // The environment is the local daemon's; asked again now, since
        // a save made in a shell changes no file.
        let local = self.via == replica::Via::Local;
        if local {
            crate::envview::opened();
        }
        let mut palette = crate::palette::Palette::new()
            .with_contributed(labels)
            .with_themes(themes, current);
        palette.local = local;
        self.palette = Some(palette);
        window.focus(&self.palette_focus, cx);
        cx.notify();
    }

    /// Edit a session's or a window's name where it is shown, all of it
    /// selected. Return or a click elsewhere keeps the new name; Escape
    /// the old one.
    pub(crate) fn start_rename(
        &mut self,
        what: crate::rename::What,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::rename::What;
        let name = match what {
            What::Session(id) => self
                .sessions()
                .into_iter()
                .find(|s| s.id == id)
                .map(|s| s.name),
            What::Window(id) => self
                .current
                .as_ref()
                .and_then(|t| t.windows.iter().find(|w| w.id == id))
                .map(|w| w.name.clone()),
        };
        let Some(name) = name else {
            return;
        };
        self.palette = None;
        self.rename = Some(crate::rename::Rename::new(what, &name));
        window.focus(&self.rename_focus, cx);
        // Keys going anywhere else end it, as a click away does.
        self.rename_blur = Some(cx.on_blur(&self.rename_focus, window, |ws, window, cx| {
            ws.end_rename(true, false, window, cx);
        }));
        cx.notify();
    }

    /// Close the name being edited: `keep` asks tmux for the new name;
    /// `refocus` gives the keys back to the focused pane.
    fn end_rename(
        &mut self,
        keep: bool,
        refocus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::rename::What;
        use api::action::Kind;
        self.rename_blur = None;
        let Some(r) = self.rename.take() else {
            return;
        };
        if keep && let Some(name) = r.name() {
            self.topology.act(match r.what {
                What::Session(session) => Kind::RenameSession(api::RenameSession { session, name }),
                What::Window(window) => Kind::RenameWindow(api::RenameWindow { window, name }),
            });
        }
        if refocus && let Some(view) = self.focused.and_then(|f| self.panes.get(&f)) {
            let handle = view.focus(cx);
            window.focus(&handle, cx);
        }
        cx.notify();
    }

    /// Type `text` into the open name field and keep it (smoke only).
    pub(crate) fn rename_for_smoke(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(r) = self.rename.as_mut() {
            r.insert(text);
        }
        self.end_rename(true, true, window, cx);
    }

    fn rename_key(&mut self, ev: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        let m = &k.modifiers;
        let Some(r) = self.rename.as_mut() else {
            return;
        };
        cx.stop_propagation();
        match k.key.as_str() {
            "escape" => return self.end_rename(false, true, window, cx),
            "enter" => return self.end_rename(true, true, window, cx),
            "backspace" => r.backspace(),
            "delete" => r.delete(),
            "left" => r.left(m.platform),
            "right" => r.right(m.platform),
            "home" | "up" => r.left(true),
            "end" | "down" => r.right(true),
            "a" if m.platform || m.control => r.select_all(),
            "v" if m.platform || (m.control && m.shift) => {
                if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    r.insert(text.lines().next().unwrap_or_default());
                }
            }
            _ => {
                if !(m.control || m.platform || m.alt) {
                    match &k.key_char {
                        Some(text) => r.insert(text),
                        // A key with no text of its own is its name.
                        None if k.key.chars().count() == 1 => r.insert(&k.key),
                        None => {}
                    }
                }
            }
        }
        cx.notify();
    }

    /// The field a name is edited in, where the name was: the text with
    /// its selection or its cursor, in a focus ring.
    fn rename_field(
        &self,
        t: &crate::theme::Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let (before, after, all) = self
            .rename
            .as_ref()
            .map(crate::rename::Rename::shown)
            .unwrap_or_default();
        let caret = || div().w(px(1.0)).h(px(14.0)).bg(c(t.text));
        div()
            .id("rename")
            .track_focus(&self.rename_focus)
            .on_key_down(cx.listener(Self::rename_key))
            // A press in the field is not a click on what is under it.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .flex()
            .flex_row()
            .items_center()
            .my(px(2.0))
            .px(px(5.0))
            .min_w(px(48.0))
            .rounded(px(4.0))
            .border_1()
            .border_color(c(t.focus))
            .bg(c(t.raised))
            .text_color(c(t.text))
            .child(if all {
                div()
                    .rounded(px(2.0))
                    .bg(crate::theme::ca((t.accent << 8) | 0x66))
                    .child(before)
            } else {
                div().child(before)
            })
            .children((!all).then(caret))
            .child(after)
    }

    /// Open the palette on a form (editing a profile, or showing why a
    /// submit was refused).
    fn open_form(
        &mut self,
        form: crate::palette::Form,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut p = crate::palette::Palette::new();
        p.stage = crate::palette::Stage::Form(form);
        self.palette = Some(p);
        window.focus(&self.palette_focus, cx);
        cx.notify();
    }

    /// Save a submitted host profile form to hosts.yaml, off the UI
    /// thread. A refused profile reopens the form with the reason; nothing
    /// is written then.
    fn submit_host_form(
        &mut self,
        form: crate::palette::Form,
        here: gpui::AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        use workspace_config::hosts::{HostProfile, hosts_path, load_hosts, put_host};
        let value = |i: usize| form.fields[i].1.trim().to_owned();
        let optional = |i: usize| Some(value(i)).filter(|v| !v.is_empty());
        let (name, destination, dream, socket) = (value(0), value(1), optional(2), optional(3));
        let tags: Vec<String> = value(4)
            .split(',')
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty())
            .collect();
        let replacing = form.replacing.clone();
        let any = cx.entity();
        // A name SSH cannot find is said before it becomes a host one can
        // click into; Enter again, with nothing changed, saves it anyway
        // (a machine that is only away for now).
        let said = form
            .error
            .as_deref()
            .is_some_and(|e| e.starts_with(UNRESOLVED) && e.contains(&destination));
        let task = cx.background_executor().spawn(async move {
            if !said && let Some(why) = unresolved_destination(&destination) {
                return Err(format!("{UNRESOLVED} {why}. Enter again saves it anyway."));
            }
            let path = hosts_path().ok_or("no configuration directory (HOME unset)")?;
            // An edit keeps what the form does not show.
            let mut profile = replacing
                .as_deref()
                .and_then(|r| load_hosts().ok()?.into_iter().find(|p| p.name == r))
                .unwrap_or(HostProfile {
                    name: String::new(),
                    destination: String::new(),
                    dream: None,
                    tmux: None,
                    tmux_socket: None,
                    tmux_socket_path: None,
                    workspace: None,
                    tags: Vec::new(),
                    reconnect: Default::default(),
                    pages: Default::default(),
                });
            profile.name = name;
            profile.destination = destination;
            profile.dream = dream;
            profile.tmux_socket = socket;
            if profile.tmux_socket.is_some() {
                profile.tmux_socket_path = None;
            }
            profile.tags = tags;
            put_host(&path, profile, replacing.as_deref()).map_err(|e| e.to_string())
        });
        cx.spawn(async move |_, cx| {
            let result = task.await;
            cx.update(|cx| {
                any.update(cx, |ws, cx| {
                    if let Err(why) = result {
                        let mut form = form;
                        form.error = Some(why);
                        let _ = here.update(cx, |_, window, cx| {
                            any.update(cx, |ws, cx| ws.open_form(form, window, cx))
                        });
                    }
                    ws.hosts_changed(cx);
                })
            });
        })
        .detach();
    }

    /// Open the profile form for `name`, filled from hosts.yaml (read off
    /// the UI thread).
    fn edit_host(&mut self, name: String, here: gpui::AnyWindowHandle, cx: &mut Context<Self>) {
        let task = cx.background_executor().spawn(async move {
            workspace_config::hosts::load_hosts()
                .ok()
                .and_then(|ps| ps.into_iter().find(|p| p.name == name))
        });
        let any = cx.entity();
        cx.spawn(async move |_, cx| {
            let Some(p) = task.await else { return };
            let form = crate::palette::Form::host(
                crate::palette::Command::EditHost,
                [
                    p.name.clone(),
                    p.destination.clone(),
                    p.dream.clone().unwrap_or_default(),
                    p.tmux_socket.clone().unwrap_or_default(),
                    p.tags.join(", "),
                ],
                Some(p.name),
            );
            cx.update(|cx| {
                let _ = here.update(cx, |_, window, cx| {
                    any.update(cx, |ws, cx| ws.open_form(form, window, cx))
                });
            });
        })
        .detach();
    }

    /// The sidebar's host list is read again on its next tick; nothing to
    /// do beyond a redraw now.
    fn hosts_changed(&mut self, cx: &mut Context<Self>) {
        cx.notify();
    }

    pub(crate) fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Leaving the theme list without choosing puts everything back.
        if self.theme_preview.take().is_some() {
            crate::theme_pick::cancel(cx);
        }
        self.palette = None;
        match self.focused.and_then(|f| self.panes.get(&f)) {
            Some(view) => {
                let handle = view.focus(cx);
                window.focus(&handle, cx);
            }
            // No pane to take the keys (a host that is not connected, a
            // window with no session): the window itself does, or its
            // shortcuts would stop until something was clicked.
            None => window.focus(&self.focus, cx),
        }
        cx.notify();
    }

    /// Enter in the palette: run the command, or move on to its confirm or
    /// name step.
    pub(crate) fn palette_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::palette::Decision;
        let Some(p) = self.palette.as_mut() else {
            return;
        };
        match p.enter() {
            Decision::Run(cmd, name) => {
                self.close_palette(window, cx);
                self.run_command(cmd, name, window, cx);
            }
            Decision::Submit(form) => {
                self.close_palette(window, cx);
                self.submit_host_form(form, window.window_handle(), cx);
            }
            Decision::Theme(scheme) => {
                self.theme_preview = None;
                self.close_palette(window, cx);
                crate::theme_pick::keep(cx, scheme);
            }
            Decision::EnvPreview(revision) => crate::envview::preview(&revision),
            Decision::EnvRestore(revision) => {
                self.close_palette(window, cx);
                crate::envview::restore(&revision);
            }
            Decision::EnvApprove(name) => {
                self.close_palette(window, cx);
                crate::envview::approve(name.as_deref());
            }
            Decision::Close => self.close_palette(window, cx),
            Decision::Stay => {}
        }
        cx.notify();
    }

    fn palette_key(
        &mut self,
        ev: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let k = &ev.keystroke;
        let Some(p) = self.palette.as_mut() else {
            return;
        };
        match k.key.as_str() {
            "escape" => return self.close_palette(window, cx),
            "enter" => return self.palette_enter(window, cx),
            "backspace" => p.backspace(),
            "up" => p.move_selection(false),
            "down" => p.move_selection(true),
            _ => {
                let m = &k.modifiers;
                if !(m.control || m.platform || m.alt)
                    && let Some(text) = &k.key_char
                {
                    text.chars().for_each(|c| p.type_char(c));
                }
            }
        }
        self.preview_theme(cx);
        cx.stop_propagation();
        cx.notify();
    }

    /// Preview the theme highlighted in the palette, if it changed. The
    /// one in force when the list opened is not a change.
    fn preview_theme(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &self.palette else {
            return;
        };
        let Some(scheme) = p.previewed() else {
            return;
        };
        let before = match &self.theme_preview {
            Some((name, _)) => Some(*name),
            None => p.current.map(|s| s.name),
        };
        if before != Some(scheme.name) {
            let task = crate::theme_pick::preview(cx, scheme);
            self.theme_preview = Some((scheme.name, task));
        }
    }

    /// Run a palette command. Every effect is seen in a newer topology;
    /// "Close view" closes only this window.
    pub(crate) fn run_command(
        &mut self,
        cmd: crate::palette::Command,
        name: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::palette::Command as C;
        use api::action::Kind;
        if let Some(action) = cmd.app_action() {
            window.dispatch_action(action, cx);
            cx.notify();
            return;
        }
        let pane = self.focused;
        let win = self.active_window().map(|w| w.id);
        // A name is typed where it is shown.
        if name.is_none() {
            let what = match cmd {
                C::RenameWindow => win.map(crate::rename::What::Window),
                C::RenameSession => self.session.map(crate::rename::What::Session),
                _ => None,
            };
            if let Some(what) = what {
                return self.start_rename(what, window, cx);
            }
        }
        // The next tab is the next one in the strip, whichever session
        // it is in; around at the ends.
        if matches!(cmd, C::NextWindow | C::PreviousWindow) {
            let strip = self.strip_windows();
            let here = strip
                .iter()
                .position(|(s, id)| Some(*s) == self.session && Some(*id) == win);
            if let Some(i) = here {
                let by: isize = if cmd == C::NextWindow { 1 } else { -1 };
                let (session, id) =
                    strip[(i as isize + by).rem_euclid(strip.len() as isize) as usize];
                if Some(id) != win || Some(session) != self.session {
                    self.show_tab(session, id, window, cx);
                }
            }
            return;
        }
        let split = |direction: api::SplitDirection| {
            pane.map(|pane| {
                Kind::SplitPane(api::SplitPane {
                    pane,
                    direction: direction as i32,
                    ..api::SplitPane::default()
                })
            })
        };
        let action = match cmd {
            C::SplitRight => split(api::SplitDirection::Horizontal),
            C::SplitDown => split(api::SplitDirection::Vertical),
            C::NewWindow => self.session.map(|session| {
                Kind::NewWindow(api::NewWindow {
                    session,
                    ..api::NewWindow::default()
                })
            }),
            C::RenameWindow => win
                .zip(name)
                .map(|(window, name)| Kind::RenameWindow(api::RenameWindow { window, name })),
            C::RenameSession => self
                .session
                .zip(name)
                .map(|(session, name)| Kind::RenameSession(api::RenameSession { session, name })),
            C::NextWindow | C::PreviousWindow => None,
            C::NextPane => {
                let ids = self.navigable();
                let next = pane
                    .and_then(|p| ids.iter().position(|i| *i == p))
                    .map(|i| ids[(i + 1) % ids.len()])
                    .or(ids.first().copied());
                if let Some(next) = next {
                    self.click_pane(next, window, cx);
                }
                None
            }
            C::PaneLeft | C::PaneRight | C::PaneUp | C::PaneDown => {
                use replica::beside::Side;
                let side = match cmd {
                    C::PaneLeft => Side::Left,
                    C::PaneRight => Side::Right,
                    C::PaneUp => Side::Up,
                    _ => Side::Down,
                };
                self.focus_beside(side, window, cx);
                None
            }
            C::Zoom => {
                self.toggle_zoom(cx);
                None
            }
            C::PinApp | C::PinProgram => {
                if let Some(text) = name {
                    let pin = if cmd == C::PinApp {
                        workspace_config::edit::NewPin::App(text)
                    } else {
                        workspace_config::edit::NewPin::Run(text)
                    };
                    cx.background_executor()
                        .spawn(async move { pin_to_settings(&pin) })
                        .detach();
                }
                None
            }
            C::ShowPin | C::HidePin => {
                if let (Some(name), Some(window)) = (name, win) {
                    change_pin(self.socket.clone(), name, window, cmd == C::ShowPin);
                }
                None
            }
            C::OpenWindowApp => {
                if let (Some(name), Some(session)) = (name, self.session) {
                    self.run_dream(
                        vec![
                            "app".into(),
                            "launch".into(),
                            name,
                            "--session".into(),
                            format!("${session}"),
                        ],
                        cx,
                    );
                }
                None
            }
            C::ShowView => {
                if let Some(text) = name {
                    let mut args: Vec<String> = vec!["app".into(), "view".into()];
                    args.extend(text.split_whitespace().map(str::to_owned));
                    if let Some(p) = pane {
                        args.extend(["--beside".to_owned(), format!("%{p}")]);
                    }
                    self.run_dream(args, cx);
                }
                None
            }
            C::CloseView => {
                self.forget_state(cx);
                window.remove_window();
                None
            }
            C::KillPane => pane.map(|pane| Kind::KillPane(api::KillPane { pane })),
            C::KillWindow => win.map(|window| Kind::KillWindow(api::KillWindow { window })),
            C::ToggleSidebar => {
                self.toggle_sidebar(cx);
                None
            }
            C::OpenHarness | C::OpenHarnessWindow => {
                // Through this window's place: a host's window starts the
                // host's harness. The new pane takes focus when it shows.
                let beside = pane.filter(|_| cmd == C::OpenHarness);
                self.topology.agent_open(api::AgentOpen {
                    pane: beside,
                    session: if beside.is_none() { self.session } else { None },
                    ..api::AgentOpen::default()
                });
                None
            }
            C::OpenHost => {
                if let Some(name) = name {
                    self.open_host(&name, cx);
                }
                None
            }
            C::ShowHost => {
                if let Some(name) = name {
                    let via = match name.as_str() {
                        "local" => replica::Via::Local,
                        _ => replica::Via::Host(name),
                    };
                    self.switch_place(via, window, cx);
                }
                None
            }
            C::NextPlace => {
                self.step_place(true, window, cx);
                None
            }
            C::PreviousPlace => {
                self.step_place(false, window, cx);
                None
            }
            C::ReconnectHost => {
                if let (Some(name), Some(h)) = (name, self.hosts_feed()) {
                    h.reconnect(&name);
                }
                None
            }
            C::AddHost => None,
            C::EditHost => {
                if let Some(name) = name {
                    self.edit_host(name, window.window_handle(), cx);
                }
                None
            }
            C::RemoveHost => {
                if let Some(name) = name {
                    cx.background_executor()
                        .spawn(async move {
                            if let Some(path) = workspace_config::hosts::hosts_path()
                                && let Err(e) = workspace_config::hosts::remove_host(&path, &name)
                            {
                                eprintln!("dreamer: {e}");
                            }
                        })
                        .detach();
                }
                None
            }
            C::InstallOnHost => {
                if let Some(name) = name {
                    self.install_on_host(&name, cx);
                }
                None
            }
            C::VerifyHost => {
                if let Some(name) = name {
                    self.verify_host(&name, cx);
                }
                None
            }
            C::DisconnectHost => {
                if let (Some(name), Some(h)) = (name, self.hosts_feed()) {
                    h.disconnect(&name);
                }
                None
            }
            C::ToggleDecorations => {
                if let Some(pane) = pane
                    && !self.undecorated.remove(&pane)
                {
                    self.undecorated.insert(pane);
                }
                self.apply_decorations(cx);
                None
            }
            C::OpenPanel => {
                if let Some(path) = name {
                    self.open_panel(&path, window, cx);
                }
                None
            }
            C::ClosePanel => {
                self.close_panel(window, cx);
                None
            }
            C::OpenWebPage => {
                if let Some(url) = name.map(|u| u.trim().to_owned()).filter(|u| !u.is_empty()) {
                    self.topology.web_open(api::WebOpen {
                        url,
                        pane,
                        session: if pane.is_none() { self.session } else { None },
                        ..api::WebOpen::default()
                    });
                }
                None
            }
            C::AddWeb => {
                crate::webcomp::add(cx);
                None
            }
            C::EnvSetup => {
                crate::envview::init();
                None
            }
            C::EnvSave => {
                if let Some(message) = name.as_deref() {
                    crate::envview::save(message);
                }
                None
            }
            // Chosen in the palette's own lists.
            C::EnvChanges | C::EnvRestore | C::EnvApprove => None,
            C::AllowApproval => {
                crate::approvals::answer_first(api::ApprovalDecision::Once, cx);
                None
            }
            C::AlwaysApproval => {
                crate::approvals::answer_first(api::ApprovalDecision::Pane, cx);
                None
            }
            C::DenyApproval => {
                crate::approvals::answer_first(api::ApprovalDecision::Deny, cx);
                None
            }
            // Chosen in the palette's own list.
            C::Theme => None,
            // The app's own commands, dispatched above.
            C::NewOsWindow
            | C::Settings
            | C::About
            | C::Copy
            | C::Paste
            | C::Find
            | C::FontBigger
            | C::FontSmaller
            | C::FontReset
            | C::FullScreen
            | C::Minimize
            | C::ZoomOsWindow
            | C::BringAllToFront
            | C::Quit => None,
            C::Contributed(i) => {
                if let Some(&at) = self.palette_contributed.get(usize::from(i)) {
                    self.run_contributed(at, window, cx);
                }
                None
            }
        };
        if let Some(kind) = action {
            self.topology.act(kind);
        }
        cx.notify();
    }

    /// Zoom the focused pane, or unzoom; the view follows the topology.
    pub(crate) fn toggle_zoom(&mut self, cx: &mut Context<Self>) {
        if let Some(pane) = self.focused {
            self.topology
                .act(api::action::Kind::ZoomPane(api::ZoomPane { pane }));
            cx.notify();
        }
    }

    pub(crate) fn zoomed(&self) -> bool {
        self.active_window().is_some_and(|w| w.zoomed)
    }

    /// Where pane `pane` is drawn in this window now (window coordinates),
    /// and for an app pane the version of its view tree in the frame drawn
    /// last; `None` when this window does not show it. `pane` is a pane of
    /// the local daemon's tmux: a host's window shows none of those (its
    /// pane numbers are the host's).
    pub(crate) fn pane_shown(
        &self,
        pane: u32,
        cx: &gpui::App,
    ) -> Option<(gpui::Bounds<gpui::Pixels>, Option<u64>)> {
        if self.via != replica::Via::Local {
            return None;
        }
        let p = self.visible().into_iter().find(|p| p.id == pane)?;
        let origin = self.origin?;
        let at = *self.placed().get(&p.id)?;
        let bounds = gpui::Bounds::new(
            gpui::point(origin.x + px(at.left), origin.y + px(at.top)),
            gpui::size(px(at.width), px(at.height)),
        );
        let painted = match self.panes.get(&pane)? {
            PaneView::App { view, .. } => Some(view.read(cx).painted),
            PaneView::Terminal(_) | PaneView::Web { .. } => None,
        };
        Some((bounds, painted))
    }

    /// The page pane `pane` shows: a web pane's, or that of an app pane
    /// whose view is a page (a web app).
    pub(crate) fn page_of(&self, pane: u32, cx: &gpui::App) -> Option<Entity<crate::web::WebPane>> {
        // Also a page whose pane is on a tab that is not shown.
        let view = self
            .panes
            .get(&pane)
            .or_else(|| self.hidden.get(&pane).map(|(v, _)| v))?;
        match view {
            PaneView::Web { view, .. } => Some(view.clone()),
            PaneView::App { view, .. } => view.read(cx).root_page(),
            PaneView::Terminal(_) => None,
        }
    }

    /// The page of a web pane on a tab that is not shown, kept loaded
    /// there (see `sync_panes`).
    pub(crate) fn unshown_page(
        &self,
        pane: u32,
        cx: &gpui::App,
    ) -> Option<Entity<crate::web::WebPane>> {
        if self.via != replica::Via::Local || self.panes.contains_key(&pane) {
            return None;
        }
        self.hidden
            .contains_key(&pane)
            .then(|| self.page_of(pane, cx))?
    }

    /// The panes the next-pane command visits: pinned panes only with
    /// `window.pinned_in_navigation`.
    pub(crate) fn navigable(&self) -> Vec<u32> {
        let with_pins = crate::live::with(|l| l.pinned_in_navigation).unwrap_or(false);
        self.pane_ids()
            .into_iter()
            .filter(|id| with_pins || self.pin_of(*id).is_none())
            .collect()
    }

    /// The pin pane `pane` is, if it is one.
    pub(crate) fn pin_of(&self, pane: u32) -> Option<String> {
        self.current
            .as_ref()?
            .panes
            .iter()
            .find(|p| p.id == pane)?
            .pin
            .clone()
    }

    /// Run `dream ARGS` (beside this program) for this daemon, off the UI
    /// thread; a failure is logged.
    fn run_dream(&self, args: Vec<String>, cx: &mut Context<Self>) {
        let dream = std::env::current_exe()
            .ok()
            .map(|e| e.with_file_name("dream"))
            .filter(|p| p.exists())
            .unwrap_or_else(|| PathBuf::from("dream"));
        let daemon = self.daemon_args.clone();
        cx.background_executor()
            .spawn(async move {
                match std::process::Command::new(&dream)
                    .args(&args)
                    .args(&daemon)
                    .stdin(std::process::Stdio::null())
                    .output()
                {
                    Ok(o) if o.status.success() => {}
                    Ok(o) => eprintln!(
                        "dreamer: dream {}: {}",
                        args.join(" "),
                        String::from_utf8_lossy(&o.stderr).trim()
                    ),
                    Err(e) => eprintln!("dreamer: {}: {e}", dream.display()),
                }
            })
            .detach();
    }

    pub(crate) fn pane_ids(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self.panes.keys().copied().collect();
        v.sort_unstable();
        v
    }

    pub(crate) fn pane_shell(&self, pane: u32) -> Option<Entity<Shell>> {
        self.panes.get(&pane).and_then(|p| p.shell().cloned())
    }

    pub(crate) fn topology(&self) -> Option<&api::Topology> {
        self.current.as_ref()
    }

    /// Remember where the arrangements are kept, this window's key there,
    /// and the entry it was opened from (none for a new window). The entry
    /// stays in the store until this window saves its own.
    pub(crate) fn with_state(
        &mut self,
        store: Option<Arc<DesktopStore>>,
        key: u64,
        saved: Option<DesktopState>,
    ) {
        self.sidebar = saved.as_ref().is_some_and(|s| s.sidebar);
        self.bounds = saved.as_ref().and_then(|s| s.bounds);
        if let (Some(store), Some(s)) = (&store, &saved) {
            store.set(key, s.clone());
        }
        self.saved = saved;
        self.store = store;
        self.state_key = key;
    }

    /// The arrangement as it is now; none while a new session is awaited.
    fn snapshot(&self) -> Option<DesktopState> {
        let t = self.current.as_ref()?;
        if self.opening != Opening::Ready {
            return None;
        }
        let session = t.sessions.iter().find(|s| Some(s.id) == self.session);
        Some(DesktopState {
            endpoint: t.endpoint.clone(),
            incarnation: t.incarnation,
            session_id: session.map(|s| s.id),
            session_name: session.map(|s| s.name.clone()),
            sidebar: self.sidebar,
            bounds: self.bounds,
            host: self.via.host().map(str::to_owned),
        })
    }

    /// This window was closed: it is not opened again at the next launch
    /// (unless it was the last one). Written off the UI thread.
    pub(crate) fn forget_state(&self, cx: &mut gpui::App) {
        forget(self.store.clone(), self.state_key, cx);
    }

    /// Save the arrangement off the UI thread, one write at a time: the
    /// writer takes the latest state when it writes, and writes again if
    /// it changed meanwhile, so an older state never lands last.
    fn save_state(&mut self, cx: &mut Context<Self>) {
        self.save_dirty = true;
        if self.saving || self.store.is_none() {
            return;
        }
        self.saving = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(50))
                    .await;
                let Ok(next) = this.update(cx, |ws, _| {
                    ws.save_dirty = false;
                    let store = ws.store.clone()?;
                    store.set(ws.state_key, ws.snapshot()?);
                    Some(store)
                }) else {
                    return;
                };
                // The store writes every window's entry, one write at a
                // time, so windows saving at once keep each other's.
                if let Some(store) = next {
                    cx.background_spawn(async move {
                        let _ = store.save();
                    })
                    .await;
                }
                let again = this.update(cx, |ws, _| {
                    if ws.save_dirty {
                        true
                    } else {
                        ws.saving = false;
                        false
                    }
                });
                if !matches!(again, Ok(true)) {
                    return;
                }
            }
        })
        .detach();
    }

    pub(crate) fn window_moved(&mut self, bounds: [f32; 4], cx: &mut Context<Self>) {
        if self.bounds != Some(bounds) {
            self.bounds = Some(bounds);
            self.save_state(cx);
        }
    }

    /// Show another session in this window.
    pub(crate) fn switch_session(
        &mut self,
        session: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session == Some(session) {
            return;
        }
        self.session = Some(session);
        self.focused = None;
        if let Some(t) = self.current.clone() {
            self.update_topology(t, window, cx);
        }
        self.save_state(cx);
    }

    pub(crate) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar = !self.sidebar;
        self.follow_hosts(cx);
        self.save_state(cx);
        cx.notify();
    }

    /// Keep a hosts feed, and redraw on news.
    fn follow_hosts(&mut self, cx: &mut Context<Self>) {
        if self.hosts.is_some() {
            return;
        }
        let Ok(feed) = replica::hosts::HostsFeed::start(self.socket.clone()) else {
            return;
        };
        let feed = Arc::new(feed);
        self.hosts = Some(feed.clone());
        cx.spawn(async move |ws, cx| {
            while feed.wake.recv().await.is_ok() {
                let alive = ws.update(cx, |ws, cx| {
                    // A newer feed replaced this one.
                    let current = ws.hosts.as_ref().is_some_and(|h| Arc::ptr_eq(h, &feed));
                    cx.notify();
                    current
                });
                if !matches!(alive, Ok(true)) {
                    return;
                }
            }
        })
        .detach();
    }

    /// The hosts feed, starting one for a single command if the sidebar
    /// has none.
    fn hosts_feed(&mut self) -> Option<Arc<replica::hosts::HostsFeed>> {
        if let Some(h) = &self.hosts {
            return Some(h.clone());
        }
        replica::hosts::HostsFeed::start(self.socket.clone())
            .ok()
            .map(Arc::new)
    }

    /// A visible first connection to a host: a local tmux window running
    /// `dream hosts verify NAME`, so SSH's questions (an unknown host key,
    /// a passphrase) are asked in an ordinary pane and answered by the
    /// user. Dreamer never answers them. Only from a local window: a host's
    /// window would open it on the host.
    pub(crate) fn verify_host(&mut self, name: &str, cx: &mut Context<Self>) {
        self.host_terminal(name, &["verify"], cx);
    }

    /// Install this version's server on a host, in a local tmux window
    /// that shows the plan and asks before installing.
    pub(crate) fn install_on_host(&mut self, name: &str, cx: &mut Context<Self>) {
        // `upgrade` installs where nothing is, and restarts an older daemon.
        self.host_terminal(name, &["upgrade"], cx);
    }

    /// A local tmux window running `dream hosts <what> NAME --wait`.
    fn host_terminal(&mut self, name: &str, what: &[&str], cx: &mut Context<Self>) {
        if self.via != replica::Via::Local {
            return;
        }
        let Some(session) = self.session else { return };
        let dream = std::env::current_exe()
            .ok()
            .map(|e| e.with_file_name("dream"))
            .filter(|p| p.exists())
            .map_or_else(|| "dream".to_owned(), |p| p.display().to_string());
        self.topology
            .act(api::action::Kind::NewWindow(api::NewWindow {
                session,
                name: Some(format!("{} {name}", what.first().copied().unwrap_or("ssh"))),
                argv: [dream, "hosts".into()]
                    .into_iter()
                    .chain(what.iter().map(|w| (*w).to_owned()))
                    .chain([name.to_owned(), "--wait".into()])
                    .collect(),
                cwd: None,
            }));
        cx.notify();
    }

    /// Open a window on a host's tmux, connecting the host first unless it
    /// is live.
    pub(crate) fn open_host(&mut self, name: &str, cx: &mut Context<Self>) {
        let launch = client::Launch::new(self.daemon_args.clone());
        replica::hosts::connect_once(launch.clone(), name.to_owned());
        if let Err(e) = open_via(
            cx,
            launch,
            replica::Via::Host(name.to_owned()),
            None,
            Vec::new(),
            Start::Saved(None),
        )
        .map(drop)
        {
            eprintln!("dreamer: {e}");
        }
    }

    /// Whether the place strip is drawn. It is the title bar on macOS and
    /// on a window with no decorations; under a system title bar it shows
    /// only when there is somewhere else to go.
    fn place_strip_shown(&self) -> bool {
        let bare = crate::live::with(|l| l.decorations).unwrap_or_default()
            == workspace_config::Decorations::None;
        cfg!(target_os = "macos") || bare || !self.hosts_shown().is_empty()
    }

    /// The sessions a window can show.
    fn sessions(&self) -> Vec<api::Session> {
        self.current
            .as_ref()
            .map(|t| t.sessions.clone())
            .unwrap_or_default()
    }

    /// The hosts the local daemon knows, as last read.
    fn host_list(&self) -> Vec<api::HostStatus> {
        self.hosts
            .as_ref()
            .and_then(|f| f.list())
            .map(|l| l.hosts)
            .unwrap_or_default()
    }

    /// The hosts the place strip shows: the ones this machine is connected
    /// to, is connecting to, or tried and could not reach (so what one
    /// needs is said), and the one in view whatever its state. A profile
    /// nobody connected is in the sidebar and the palette, not here.
    fn hosts_shown(&self) -> Vec<api::HostStatus> {
        self.host_list()
            .into_iter()
            .filter(|h| {
                let state =
                    api::LinkState::try_from(h.state).unwrap_or(api::LinkState::Unspecified);
                self.via.host() == Some(h.name.as_str())
                    || matches!(
                        state,
                        api::LinkState::Live | api::LinkState::Connecting | api::LinkState::Failed
                    )
            })
            .collect()
    }

    /// The place strip's tabs: this machine and the hosts it is connected
    /// to ([`Workspace::hosts_shown`]), and nothing else; with no host,
    /// none. A click shows that place in this window; with Cmd (Ctrl on
    /// Linux) held, a host opens in a window of its own.
    fn place_tabs(&self, t: crate::theme::Theme, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let mut out: Vec<gpui::AnyElement> = Vec::new();
        // The place shown is a filled tab, as a selected item is anywhere
        // on the system, over a line in its own colour: the accent for
        // this machine, the host's colour for a host.
        let tab = |id: gpui::ElementId, here: bool, host: Option<&str>, machine: bool| {
            div()
                .id(id)
                .flex()
                .flex_row()
                .items_center()
                .gap_1()
                .px_2()
                .mt(px(2.0))
                .rounded_t(px(5.0))
                .border_b_2()
                .border_color(if here {
                    c(t.place(host).0)
                } else {
                    gpui::transparent_black().into()
                })
                // A machine is filled; its session, one level down, only
                // has the line.
                .when(here && machine, |d| d.bg(c(t.selected)))
                .text_color(if here { c(t.text) } else { c(t.muted) })
                .hover(|s| s.text_color(c(t.text)))
                // A tab press is not a window drag.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        };
        let hosts = self.hosts_shown();
        if !hosts.is_empty() {
            out.push(
                tab(
                    "place-local".into(),
                    self.via == replica::Via::Local,
                    None,
                    true,
                )
                // This machine by its name, marked in its colour.
                .child(div().text_color(c(t.place(None).0)).child("●"))
                .child(this_machine())
                .on_click(
                    cx.listener(|ws, _, window, cx| {
                        ws.switch_place(replica::Via::Local, window, cx)
                    }),
                )
                .into_any_element(),
            );
        }
        for (i, h) in hosts.into_iter().enumerate() {
            let mut look = host_look(&h, &t);
            // A live host's mark is in the host's own colour, the one its
            // window is drawn in.
            if look.word.is_none() && look.needs.is_none() && look.mark == "●" {
                look.color = t.place(Some(h.name.as_str())).0;
            }
            let here = self.via.host() == Some(h.name.as_str());
            let name = h.name.clone();
            let needs = look.needs;
            out.push(
                tab(("place-host", i).into(), here, Some(h.name.as_str()), true)
                    .child(div().text_color(c(look.color)).child(look.mark))
                    .child(h.name.clone())
                    .children(look.word.map(|w| div().text_color(c(t.faint)).child(w)))
                    .on_click(cx.listener(move |ws, ev: &gpui::ClickEvent, window, cx| {
                        let local = ws.via == replica::Via::Local;
                        match needs {
                            Some(Needs::Verify) if local => ws.verify_host(&name, cx),
                            Some(Needs::Install) if local => ws.install_on_host(&name, cx),
                            _ if ev.modifiers().platform => ws.open_host(&name, cx),
                            _ => ws.switch_place(replica::Via::Host(name.clone()), window, cx),
                        }
                    }))
                    .into_any_element(),
            );
        }
        out
    }

    /// The only session's name at the start of the bottom strip: plain
    /// text, never a tab. A double click names it and a right click opens
    /// its menu; a click alone does nothing, as there is nothing else to
    /// show.
    fn session_label(
        &self,
        s: &api::Session,
        t: crate::theme::Theme,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let id = s.id;
        if matches!(
            self.rename.as_ref().map(|r| r.what),
            Some(crate::rename::What::Session(n)) if n == id
        ) {
            return self.rename_field(&t, cx).into_any_element();
        }
        // A double click names it, where it is.
        let click = cx.listener(move |ws, ev: &gpui::ClickEvent, window, cx| {
            if ev.click_count() == 2 {
                ws.start_rename(crate::rename::What::Session(id), window, cx);
            }
        });
        // A right click: what can be done with it.
        let menu = cx.listener(move |ws, ev: &MouseDownEvent, window, cx| {
            ws.switch_session(id, window, cx);
            ws.open_menu(MenuFor::Session(id), ev.position, cx);
            cx.stop_propagation();
        });
        div()
            .id(("place-session", id as usize))
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .pl_2()
            .text_color(c(t.muted))
            .hover(|d| d.text_color(c(t.text)))
            .child(s.name.clone())
            // Then the windows.
            .child(div().text_color(c(t.faint)).child("›"))
            .on_mouse_down(MouseButton::Right, menu)
            .on_click(click)
            .into_any_element()
    }

    /// Show the place after (or before) this one in this window, in the
    /// place strip's order: this machine, then each host; around at the
    /// ends. Nothing with no host.
    fn step_place(&mut self, next: bool, window: &mut Window, cx: &mut Context<Self>) {
        let names: Vec<String> = self.hosts_shown().into_iter().map(|h| h.name).collect();
        if let Some(via) = place_after(&self.via, &names, next) {
            self.switch_place(via, window, cx);
        }
    }

    /// Show another place in this window: this machine's tmux, or a host's
    /// (connected first unless it is live). The window keeps its position
    /// and its entry in the saved arrangement; its panes, feeds and
    /// session are those of the new place.
    pub(crate) fn switch_place(
        &mut self,
        via: replica::Via,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if via == self.via {
            return;
        }
        let launch = client::Launch::new(self.daemon_args.clone());
        if let replica::Via::Host(name) = &via {
            replica::hosts::connect_once(launch.clone(), name.clone());
        }
        let socket = self.socket.clone();
        let daemon_args = self.daemon_args.clone();
        let (store, key) = (self.store.clone(), self.state_key);
        let saved = DesktopState {
            sidebar: self.sidebar,
            bounds: self.bounds,
            host: via.host().map(str::to_owned),
            ..DesktopState::default()
        };
        let any = window.window_handle();
        // Replacing the window's root from inside its own update would
        // drop this entity while it is borrowed.
        window.defer(cx, move |window, cx| {
            let topology = match TopologyFeed::start_via(socket.clone(), via.clone(), Some(launch))
            {
                Ok(t) => Arc::new(t),
                Err(e) => {
                    eprintln!("dreamer: cannot follow the tmux topology: {e}");
                    return;
                }
            };
            let feed = topology.clone();
            let local = via == replica::Via::Local;
            let services = socket.clone();
            let via_for_keys = via.clone();
            let ws = window.replace_root(cx, |window, cx| {
                Workspace::fresh(
                    cx,
                    window,
                    feed,
                    socket,
                    daemon_args,
                    via,
                    store,
                    key,
                    Some(saved),
                )
            });
            let focus = ws.read(cx).focus.clone();
            window.focus(&focus, cx);
            follow_topology(any, ws, topology, cx);
            if local {
                local_services(any, services, cx);
            } else {
                tmux_keys(&services, &via_for_keys, cx);
            }
        });
    }

    /// The sidebar's hosts: each with its state; a click opens a window on
    /// it (connecting first). Nothing when the daemon knows no hosts.
    /// Installed packages' sidebar entries, and what was refused.
    fn apps_section(
        &self,
        t: crate::theme::Theme,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let snap = &self.contributed;
        let entries: Vec<(String, String, String)> = snap
            .packages
            .iter()
            .flat_map(|p| {
                p.manifest.contributes.sidebar.iter().map(|e| {
                    (
                        format!("{}.{}", p.manifest.id, e.id),
                        e.title.clone(),
                        p.manifest_path.display().to_string(),
                    )
                })
            })
            .collect();
        if entries.is_empty() && snap.problems.is_empty() {
            return Vec::new();
        }
        let mut out = vec![
            div()
                .pt_2()
                .text_color(c(t.faint))
                .child("Apps")
                .into_any_element(),
        ];
        for (i, (_, title, path)) in entries.into_iter().enumerate() {
            out.push(
                div()
                    .id(("app-entry", i))
                    .px_2()
                    .rounded_sm()
                    .text_color(c(t.muted))
                    .child(title)
                    .on_click(
                        cx.listener(move |ws, _, window, cx| ws.open_panel(&path, window, cx)),
                    )
                    .into_any_element(),
            );
        }
        for p in &snap.problems {
            out.push(
                div()
                    .px_2()
                    .text_color(c(t.danger))
                    .child(p.clone())
                    .into_any_element(),
            );
        }
        out
    }

    fn hosts_section(
        &self,
        t: crate::theme::Theme,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let Some(feed) = &self.hosts else {
            return Vec::new();
        };
        let list = feed.list().unwrap_or_default();
        let error = feed.error();
        if list.hosts.is_empty() && error.is_none() {
            return Vec::new();
        }
        let mut out: Vec<gpui::AnyElement> = vec![
            div()
                .text_color(c(t.faint))
                .child("Hosts")
                .into_any_element(),
        ];
        for (i, h) in list.hosts.into_iter().enumerate() {
            let state = api::LinkState::try_from(h.state).unwrap_or(api::LinkState::Unspecified);
            let (mark, color, word) = match state {
                api::LinkState::Live => ("●", t.accent, "live".to_owned()),
                api::LinkState::Connecting => ("◐", t.warning, "connecting".to_owned()),
                api::LinkState::Failed => (
                    "○",
                    t.danger,
                    match h.next_retry_unix_ms {
                        Some(_) => format!("retrying ({})", h.attempts),
                        None => api::HostFailure::try_from(h.failure)
                            .map_or("failed".into(), |f| f.name().replace('_', " ")),
                    },
                ),
                api::LinkState::Closed => ("○", t.faint, "disconnected".to_owned()),
                api::LinkState::Unspecified => ("○", t.faint, "not connected".to_owned()),
            };
            let here = self.via.host() == Some(h.name.as_str());
            let name = h.name.clone();
            // A host that failed on authentication or its host key needs
            // the user's answer: a click opens the visible connection.
            // A host whose server is missing or does not match: a click
            // installs this version's server there, after review.
            let failure = (h.state == api::LinkState::Failed as i32
                && self.via == replica::Via::Local)
                .then(|| api::HostFailure::try_from(h.failure).ok())
                .flatten();
            let needs_user = matches!(
                failure,
                Some(api::HostFailure::Auth | api::HostFailure::HostKey)
            );
            let needs_install = matches!(
                failure,
                Some(api::HostFailure::NotInstalled | api::HostFailure::Incompatible)
            );
            let word = if needs_user {
                format!("{word}: click to verify")
            } else if needs_install {
                format!("{word}: click to install")
            } else {
                word
            };
            out.push(
                div()
                    .id(("host", i))
                    .px_2()
                    .rounded_sm()
                    .flex()
                    .flex_row()
                    .gap_1()
                    .when(here, |d| d.bg(c(t.selected)))
                    .child(div().text_color(c(color)).child(mark))
                    .child(div().text_color(c(t.text)).child(h.name.clone()))
                    .child(div().text_color(c(t.faint)).child(word))
                    .on_click(cx.listener(move |ws, ev: &gpui::ClickEvent, window, cx| {
                        if needs_user {
                            ws.verify_host(&name, cx);
                        } else if needs_install {
                            ws.install_on_host(&name, cx);
                        } else if ev.modifiers().platform {
                            ws.open_host(&name, cx);
                        } else {
                            ws.switch_place(replica::Via::Host(name.clone()), window, cx);
                        }
                    }))
                    .into_any_element(),
            );
        }
        if let Some(e) = error {
            out.push(div().text_color(c(t.danger)).child(e).into_any_element());
        }
        out
    }

    /// The tmux mode a pane is in (copy-mode, ...), which Dreamer does not
    /// draw.
    pub(crate) fn pane_mode(&self, pane: u32) -> Option<String> {
        self.current
            .as_ref()?
            .panes
            .iter()
            .find(|p| p.id == pane)?
            .mode
            .clone()
    }

    /// The attach command for the shown session and a window of it.
    pub(crate) fn attach_for(&self, window: Option<u32>) -> Option<crate::fallback::Attach> {
        // A host's tmux is not reachable with a local tmux command.
        if self.via != replica::Via::Local {
            return None;
        }
        let server = crate::live::with(|l| l.tmux_server.clone()).unwrap_or_default();
        Some(crate::fallback::attach_command(
            &self.daemon_args,
            &server,
            self.session?,
            window,
        ))
    }

    /// The command, a Copy button, and (when configured) Open in terminal.
    fn fallback_ui(
        &self,
        t: crate::theme::Theme,
        id: usize,
        attach: crate::fallback::Attach,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let copy = attach.display.clone();
        let launch = crate::live::with(|l| l.fallback.clone())
            .and_then(|t| crate::fallback::launch_argv(&t, &attach));
        // The command on a line of its own, wrapped rather than cut at the
        // pane's edge, with the buttons below it.
        let copy_button = div()
            .id(("fallback-copy", id))
            .px_1()
            .rounded_sm()
            .bg(c(t.selected))
            .child("Copy")
            .on_click(cx.listener(move |_, _, _, cx| crate::clip::write(cx, copy.clone())));
        let open_button = launch.map(|argv| {
            div()
                .id(("fallback-open", id))
                .px_1()
                .rounded_sm()
                .bg(c(t.selected))
                .child("Open in terminal")
                .on_click(cx.listener(move |_, _, _, cx| {
                    let argv = argv.clone();
                    // Exact argv, never a shell string; off the UI thread.
                    cx.background_spawn(async move {
                        if let Some((program, args)) = argv.split_first() {
                            let _ = std::process::Command::new(program).args(args).spawn();
                        }
                    })
                    .detach();
                }))
        });
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .w_full()
                    .px_1()
                    .bg(c(t.surface))
                    .font_family(term_font().family)
                    .child(attach.display.clone()),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .items_center()
                    .child(copy_button)
                    .children(open_button),
            )
    }

    /// Windows in the session shown: the tabs.
    pub(crate) fn tab_count(&self) -> usize {
        match (&self.current, self.session) {
            (Some(t), Some(s)) => t.windows.iter().filter(|w| w.sessions.contains(&s)).count(),
            _ => 0,
        }
    }

    pub(crate) fn session_name(&self) -> Option<String> {
        let t = self.current.as_ref()?;
        t.sessions
            .iter()
            .find(|s| Some(s.id) == self.session)
            .map(|s| s.name.clone())
    }

    /// The window the session shows now, if the topology has one.
    fn active_window(&self) -> Option<&api::Window> {
        let t = self.current.as_ref()?;
        let s = t.sessions.iter().find(|s| Some(s.id) == self.session)?;
        if let Some((w, at)) = self.selecting
            && at.elapsed() < SELECT_GRACE
            && let Some(w) = t
                .windows
                .iter()
                .find(|x| x.id == w && x.sessions.contains(&s.id))
        {
            return Some(w);
        }
        t.windows.iter().find(|w| Some(w.id) == s.active_window)
    }

    /// The panes drawn now: all of the active window's panes, or only its
    /// active pane when zoomed. Empty for an unsupported layout.
    fn visible(&self) -> Vec<api::Pane> {
        let (Some(t), Some(w)) = (self.current.as_ref(), self.active_window()) else {
            return Vec::new();
        };
        if !w.layout_supported {
            return Vec::new();
        }
        t.panes
            .iter()
            .filter(|p| p.window == w.id && (!w.zoomed || Some(p.id) == w.active_pane))
            .cloned()
            .collect()
    }

    /// Take a newer topology and follow it: views for newly visible panes,
    /// none for panes no longer shown (their feeds stop with them).
    pub(crate) fn update_topology(
        &mut self,
        t: api::Topology,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The tmux server this window's session ran in has ended: its last
        // shell exited, or the server was stopped. The daemon starts its
        // own server again with a new session, and this window does not
        // move on to that as if nothing happened: it closes, as a terminal
        // does when its shell exits.
        if server_ended(self.current.as_ref(), &t) {
            self.forget_state(cx);
            window.remove_window();
            return;
        }
        // The place strip shows the hosts.
        if self.hosts.is_none() {
            self.follow_hosts(cx);
        }
        // A message of tmux's that was over a pane and is gone (typing
        // leaves its mode): its last line stays in the strip for a while.
        if let Some(said) = tmux_said(&self.visible(), &t) {
            self.say(said, TMUX_SAID, cx);
        }
        if let Opening::Pane(pane, since) = self.opening {
            // A new window: the new session, once the topology has it.
            if let Some(s) = session_of_pane(&t, pane) {
                self.session = Some(s);
                self.opening = Opening::Ready;
                self.restored = true;
                self.save_state(cx);
            } else if since.elapsed() >= OPENING_GRACE {
                self.opening = Opening::Ready;
            }
        }
        if self.opening != Opening::Ready {
            // Waiting for the new session: show none rather than another.
        } else if !self.restored {
            // The first topology: the saved session, by id only for the same
            // server incarnation, else by name (never reopen a
            // stale id from another server epoch).
            let sessions: Vec<(u32, &str)> =
                t.sessions.iter().map(|s| (s.id, s.name.as_str())).collect();
            self.session = workspace_config::desktop_state::choose_session(
                self.saved.as_ref(),
                &t.endpoint,
                t.incarnation,
                &sessions,
            );
            self.restored = true;
        } else if self
            .session
            .is_none_or(|s| !t.sessions.iter().any(|x| x.id == s))
        {
            self.session = t.sessions.first().map(|s| s.id);
        }
        let first_save = self.current.is_none();
        // tmux confirmed the clicked tab, or the grace ran out: from here
        // on its own active window is shown.
        if let Some((w, at)) = self.selecting {
            let confirmed = t
                .sessions
                .iter()
                .find(|s| Some(s.id) == self.session)
                .is_some_and(|s| s.active_window == Some(w));
            if confirmed || at.elapsed() >= SELECT_GRACE {
                self.selecting = None;
            }
        }
        self.current = Some(t);
        self.regain_size(cx);
        self.sync_panes(window, cx);
        self.follow_active(window, cx);
        self.follow_decorations(window, cx);
        self.follow_contributions(window, cx);
        self.check_tmux_hint(cx);
        if first_save {
            // Record the server incarnation the session id now belongs to.
            self.save_state(cx);
        }
        cx.notify();
    }

    /// A view for pane `p`: its app, drawn natively, when its program is a
    /// registered app host; otherwise its terminal.
    fn open_pane(
        &self,
        p: &api::Pane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<PaneView> {
        let pane = p.id;
        if let Some(url) = web_drawn(p, &self.via) {
            let (url, ws) = (url.to_owned(), cx.entity().downgrade());
            let kept = (p.title.clone(), p.web_scroll_x, p.web_scroll_y);
            let host = self.via.host().map(str::to_owned);
            let port = workspace_config::browser::loopback_port(&url);
            let socket = self.socket.clone();
            let view = cx.new(|cx| {
                let mut w = crate::web::WebPane::new(pane, url.clone(), kept, None, ws, window, cx);
                if let Some(host) = host {
                    w.reach_from(host, port, socket, cx);
                }
                w
            });
            return Some(PaneView::Web { view, url });
        }
        if let Some((instance, shows)) = app_drawn(p, &self.via) {
            let (instance, shows) = (instance.to_owned(), shows.map(str::to_owned));
            let socket = self.socket.clone();
            let via = self.via.clone();
            let ws = cx.entity().downgrade();
            let view = cx.new(|cx| {
                crate::panel::AppPanel::follow(
                    pane,
                    instance.clone(),
                    shows.clone(),
                    socket,
                    via,
                    ws,
                    cx,
                )
            });
            return Some(PaneView::App {
                view,
                instance,
                shows,
            });
        }
        let feed = Feed::start_frames(
            self.socket.clone(),
            self.via.clone(),
            Some(pane),
            None,
            crate::live::frames(),
        )
        .ok()
        .map(Arc::new);
        let frame = load_frame(b"").ok()?;
        let shell = cx.new(|cx| Shell::new(cx, Smoke::Off, frame, feed.clone(), true));
        if let Some(feed) = feed {
            let any = window.window_handle();
            let weak = shell.downgrade();
            cx.spawn(async move |_, cx| {
                while feed.wake.recv().await.is_ok() {
                    let alive = cx.update_window(any, |_, window, cx| {
                        weak.update(cx, |s, cx| s.take_feed(window, cx)).is_ok()
                    });
                    if !matches!(alive, Ok(true)) {
                        return;
                    }
                }
            })
            .detach();
        }
        Some(PaneView::Terminal(shell))
    }

    /// Move keyboard focus to `pane`, and tell the panes' programs (focus
    /// reports, and which window the daemon addresses clipboard writes to).
    fn set_focus(&mut self, pane: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        if pane == self.focused {
            return;
        }
        let report = |id: Option<u32>, gained: bool, cx: &mut Context<Self>| {
            if let Some(shell) = id.and_then(|i| self.panes.get(&i)?.shell())
                && let Some(feed) = shell.read(cx).feed.clone()
            {
                feed.send(api::terminal_input::Event::Focus(api::FocusInput {
                    gained,
                }));
            }
        };
        report(self.focused, false, cx);
        // The pane left may be hidden already (another window is shown).
        let left = self.focused.and_then(|f| {
            self.panes
                .get(&f)
                .or_else(|| self.hidden.get(&f).map(|(view, _)| view))
        });
        for page in left.map(|v| v.pages(cx)).unwrap_or_default() {
            page.read(cx).release_focus();
        }
        // A question of tmux's is answered by the pane that has the keys:
        // one left open in the pane the keys leave is over, as tmux's own
        // is when its client goes. Once that pane is done with what moved
        // the focus.
        if let Some(left) = left.filter(|v| v.question(cx).is_some()).cloned() {
            cx.defer(move |cx| left.drop_question(cx));
        }
        self.focused = pane;
        if let Some(p) = pane {
            self.recent.retain(|r| *r != p);
            self.recent.insert(0, p);
            self.recent.truncate(RECENT_PANES);
        }
        report(pane, true, cx);
        // Keys belong to the pane they are typed on again.
        crate::prefix::focus_moved(&self.via);
        if let Some(web) = pane.and_then(|p| self.panes.get(&p)?.web_pane()) {
            // A page has the keys: a mode of tmux's ends here.
            crate::prefix::leave(&self.via);
            web.read(cx).take_focus();
        }
        if let Some(view) = pane.and_then(|p| self.panes.get(&p)) {
            let handle = view.focus(cx);
            window.focus(&handle, cx);
        }
    }

    /// tmux selected another pane of the shown window (`select-pane` from
    /// any client, or the prefix and an arrow typed here, in a terminal or
    /// an app pane): focus follows it, as it would in tmux.
    fn follow_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.active_window().and_then(|w| w.active_pane);
        if active == self.tmux_active {
            return;
        }
        self.tmux_active = active;
        if let Some(a) = active.filter(|a| self.panes.contains_key(a)) {
            self.set_focus(Some(a), window, cx);
        }
    }

    /// A web pane's page took focus (a click in it): it becomes the
    /// focused pane, here and in tmux.
    #[cfg_attr(not(feature = "web"), allow(dead_code))]
    pub(crate) fn page_focused(&mut self, pane: u32, window: &mut Window, cx: &mut Context<Self>) {
        // A page of a pane that is not shown took the keys by itself (it
        // loaded again while another window was up): nobody can type into
        // it, so the window's own view takes them back.
        if let Some((view, _)) = self.hidden.get(&pane) {
            for page in view.pages(cx) {
                page.read(cx).release_focus();
            }
            return;
        }
        let clicked = self
            .panes
            .get(&pane)
            .map(|v| v.pages(cx))
            .unwrap_or_default()
            .into_iter()
            .find(|w| w.read(cx).page_has_focus());
        let Some(page) = clicked else { return };
        if self.focused != Some(pane) {
            self.click_pane(pane, window, cx);
        }
        // An app's page among its other nodes: the keys stay with it.
        let focus = page.read(cx).focus.clone();
        if !focus.is_focused(window) {
            window.focus(&focus, cx);
        }
    }

    /// A click on a pane: focus it here and make it tmux's active pane.
    pub(crate) fn click_pane(&mut self, pane: u32, window: &mut Window, cx: &mut Context<Self>) {
        self.set_focus(Some(pane), window, cx);
        self.topology
            .act(api::action::Kind::SelectPane(api::SelectPane { pane }));
        cx.notify();
    }

    /// Focus the pane on `side` of the focused one, here and in tmux, as
    /// a click in it would. At the window's edge nothing moves. From a
    /// zoomed pane the pane beside it in the layout is selected, which
    /// ends the zoom, as tmux's own prefix and an arrow do; focus follows
    /// once tmux shows the panes again.
    pub(crate) fn focus_beside(
        &mut self,
        side: replica::beside::Side,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(next) = self.beside(side) else {
            return;
        };
        if self.panes.contains_key(&next) {
            self.click_pane(next, window, cx);
        } else {
            self.topology
                .act(api::action::Kind::SelectPane(api::SelectPane {
                    pane: next,
                }));
        }
    }

    /// The pane on `side` of the focused one in the window shown: one a
    /// person moves to with the keyboard (see [`Self::navigable`]).
    pub(crate) fn beside(&self, side: replica::beside::Side) -> Option<u32> {
        let (t, w) = (self.current.as_ref()?, self.active_window()?);
        if !w.layout_supported {
            return None;
        }
        let with_pins = crate::live::with(|l| l.pinned_in_navigation).unwrap_or(false);
        let from = t.panes.iter().find(|p| Some(p.id) == self.focused)?;
        // Zoomed, tmux reports the pane as the whole window.
        let from = if w.zoomed {
            replica::beside::unzoomed(from, w, &t.panes)
        } else {
            from.clone()
        };
        let panes: Vec<api::Pane> = t
            .panes
            .iter()
            .filter(|p| p.window == w.id && (with_pins || p.pin.is_none()))
            .cloned()
            .collect();
        replica::beside::beside(&from, side, &panes, &self.recent)
    }

    /// The session's windows (tabs) by index, and the active one.
    pub(crate) fn tabs(&self) -> (Vec<u32>, Option<u32>) {
        let mut tabs: Vec<&api::Window> = match (&self.current, self.session) {
            (Some(t), Some(s)) => t
                .windows
                .iter()
                .filter(|w| w.sessions.contains(&s))
                .collect(),
            _ => Vec::new(),
        };
        tabs.sort_by_key(|w| w.index);
        (
            tabs.iter().map(|w| w.id).collect(),
            self.active_window().map(|w| w.id),
        )
    }

    /// Views for the panes shown now; hidden ones keep theirs for a while.
    fn sync_panes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let visible = self.visible();
        // Panes no longer shown keep their views for a while (hidden);
        // panes that no longer exist lose them.
        let exists = |id: &u32, t: &Option<api::Topology>| {
            t.as_ref()
                .is_some_and(|t| t.panes.iter().any(|p| p.id == *id))
        };
        let gone: Vec<u32> = self
            .panes
            .keys()
            .copied()
            .filter(|id| !visible.iter().any(|p| p.id == *id))
            .collect();
        let now = std::time::Instant::now();
        for id in gone {
            if let Some(view) = self.panes.remove(&id) {
                // A page that has the keys gives them back before its pane
                // is hidden: a hidden page that kept them would take every
                // key typed in the window shown next.
                for page in view.pages(cx) {
                    page.read(cx).release_focus();
                }
                if exists(&id, &self.current) {
                    self.hidden.insert(id, (view, now));
                }
            }
        }
        let current = self.current.clone();
        // Whether this window's host loads its pages through itself, as
        // the hosts feed last said. (A view asks the daemon itself before
        // it loads anything; this only decides whether a view is kept.)
        let through = self.via.host().is_some_and(|h| {
            self.host_list()
                .iter()
                .any(|s| s.name == h && s.pages_through_host)
        });
        // A view that no longer fits its pane goes: the pane's program
        // became an app host, or its app went away.
        let fits = |id: &u32, view: &PaneView| {
            current
                .as_ref()
                .and_then(|t| t.panes.iter().find(|p| p.id == *id))
                .is_some_and(|p| {
                    let page = web_drawn(p, &self.via);
                    app_drawn(p, &self.via) == view.app()
                        && page.is_some() == view.web().is_some()
                        && page.and_then(|u| forwarded(u, &self.via, through))
                            == view.web().and_then(|u| forwarded(u, &self.via, through))
                })
        };
        // A web pane's address in tmux changed: its page follows (it
        // loads the new one, unless that is its own report coming back).
        for (id, view) in self
            .panes
            .iter_mut()
            .chain(self.hidden.iter_mut().map(|(id, (v, _))| (id, v)))
        {
            let now = current
                .as_ref()
                .and_then(|t| t.panes.iter().find(|p| p.id == *id))
                .and_then(|p| web_drawn(p, &self.via));
            // A page that moves to another forwarded port gets a new view
            // (and forward) instead.
            if let (PaneView::Web { view, url }, Some(now)) = (view, now)
                && url != now
                && forwarded(url, &self.via, through) == forwarded(now, &self.via, through)
            {
                now.clone_into(url);
                view.update(cx, |w, _| w.follow(now));
            }
        }
        self.hidden
            .retain(|id, (view, _)| exists(id, &current) && fits(id, view));
        let stale: Vec<u32> = self
            .panes
            .iter()
            .filter(|(id, view)| !fits(id, view))
            .map(|(id, _)| *id)
            .collect();
        let mut refocus = false;
        for id in stale {
            self.panes.remove(&id);
            refocus |= self.focused == Some(id);
        }
        // A page opened since the last topology in a tab that is not shown
        // loads there, so whoever opened it can read and drive it, and the
        // tab in view stays the one in view.
        let all: HashSet<u32> = current
            .iter()
            .flat_map(|t| t.panes.iter().map(|p| p.id))
            .collect();
        if let (Some(known), Some(t)) = (self.known.as_ref(), current.as_ref()) {
            let unshown: Vec<api::Pane> = t
                .panes
                .iter()
                .filter(|p| {
                    !known.contains(&p.id)
                        && !self.panes.contains_key(&p.id)
                        && !self.hidden.contains_key(&p.id)
                        && !visible.iter().any(|v| v.id == p.id)
                        && web_drawn(p, &self.via).is_some()
                        && t.windows.iter().any(|w| {
                            w.id == p.window
                                && self.session.is_some_and(|s| w.sessions.contains(&s))
                        })
                })
                .cloned()
                .collect();
            let (cw, ch) = self
                .cell
                .map_or((8.0, 16.0), |(w, h)| (f32::from(w), f32::from(h)));
            // tmux keeps a window nobody has shown at its default size,
            // so the page is laid out as its pane would be in a window
            // the size of the one in view.
            let extent = |window: Option<u32>, panes: &[api::Pane]| {
                panes
                    .iter()
                    .filter(|p| window.is_none_or(|w| p.window == w))
                    .fold((0, 0), |(w, h), p| {
                        (w.max(p.left + p.width), h.max(p.top + p.height))
                    })
            };
            let shown = extent(None, &visible);
            for p in unshown {
                let own = extent(Some(p.window), &t.panes);
                let grown = |cells: u32, shown: u32, own: u32| {
                    if shown == 0 || own == 0 {
                        cells as f32
                    } else {
                        cells as f32 * shown as f32 / own as f32
                    }
                };
                let size = gpui::size(
                    px(cw * grown(p.width, shown.0, own.0)),
                    px(ch * grown(p.height, shown.1, own.1)),
                );
                if let Some(view) = self.open_pane(&p, window, cx) {
                    // The new window gets this view's size in tmux too,
                    // once, so its first frame when shown is not one at
                    // the size tmux made it with.
                    if let Some((cols, rows)) = self.area {
                        self.topology.size_window(p.window, cols, rows, false);
                    }
                    for page in view.pages(cx) {
                        page.update(cx, |w, cx| w.load_unshown(size, window, cx));
                    }
                    self.hidden.insert(p.id, (view, now));
                }
            }
        }
        self.known = Some(all);
        while self.hidden.len() > HIDDEN_VIEWS {
            let Some(oldest) = self
                .hidden
                .iter()
                .min_by_key(|(_, (_, at))| *at)
                .map(|(id, _)| *id)
            else {
                break;
            };
            self.hidden.remove(&oldest);
        }
        for p in &visible {
            if self.panes.contains_key(&p.id) {
                continue;
            }
            if let Some((view, _)) = self.hidden.remove(&p.id) {
                self.panes.insert(p.id, view);
            } else if let Some(view) = self.open_pane(p, window, cx) {
                self.panes.insert(p.id, view);
            }
        }
        // The focused pane's view was replaced: the new one takes the keys.
        if refocus && let Some(view) = self.focused.and_then(|f| self.panes.get(&f)) {
            let handle = view.focus(cx);
            window.focus(&handle, cx);
        }
        // Keep focus on a visible pane: tmux's active one if ours is gone.
        if self.focused.is_none_or(|f| !self.panes.contains_key(&f)) {
            let active = self.active_window().and_then(|w| w.active_pane);
            let target = active.filter(|a| self.panes.contains_key(a));
            self.set_focus(target.or_else(|| visible.first().map(|p| p.id)), window, cx);
        }
    }

    /// The pane that has the keys.
    pub(crate) fn focused_pane(&self) -> Option<u32> {
        self.focused
    }

    /// Keep a web pane's page title, scroll position, and address in its
    /// placeholder.
    #[cfg(feature = "web")]
    pub(crate) fn keep_web_state(&self, state: api::WebState) {
        self.topology.web_state(state);
    }

    pub(crate) fn click_tab_for_smoke(
        &mut self,
        window_id: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.click_tab(window_id, window, cx);
    }

    /// The strip's windows in its order: each session's by index, the
    /// sessions in theirs. A session and one of its windows each.
    fn strip_windows(&self) -> Vec<(u32, u32)> {
        let Some(t) = self.current.as_ref() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for s in self.sessions() {
            let mut of: Vec<(u32, u32)> = t
                .windows
                .iter()
                .filter(|w| w.sessions.contains(&s.id))
                .map(|w| (w.index, w.id))
                .collect();
            of.sort_unstable();
            out.extend(of.into_iter().map(|(_, id)| (s.id, id)));
        }
        out
    }

    /// tmux's question for a key whose binding asks first
    /// (`command-prompt`, `confirm-before`), as it reads now, and whether
    /// it shows at the top of the window. tmux asks in its status line,
    /// which belongs to the window and not to a pane, so the window shows
    /// the question in one place whichever pane had the keys: across the
    /// strip at the bottom, in place of the tabs, or across the strip at
    /// the top when the server's `status-position` is `top`. The pane
    /// that had the keys answers it.
    pub(crate) fn question(&self, cx: &gpui::App) -> Option<(String, bool)> {
        let of = |id: &u32| self.panes.get(id)?.question(cx);
        let text = self
            .focused
            .as_ref()
            .and_then(of)
            .or_else(|| self.panes.keys().find_map(of))?;
        Some((text, crate::prefix::asks_at_top(&self.via)))
    }

    /// What tmux said about a key (the answer of a command typed at
    /// prefix `:`, why a key did nothing), while it shows: tmux says it in
    /// its status line, so the window does, in the place of
    /// [`Workspace::question`], whichever pane the key was typed in.
    pub(crate) fn said(&self, cx: &gpui::App) -> Option<String> {
        let of = |id: &u32| self.panes.get(id)?.said(cx);
        self.focused
            .as_ref()
            .and_then(of)
            .or_else(|| self.panes.keys().find_map(of))
            .or_else(|| self.tmux_said.as_ref().map(|(said, _)| said.clone()))
    }

    /// The line the window shows in tmux's place, where tmux has its
    /// status line: its question, or else what it said. The text, whether
    /// it is at the top, and whether it is a question.
    pub(crate) fn tmux_line(&self, cx: &gpui::App) -> Option<(String, bool, bool)> {
        let top = crate::prefix::asks_at_top(&self.via);
        match self.question(cx) {
            Some((text, top)) => Some((text, top, true)),
            None => self.said(cx).map(|text| (text, top, false)),
        }
    }

    /// The number beside each tab of the strip, in the strip's order: a
    /// session, one of its windows, and the number. With one session it
    /// is the window's tmux number; with several, the tab's place in the
    /// strip, counted from the first tab's tmux number (tmux's
    /// `base-index`), so no two tabs have the same. The key after tmux's
    /// prefix that selects window N shows the tab numbered N
    /// ([`Workspace::prefix_tab`]).
    fn strip_numbers(&self) -> Vec<(u32, u32, u32)> {
        let index = |id: u32| {
            self.current
                .as_ref()
                .and_then(|t| t.windows.iter().find(|w| w.id == id))
                .map_or(0, |w| w.index)
        };
        let strip = self.strip_windows();
        let indexes: Vec<u32> = strip.iter().map(|(_, id)| index(*id)).collect();
        let numbers = tab_numbers(&indexes, self.sessions().len() > 1);
        strip
            .into_iter()
            .zip(numbers)
            .map(|((session, id), number)| (session, id, number))
            .collect()
    }

    /// The key after tmux's prefix, when the server's binding for it only
    /// selects a window (`key`: by number, the next, the previous) and
    /// the strip shows the windows of several sessions. tmux would look
    /// the window up in one session; the strip numbers every window of
    /// the machine, so the tab with that number is shown, and the next
    /// and previous ones are the strip's. A number with no tab is said in
    /// the strip. False with one session: tmux's numbers are the strip's
    /// then, and the key is tmux's.
    fn prefix_tab(
        &mut self,
        key: crate::prefix::TabKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use crate::prefix::TabKey;
        if self.sessions().len() < 2 {
            return false;
        }
        match key {
            TabKey::Number(n) => {
                let tab = self
                    .strip_numbers()
                    .into_iter()
                    .find(|(_, _, number)| *number == n);
                match tab {
                    Some((session, id, _)) => self.show_tab(session, id, window, cx),
                    None => self.say(format!("there is no window {n}"), NOTICE, cx),
                }
            }
            TabKey::Next => {
                self.run_command(crate::palette::Command::NextWindow, None, window, cx);
            }
            TabKey::Previous => {
                self.run_command(crate::palette::Command::PreviousWindow, None, window, cx);
            }
        }
        true
    }

    /// Say `text` at the right of the window strip for `time`, or until
    /// something else is said there.
    fn say(&mut self, text: String, time: std::time::Duration, cx: &mut Context<Self>) {
        let at = std::time::Instant::now();
        self.tmux_said = Some((text, at));
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(time).await;
            let _ = this.update(cx, |ws, cx| {
                if ws.tmux_said.as_ref().is_some_and(|(_, since)| *since == at) {
                    ws.tmux_said = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Show a window from the strip, whichever session it is in: that
    /// session first when it is not the one shown, then the window.
    fn show_tab(
        &mut self,
        session: u32,
        window_id: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.switch_session(session, window, cx);
        self.click_tab(window_id, window, cx);
    }

    /// Show the tab at once, and ask tmux to select it.
    fn click_tab(&mut self, window_id: u32, window: &mut Window, cx: &mut Context<Self>) {
        self.selecting = Some((window_id, std::time::Instant::now()));
        self.sync_panes(window, cx);
        self.topology
            .act(api::action::Kind::SelectWindow(api::SelectWindow {
                window: window_id,
            }));
        cx.notify();
    }

    fn sync_title(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self
            .focused
            .and_then(|f| self.panes.get(&f))
            .map(|p| match p {
                PaneView::Terminal(s) => s.read(cx).wanted_title(),
                PaneView::App {
                    view,
                    instance,
                    shows,
                } => view.read(cx).title().unwrap_or_else(|| match shows {
                    Some(v) => format!("{instance}/{v}"),
                    None => instance.clone(),
                }),
                PaneView::Web { url, .. } => url.chars().take(80).collect(),
            })
            .unwrap_or_else(|| "Dreamer".into());
        let title = match self.via.host() {
            Some(host) => format!("{host}: {title}"),
            None => title,
        };
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
    }
}

/// How many hidden panes keep their views (and their feeds): enough for a
/// few full tabs, a bounded cost however many panes exist.
const HIDDEN_VIEWS: usize = 48;

/// How long a clicked tab is shown before tmux confirms it.
const SELECT_GRACE: std::time::Duration = std::time::Duration::from_secs(2);

/// Where a window frame stood: when, and the terminal paint, shaping,
/// and image time so far. The GUI benchmark (`crate::bench_gui`) logs one
/// as the workspace starts rendering a frame and one as the last of its
/// elements paints.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FrameMark {
    pub(crate) at: std::time::Instant,
    /// The frame's last element painted (else its render began).
    pub(crate) end: bool,
    pub(crate) paint: u64,
    pub(crate) shape: u64,
    pub(crate) image: u64,
}

impl FrameMark {
    fn now(end: bool) -> FrameMark {
        FrameMark {
            at: std::time::Instant::now(),
            end,
            paint: terminal_render::paint_nanos(),
            shape: terminal_render::shape_nanos(),
            image: terminal_render::image_nanos(),
        }
    }
}

/// Each window frame's marks while the GUI benchmark records them.
pub(crate) static FRAME_LOG: std::sync::Mutex<Option<Vec<FrameMark>>> = std::sync::Mutex::new(None);

fn log_frame(end: bool) -> bool {
    match FRAME_LOG.lock() {
        Ok(mut log) => log.as_mut().map(|l| l.push(FrameMark::now(end))).is_some(),
        Err(_) => false,
    }
}

/// Frames the workspace has rendered. One that stops moving when asked to
/// draw means the window is not being drawn (a locked or sleeping
/// display, or a window the system has stopped refreshing).
static DRAWS: AtomicU64 = AtomicU64::new(0);

pub(crate) fn draws() -> u64 {
    DRAWS.load(Ordering::Relaxed)
}

/// What a window with no session to show says, and what to do about it:
/// a headline, the reason as the daemon or the start gave it, then
/// advice. `None` while connecting or following, when a session is on
/// its way or shown.
pub(crate) fn no_session(status: &replica::topology::TopologyStatus) -> Option<Vec<String>> {
    use replica::topology::TopologyStatus;
    let (headline, why) = match status {
        TopologyStatus::Reconnecting(why) => ("Dreamer has no session to show yet.", why),
        TopologyStatus::CannotStart(why) => ("Dreamer's server did not start.", why),
        TopologyStatus::Connecting | TopologyStatus::Following => return None,
    };
    let mut lines = vec![headline.to_owned(), why.clone()];
    // The daemon's words for a tmux it could not run at all (not found,
    // or not executable).
    if why.contains("cannot run ") {
        lines.push(
            "Dreamer runs on tmux, and could not run it. Install tmux (macOS: brew install tmux; \
             Linux: your package manager). This window opens a session by itself once tmux is there; \
             if it stays empty, run: dream restart"
                .to_owned(),
        );
        lines.push(
            "If tmux is installed somewhere unusual, start Dreamer's server with it: \
             dream restart --tmux /path/to/tmux"
                .to_owned(),
        );
    }
    lines.push(format!(
        "Details: `dream status`, `dream doctor`, and the log {}",
        platform::log_path().display()
    ));
    Some(lines)
}

/// What a window on host `name` says while it has nothing of the host to
/// show: a headline, the reason, and what happens next or what to do.
/// `host` is the host as this machine's daemon lists it. `None` once the
/// host is live and its sessions are on their way.
pub(crate) fn host_not_shown(
    name: &str,
    host: Option<&api::HostStatus>,
    status: &replica::topology::TopologyStatus,
) -> Option<Vec<String>> {
    use replica::topology::TopologyStatus;
    let said = match status {
        TopologyStatus::Reconnecting(why) | TopologyStatus::CannotStart(why) => Some(why.clone()),
        TopologyStatus::Connecting | TopologyStatus::Following => None,
    };
    let Some(h) = host else {
        let mut lines = vec![format!("This machine knows no host named {name}.")];
        lines.extend(said);
        return Some(lines);
    };
    let at = if h.destination.is_empty() || h.destination == name {
        name.to_owned()
    } else {
        format!("{name} ({})", h.destination)
    };
    let why = h.detail.clone().filter(|d| !d.trim().is_empty()).or(said);
    let state = api::LinkState::try_from(h.state).unwrap_or(api::LinkState::Unspecified);
    let mut lines = Vec::new();
    match state {
        api::LinkState::Live => {
            // Connected: its sessions come with its first topology.
            if matches!(
                status,
                TopologyStatus::Connecting | TopologyStatus::Following
            ) {
                return None;
            }
            lines.push(format!(
                "{at} is connected, but has no session to show yet."
            ));
            lines.extend(why);
        }
        api::LinkState::Connecting => {
            lines.push(format!("Connecting to {at}…"));
            lines.extend(why);
        }
        api::LinkState::Failed => {
            lines.push(format!("Cannot reach {at}."));
            lines.push(why.unwrap_or_else(|| "The connection failed.".to_owned()));
            let failure =
                api::HostFailure::try_from(h.failure).unwrap_or(api::HostFailure::Unspecified);
            lines.push(match failure {
                api::HostFailure::Auth | api::HostFailure::HostKey => {
                    "SSH needs your answer (a host key or a passphrase). On this machine, \
                     \"Verify host in a terminal…\" in the palette connects where you can give it."
                        .to_owned()
                }
                api::HostFailure::NotInstalled | api::HostFailure::Incompatible => {
                    "Dreamer's server is missing there or is another version. On this machine, \
                     \"Install or update the server on a host…\" in the palette puts this version there."
                        .to_owned()
                }
                api::HostFailure::Transient | api::HostFailure::Unspecified => {
                    match h.next_retry_unix_ms {
                        Some(_) => format!(
                            "Dreamer keeps trying (tried {} time{}).",
                            h.attempts,
                            if h.attempts == 1 { "" } else { "s" }
                        ),
                        None => "Dreamer is not trying again by itself.".to_owned(),
                    }
                }
            });
        }
        api::LinkState::Closed | api::LinkState::Unspecified => {
            lines.push(format!("{at} is not connected."));
            lines.extend(why);
        }
    }
    Some(lines)
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        DRAWS.fetch_add(1, Ordering::Relaxed);
        let frame_logged = log_frame(false);
        self.sync_title(window, cx);
        if self.rename_at_start
            && let Some(session) = self.session
            && self.sessions().iter().any(|s| s.id == session)
        {
            self.rename_at_start = false;
            self.start_rename(crate::rename::What::Session(session), window, cx);
        }
        if self.menu_at_start
            && let Some(id) = self.active_window().map(|w| w.id)
        {
            self.menu_at_start = false;
            let at = gpui::point(px(24.0), window.viewport_size().height - px(40.0));
            self.open_menu(MenuFor::Window(id), at, cx);
        }
        // Chromium's views sit above everything drawn here: a page shows
        // only while its pane is on screen, and its snapshot while an
        // overlay is open. The overlay waits (drawn, but not seen) until
        // no live page is left to cover it.
        let place = if self.palette.is_some() || self.menu.is_some() {
            crate::web::Place::Covered
        } else {
            crate::web::Place::Shown
        };
        let mut overlay_clear = true;
        let shown: Vec<_> = self.panes.values().flat_map(|v| v.pages(cx)).collect();
        for view in shown {
            overlay_clear &= view.update(cx, |w, cx| w.set_place(place, window, cx));
        }
        let hidden: Vec<_> = self
            .hidden
            .values()
            .flat_map(|(v, _)| v.pages(cx))
            .collect();
        for view in hidden {
            view.update(cx, |w, cx| {
                w.set_place(crate::web::Place::Hidden, window, cx)
            });
        }
        let t = crate::theme::for_window(window);
        let tf = term_font();
        let m = cell_metrics(window, &font(tf.family.clone()), px(tf.size), tf.spacing());
        let entity = cx.entity();

        // Tabs: each session's windows by index, the sessions in order.
        let groups: Vec<(api::Session, Vec<api::Window>)> = self
            .sessions()
            .into_iter()
            .map(|s| {
                let mut tabs: Vec<api::Window> = self
                    .current
                    .as_ref()
                    .map(|t| {
                        t.windows
                            .iter()
                            .filter(|w| w.sessions.contains(&s.id))
                            .cloned()
                            .collect()
                    })
                    .unwrap_or_default();
                tabs.sort_by_key(|w| w.index);
                (s, tabs)
            })
            .collect();
        let active = self.active_window().map(|w| w.id);
        // Compact status: only when something is not normal.
        let status = {
            use replica::feed::FeedStatus;
            use replica::topology::TopologyStatus;
            match self.topology.status() {
                TopologyStatus::Reconnecting(why) => Some(format!("reconnecting: {why}")),
                TopologyStatus::CannotStart(why) => Some(why),
                TopologyStatus::Connecting => Some("connecting…".to_owned()),
                TopologyStatus::Following => {
                    let (mut behind, mut gave_up) = (0, 0);
                    for s in self.panes.values().filter_map(PaneView::shell) {
                        match s.read(cx).feed.as_ref().map(|f| f.status()) {
                            None | Some(FeedStatus::Following) => {}
                            Some(FeedStatus::UnableToCatchUp(_)) => gave_up += 1,
                            Some(_) => behind += 1,
                        }
                    }
                    panes_behind(behind, gave_up)
                }
            }
        };
        // The place strip, in the terminal's own background so it reads as
        // part of the same surface: this machine and the hosts it is
        // connected to. On macOS, or with no decorations, it is the title
        // bar. What is shown of a place (its sessions and windows) is in
        // the strip at the bottom.
        let bare = crate::live::with(|l| l.decorations).unwrap_or_default()
            == workspace_config::Decorations::None;
        let strip = div()
            .id("title-bar")
            .font_family(UI_FONT)
            .h(px(TAB_STRIP))
            .flex_none()
            .flex()
            .flex_row()
            .items_stretch()
            .gap_1()
            .pl(px(if bare { 0.0 } else { TITLE_BUTTONS } + 8.0))
            .pr_2()
            .bg(c(t.background))
            .border_b_1()
            .border_color(c(t.divider))
            .text_size(px(12.0))
            .when(cfg!(target_os = "macos") || bare, |d| {
                d.window_control_area(gpui::WindowControlArea::Drag)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|ws, _: &MouseDownEvent, _, _| ws.title_drag = true),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|ws, _: &gpui::MouseUpEvent, _, _| ws.title_drag = false),
                    )
                    .on_mouse_move(cx.listener(|ws, _: &gpui::MouseMoveEvent, window, _| {
                        if std::mem::take(&mut ws.title_drag) {
                            window.start_window_move();
                        }
                    }))
                    .on_click(|ev, window, _| {
                        if ev.click_count() == 2 {
                            if cfg!(target_os = "macos") {
                                window.titlebar_double_click();
                            } else {
                                window.zoom_window();
                            }
                        }
                    })
            })
            .children(self.place_tabs(t, cx))
            .child(div().flex_1());
        // The window strip, at the bottom where tmux has its own: the
        // session's windows, then whatever is not normal.
        // What is not normal, said at the strip's right.
        let said = div()
            .flex()
            .flex_row()
            .items_stretch()
            .gap_1()
            .children(self.contributed.outcome.clone().map(|o| {
                div()
                    .flex()
                    .items_center()
                    .px_2()
                    .text_color(c(t.faint))
                    .child(o)
            }))
            .children(self.contributed.status.values().map(|v| {
                div()
                    .flex()
                    .items_center()
                    .px_2()
                    .text_color(c(t.muted))
                    .child(v.clone())
            }))
            .children(status.map(|s| {
                div()
                    .flex()
                    .items_center()
                    .px_2()
                    .text_color(c(t.warning))
                    .child(s)
            }))
            // A daemon from another version of Dreamer, still running.
            .children(server_age(&self.topology.age(), &t, entity.clone()))
            // An agent's action waiting for an answer.
            .children(crate::approvals::strip(&t))
            // The environment: what waits for approval, or how the last
            // choice went.
            .children(crate::envview::strip(&t))
            // Dreamer Web, offered once at the first start.
            .children(crate::webcomp::offer(&t))
            // A configuration change that was not applied, and why: the
            // settings in force stay until the file reads again.
            .children(
                crate::live::with(|l| l.refused.clone())
                    .flatten()
                    .map(|why| {
                        let short = why
                            .rsplit_once("dreamer.yaml: ")
                            .map_or(why.as_str(), |(_, rest)| rest)
                            .lines()
                            .next()
                            .unwrap_or_default()
                            .to_owned();
                        div()
                            .flex()
                            .items_center()
                            .px_2()
                            .text_color(c(t.warning))
                            .child(format!("dreamer.yaml not applied: {short}"))
                    }),
            );
        // tmux's question for a key, or what it said about one, across
        // a strip of the window.
        let asked = self.tmux_line(cx);
        let question = |text: &str, asking: bool, height: f32| {
            div()
                .id("tmux-question")
                .font_family(UI_FONT)
                .h(px(height))
                .flex_none()
                .flex()
                .flex_row()
                .items_center()
                .pr_2()
                .bg(c(t.background))
                .border_color(c(t.divider))
                .text_size(px(12.0))
                .text_color(c(if asking { t.text } else { t.muted }))
                .overflow_hidden()
                .child(text.to_owned())
        };
        let (place_line, _) = t.place(self.via.host());
        let windows = div()
            .id("window-strip")
            .font_family(UI_FONT)
            .h(px(WINDOW_STRIP))
            .flex_none()
            .flex()
            .flex_row()
            .items_stretch()
            .gap_1()
            .px_2()
            .bg(c(t.background))
            .border_t_1()
            .border_color(c(t.divider))
            .text_size(px(12.0))
            // One plain name, then windows and nothing else: every
            // window of the machine, whichever session it is in. The same
            // on this machine and on a host.
            .children({
                let mut strip: Vec<gpui::AnyElement> = Vec::new();
                strip.push(match groups.as_slice() {
                    // The only session, by its name: it can be renamed here.
                    [(only, _)] => self.session_label(only, t, cx),
                    // Several, and the one shown is being named.
                    _ if matches!(
                        self.rename.as_ref().map(|r| r.what),
                        Some(crate::rename::What::Session(_))
                    ) =>
                    {
                        self.rename_field(&t, cx).into_any_element()
                    }
                    // Several: the machine they are on.
                    _ => div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .pl_2()
                        .text_color(c(t.muted))
                        .child(self.via.host().map_or_else(this_machine, ToOwned::to_owned))
                        .child(div().text_color(c(t.faint)).child("›"))
                        .into_any_element(),
                });
                let numbers = self.strip_numbers();
                for (s, tabs) in groups {
                    let sid = s.id;
                    let shown = Some(sid) == self.session;
                    for w in tabs {
                        let id = w.id;
                        let is_active = shown && Some(id) == active;
                        // A plain label; the active one in full text color with
                        // a line over it in the place's colour, like the focused
                        // pane's edge.
                        let naming = matches!(
                            self.rename.as_ref().map(|r| r.what),
                            Some(crate::rename::What::Window(n)) if n == id
                        );
                        let tab = div()
                            .id(("tab", ((sid as usize) << 32) | id as usize))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(5.0))
                            .px_2()
                            .mb(px(2.0))
                            .rounded_b(px(5.0))
                            .border_t_2()
                            .border_color(if is_active {
                                c(place_line)
                            } else {
                                gpui::transparent_black().into()
                            })
                            .when(is_active, |d| d.bg(c(t.selected)))
                            .text_color(if is_active { c(t.text) } else { c(t.muted) })
                            .hover(|s| s.text_color(c(t.text)));
                        // The window's number, small beside the name: the
                        // digit that selects it after tmux's prefix. As
                        // tmux counts it with one session; with several,
                        // where it is in the strip, so no two tabs have
                        // the same.
                        let shown_number = numbers
                            .iter()
                            .find(|(session, window, _)| (*session, *window) == (sid, id))
                            .map_or(w.index, |(_, _, number)| *number);
                        let number = div()
                            .text_size(px(10.0))
                            .text_color(c(t.faint))
                            .child(shown_number.to_string());
                        let tab = if naming {
                            // The number stays; the name is the field.
                            tab.child(number).child(self.rename_field(&t, cx))
                        } else {
                            tab.child(number)
                                .child(w.name)
                                .on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(move |ws, ev: &MouseDownEvent, window, cx| {
                                        ws.show_tab(sid, id, window, cx);
                                        ws.open_menu(MenuFor::Window(id), ev.position, cx);
                                        cx.stop_propagation();
                                    }),
                                )
                                .on_click(cx.listener(
                                    move |ws, ev: &gpui::ClickEvent, window, cx| {
                                        // A double click names it, where it is.
                                        if ev.click_count() == 2 {
                                            ws.start_rename(
                                                crate::rename::What::Window(id),
                                                window,
                                                cx,
                                            );
                                        } else {
                                            ws.show_tab(sid, id, window, cx);
                                        }
                                    },
                                ))
                        };
                        strip.push(tab.into_any_element());
                    }
                }
                strip
            })
            .child(div().flex_1())
            .child(said);

        // The sidebar, on demand: the hosts in full, and what installed
        // packages put there. Sessions are in the bottom strip.
        let sidebar = self.sidebar.then(|| {
            let hosts = self.hosts_section(t, cx);
            let apps = self.apps_section(t, cx);
            let empty = hosts.is_empty() && apps.is_empty();
            div()
                .w(px(180.0))
                .h_full()
                .flex()
                .flex_col()
                .gap_1()
                .p_2()
                .bg(c(t.surface))
                .font_family(UI_FONT)
                .text_size(px(12.0))
                .children(empty.then(|| {
                    div().text_color(c(t.faint)).child(
                        "No hosts or apps yet. \"Add a host profile…\" in the palette adds a host.",
                    )
                }))
                .children(hosts)
                .children(apps)
        });

        // Panes at their tmux cell rectangles, in canonical cells scaled to
        // this view and moved together to `window.pane_gap`; a zoomed pane
        // fills the window's area.
        let gap = Self::pane_gap();
        let (cw, ch) = (f32::from(m.width), f32::from(m.height));
        let placed = place_panes(&self.visible(), cw, ch, gap);
        // The cells the area holds: what is certainly inside it.
        let area_width = self.area.map_or(0.0, |(cols, _)| cols as f32 * cw);
        let w = self.active_window().cloned();
        let zoomed = w.as_ref().is_some_and(|w| w.zoomed);
        let unsupported = w.as_ref().is_some_and(|w| !w.layout_supported);
        let focused = self.focused;
        let (_, place_frame) = t.place(self.via.host());
        // Zooming means something only with more than one pane.
        let zoomable = zoomed || self.visible().len() > 1;
        // Panes in a tmux-drawn mode: marked. A view mode's message is
        // shown; for another mode, the attach command where there is one.
        let mut mode_banners: HashMap<u32, gpui::Div> = self
            .visible()
            .into_iter()
            .filter_map(|p| {
                let attach = self.attach_for(w.as_ref().map(|w| w.id));
                let banner = mode_banner(p.mode.as_deref()?, &p.mode_text, attach.is_some());
                let attach = attach.filter(|_| banner.attach);
                Some((
                    p.id,
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .p_1()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .bg(c(t.warning_surface))
                        .text_size(px(12.0))
                        .text_color(c(t.warning_text))
                        .child(banner.says)
                        .children((!banner.shown.is_empty()).then(|| {
                            div()
                                .flex()
                                .flex_col()
                                .font_family(term_font().family)
                                .children(banner.shown.into_iter().map(|l| div().child(l)))
                        }))
                        .children(attach.map(|a| self.fallback_ui(t, p.id as usize + 1, a, cx))),
                ))
            })
            .collect();
        let panes: Vec<_> = self
            .visible()
            .into_iter()
            .filter_map(|p| {
                let view = self.panes.get(&p.id)?.element();
                let at = match (&w, zoomed) {
                    (Some(w), true) => Placed {
                        left: 0.0,
                        top: 0.0,
                        width: cw * w.width as f32,
                        height: ch * w.height as f32,
                    },
                    _ => *placed.get(&p.id)?,
                };
                let id = p.id;
                let entity = entity.clone();
                let right = entity.clone();
                // A pinned pane is drawn quietly: no focus border, and its
                // name with a way to hide it only while hovered.
                let pin = p.pin.clone();
                let quiet = pin.is_some();
                let pin_chip = pin.map(|name| {
                    let socket = self.socket.clone();
                    let window = p.window;
                    div()
                        .id(("pin", id as usize))
                        .absolute()
                        .top_1()
                        .right_1()
                        .px_1()
                        .rounded_sm()
                        .bg(c(t.raised))
                        .text_size(px(11.0))
                        .text_color(c(t.muted))
                        .opacity(0.0)
                        .group_hover("pane", |s| s.opacity(1.0))
                        .hover(|s| s.text_color(c(t.text)))
                        .child(format!("{name} · hide"))
                        .on_click(move |_, _, _| {
                            change_pin(socket.clone(), name.clone(), window, false);
                        })
                });
                Some(
                    div()
                        .absolute()
                        .left(px(at.left))
                        .top(px(at.top - PANE_PAD_ROWS))
                        .w(px(at.width))
                        .h(px(at.height + 2.0 * PANE_PAD_ROWS))
                        .group("pane")
                        .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, window, cx| {
                            entity.update(cx, |ws, cx| {
                                if ws.focused != Some(id) {
                                    ws.click_pane(id, window, cx);
                                }
                            });
                        })
                        .on_mouse_down(
                            MouseButton::Right,
                            move |ev: &MouseDownEvent, window, cx| {
                                right.update(cx, |ws, cx| ws.right_click(id, ev, window, cx));
                            },
                        )
                        // The rows, with the room above and below them.
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .top(px(PANE_PAD_ROWS))
                                .w(px(at.width))
                                .h(px(at.height))
                                .child(view),
                        )
                        // Which pane has focus matters only among several.
                        // The frame is drawn over the pane, not as its
                        // border: a border would move the rows and cover
                        // the last column's edge.
                        .when(Some(id) == focused && !zoomed && zoomable && !quiet, |d| {
                            let (left, right) = frame_outset(&at, gap, cw, area_width);
                            d.child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .bottom_0()
                                    .left(px(-left))
                                    .right(px(-right))
                                    .border_1()
                                    .border_color(c(place_frame)),
                            )
                        })
                        .children(mode_banners.remove(&id))
                        .children(pin_chip)
                        .when(Some(id) == focused && zoomable, |d| {
                            // Zoom control on the focused pane: shown only
                            // while the pointer is over the pane, on its
                            // own chip, so it never sits on terminal text.
                            d.child(
                                div()
                                    .id(("zoom", id as usize))
                                    .absolute()
                                    .bottom_1()
                                    .right_1()
                                    .px_1()
                                    .rounded_sm()
                                    .bg(c(t.raised))
                                    .text_size(px(11.0))
                                    .text_color(c(t.muted))
                                    .opacity(0.0)
                                    .group_hover("pane", |s| s.opacity(1.0))
                                    .hover(|s| s.text_color(c(t.text)))
                                    .child(if zoomed { "unzoom" } else { "zoom" })
                                    .on_click(cx.listener(|ws, _, _, cx| ws.toggle_zoom(cx))),
                            )
                        }),
                )
            })
            .collect();
        // Divider hit zones over the gaps between panes, and a preview
        // line while one is dragged.
        let shown = self.visible();
        let handles: Vec<_> = self
            .dividers()
            .into_iter()
            .enumerate()
            .filter_map(|(i, d)| {
                let zone = divider_zone(&d, &shown, &placed, cw, ch, gap)?;
                Some((i, d, zone))
            })
            .map(|(i, d, zone)| {
                div()
                    .id(("divider", i))
                    .absolute()
                    .left(px(zone.left))
                    .top(px(zone.top))
                    .w(px(zone.width))
                    .h(px(zone.height))
                    .flex()
                    .justify_center()
                    .items_center()
                    // The gap, drawn as a hairline down its middle rather
                    // than a solid bar.
                    .child(match d.axis {
                        Axis::Cols => div().w(px(1.0)).h_full().bg(c(t.divider)),
                        Axis::Rows => div().h(px(1.0)).w_full().bg(c(t.divider)),
                    })
                    .when(d.axis == Axis::Cols, |x| x.cursor_col_resize())
                    .when(d.axis == Axis::Rows, |x| x.cursor_row_resize())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |ws, ev: &MouseDownEvent, _, cx| {
                            ws.start_drag(d, ev.position, cx)
                        }),
                    )
            })
            .collect();
        let preview = self.drag.and_then(|drag| {
            let d = drag.divider;
            let zone = divider_zone(&d, &shown, &placed, cw, ch, gap)?;
            let now = shown.iter().find(|p| p.id == d.pane)?;
            let at = drag_line(&zone, d.axis, drag.size, now, cw, ch);
            Some(
                div()
                    .absolute()
                    .bg(c(t.accent))
                    .left(px(at.left))
                    .top(px(at.top))
                    .w(px(at.width))
                    .h(px(at.height)),
            )
        });
        let palette = self.palette.clone().map(|p| {
            use crate::palette::Stage;
            let choosing = matches!(p.stage, Stage::Choose | Stage::Theme(_));
            // The selected row of a list that is only read is not marked.
            let reading = matches!(
                &p.stage,
                Stage::List(l) if !matches!(l.enter, crate::palette::ListEnter::Preview | crate::palette::ListEnter::Approve)
            );
            type Row = (
                String,
                bool,
                Option<&'static terminal_ghostty::core::schemes::Scheme>,
            );
            let (prompt, rows): (String, Vec<Row>) = match &p.stage {
                Stage::Choose => (
                    p.filter.clone(),
                    p.shown()
                        .iter()
                        .enumerate()
                        .map(|(i, c)| (p.label_of(*c), i == p.selected, None))
                        .collect(),
                ),
                Stage::Theme(pick) => (
                    pick.filter.clone(),
                    pick.shown()
                        .into_iter()
                        .enumerate()
                        .map(|(i, s)| (s.title.to_owned(), i == pick.selected, Some(s)))
                        .collect(),
                ),
                Stage::Confirm(c) => (
                    format!(
                        "{} Press Enter to confirm, Backspace to go back.",
                        c.label()
                    ),
                    Vec::new(),
                ),
                Stage::Name(c, name) => (format!("{} {name}", c.label()), Vec::new()),
                Stage::List(l) => {
                    let (title, rows) = l.drawn();
                    (
                        title,
                        rows.into_iter()
                            .enumerate()
                            .map(|(i, r)| (r, !reading && i == l.selected, None))
                            .collect(),
                    )
                }
                Stage::Form(f) => (
                    match &f.error {
                        Some(e) => format!("{} {e}", f.command.label()),
                        None => format!(
                            "{} Enter: next field; Up/Down: move; Escape: cancel.",
                            f.command.label()
                        ),
                    },
                    f.fields
                        .iter()
                        .enumerate()
                        .map(|(i, (label, value, _))| {
                            (format!("{label}: {value}"), i == f.at, None)
                        })
                        .collect(),
                ),
            };
            div()
                .absolute()
                .top(px(TAB_STRIP + 8.0))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .track_focus(&self.palette_focus)
                        .on_key_down(cx.listener(Self::palette_key))
                        .font_family(UI_FONT)
                        .w(px(PALETTE_WIDTH))
                        .p_2()
                        .rounded_md()
                        .shadow_lg()
                        .bg(c(t.raised))
                        .border_1()
                        .border_color(c(t.focus))
                        .text_size(px(13.0))
                        .text_color(c(t.text))
                        .child(if choosing {
                            // The query line: what was typed, or a hint.
                            div()
                                .px_2()
                                .pb_2()
                                .mb_1()
                                .border_b_1()
                                .border_color(c(t.divider))
                                .flex()
                                .gap_2()
                                .child(div().text_color(c(t.accent)).child("›"))
                                .child(if prompt.is_empty() {
                                    div().text_color(c(t.faint)).child(
                                        if matches!(p.stage, Stage::Theme(_)) {
                                            "Type a theme · Enter keeps it · Escape puts it back"
                                        } else {
                                            "Type a command"
                                        },
                                    )
                                } else {
                                    div().child(prompt)
                                })
                        } else {
                            div().px_2().pb_1().child(prompt)
                        })
                        .children({
                            // A window of rows that keeps the selected one in
                            // view, so a long list never runs off the window.
                            let total = rows.len();
                            let at = rows.iter().position(|(_, s, _)| *s).unwrap_or(0);
                            let start = (at + 1).saturating_sub(PALETTE_ROWS);
                            let below = total.saturating_sub(start + PALETTE_ROWS);
                            rows.into_iter()
                                .skip(start)
                                .take(PALETTE_ROWS)
                                .map(|(label, selected, scheme)| {
                                    div()
                                        .px_2()
                                        .py(px(2.0))
                                        .rounded_sm()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .when(selected, |d| d.bg(c(t.selected)))
                                        .when(label.starts_with("Kill"), |d| {
                                            d.text_color(c(t.danger))
                                        })
                                        .child(label)
                                        .children(scheme.map(swatch))
                                })
                                .chain((below > 0).then(|| {
                                    div()
                                        .px_2()
                                        .pt_1()
                                        .text_size(px(11.0))
                                        .text_color(c(t.faint))
                                        .child(format!("{below} more"))
                                }))
                                .collect::<Vec<_>>()
                        }),
                )
        });
        let menu = self.menu.map(|at| self.context_menu(at, t, window, cx));
        let notice = if unsupported {
            let attach = self.attach_for(w.as_ref().map(|w| w.id));
            Some(
                div()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .text_color(c(t.muted))
                    .child("This window uses a layout Dreamer cannot draw yet (floating panes). Open it in an ordinary tmux client:")
                    .children(attach.map(|a| self.fallback_ui(t, 0, a, cx))),
            )
        } else if let (None, replica::Via::Host(name)) = (&w, self.via.clone()) {
            // A host with nothing to show: why, and the ways on from
            // here, so the window is never a dead end.
            let host = match self.hosts.as_ref().and_then(|f| f.list()) {
                Some(l) => l.hosts.into_iter().find(|h| h.name == name),
                // The hosts are not read yet: on its way, as far as is
                // known.
                None => Some(api::HostStatus {
                    name: name.clone(),
                    state: api::LinkState::Connecting as i32,
                    ..Default::default()
                }),
            };
            host_not_shown(&name, host.as_ref(), &self.topology.status()).map(|lines| {
                let mut lines = lines.into_iter();
                let button = |id: &'static str, label: &'static str| {
                    div()
                        .id(id)
                        .px_2()
                        .rounded_sm()
                        .bg(c(t.selected))
                        .text_color(c(t.text))
                        .hover(|d| d.bg(c(t.raised)))
                        .child(label)
                };
                let again = name.clone();
                div()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .text_color(c(t.muted))
                    .children(lines.next().map(|l| div().text_color(c(t.text)).child(l)))
                    .children(
                        lines
                            .next()
                            .map(|l| div().text_color(c(t.warning)).child(l)),
                    )
                    .children(lines.map(|l| div().child(l)))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap_2()
                            .pt_1()
                            .child(button("host-back", "Back to this machine").on_click(
                                cx.listener(|ws, _, window, cx| {
                                    ws.switch_place(replica::Via::Local, window, cx);
                                }),
                            ))
                            .child(button("host-again", "Try again").on_click(cx.listener(
                                move |ws, _, _, cx| {
                                    if let Some(h) = ws.hosts_feed() {
                                        h.reconnect(&again);
                                    }
                                    cx.notify();
                                },
                            ))),
                    )
            })
        } else if w.is_none() {
            // Nothing to draw: say why in the window itself, not only in
            // the strip's corner.
            no_session(&self.topology.status()).map(|lines| {
                let mut lines = lines.into_iter();
                div()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .text_color(c(t.muted))
                    .children(lines.next().map(|l| div().text_color(c(t.text)).child(l)))
                    .children(
                        lines
                            .next()
                            .map(|l| div().text_color(c(t.warning)).child(l)),
                    )
                    .children(lines.map(|l| div().child(l)))
            })
        } else {
            None
        };
        let area = self.pane_area(
            entity.clone(),
            m,
            panes
                .into_iter()
                .map(IntoElement::into_any_element)
                .collect(),
            handles
                .into_iter()
                .map(IntoElement::into_any_element)
                .collect(),
            preview.map(IntoElement::into_any_element),
            notice.map(IntoElement::into_any_element),
            t,
        );
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(c(t.background))
            // What the window draws that is not a control of its own
            // (terminals, app views, notices with commands) is in the
            // terminal's font; the strips, the sidebar, menus and the
            // palette set the system's (`UI_FONT`).
            .font_family(term_font().family)
            .text_color(c(t.text))
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::contributed_key))
            .on_action(cx.listener(|ws, _: &crate::keymap::ZoomPane, _, cx| ws.toggle_zoom(cx)))
            .on_action(cx.listener(|ws, _: &crate::keymap::PaneLeft, window, cx| {
                ws.focus_beside(replica::beside::Side::Left, window, cx)
            }))
            .on_action(
                cx.listener(|ws, _: &crate::keymap::PaneRight, window, cx| {
                    ws.focus_beside(replica::beside::Side::Right, window, cx)
                }),
            )
            .on_action(cx.listener(|ws, _: &crate::keymap::PaneUp, window, cx| {
                ws.focus_beside(replica::beside::Side::Up, window, cx)
            }))
            .on_action(cx.listener(|ws, _: &crate::keymap::PaneDown, window, cx| {
                ws.focus_beside(replica::beside::Side::Down, window, cx)
            }))
            .on_action(
                cx.listener(|ws, _: &crate::keymap::CommandPalette, window, cx| {
                    ws.open_palette(window, cx)
                }),
            )
            .on_action(
                cx.listener(|ws, _: &crate::keymap::ToggleSidebar, _, cx| ws.toggle_sidebar(cx)),
            )
            .on_action(cx.listener(|ws, _: &crate::keymap::NewTab, window, cx| {
                ws.run_command(crate::palette::Command::NewWindow, None, window, cx)
            }))
            .on_action(
                cx.listener(|ws, _: &crate::keymap::SplitRight, window, cx| {
                    ws.run_command(crate::palette::Command::SplitRight, None, window, cx)
                }),
            )
            .on_action(cx.listener(|ws, _: &crate::keymap::SplitDown, window, cx| {
                ws.run_command(crate::palette::Command::SplitDown, None, window, cx)
            }))
            .on_action(cx.listener(|ws, _: &crate::keymap::NextTab, window, cx| {
                ws.run_command(crate::palette::Command::NextWindow, None, window, cx)
            }))
            .on_action(
                cx.listener(|ws, _: &crate::keymap::PreviousTab, window, cx| {
                    ws.run_command(crate::palette::Command::PreviousWindow, None, window, cx)
                }),
            )
            .on_action(cx.listener(|ws, _: &crate::keymap::NextPlace, window, cx| {
                ws.run_command(crate::palette::Command::NextPlace, None, window, cx)
            }))
            .on_action(
                cx.listener(|ws, _: &crate::keymap::PreviousPlace, window, cx| {
                    ws.run_command(crate::palette::Command::PreviousPlace, None, window, cx)
                }),
            )
            .capture_any_mouse_down(cx.listener(|ws, _, _, _| {
                ws.used = Some(std::time::Instant::now());
            }))
            // Any key closes the context menu; Escape goes no further.
            .capture_key_down(cx.listener(|ws, ev: &gpui::KeyDownEvent, _, cx| {
                ws.used = Some(std::time::Instant::now());
                if ws.menu.take().is_some() {
                    if ev.keystroke.key == "escape" {
                        cx.stop_propagation();
                    }
                    cx.notify();
                }
            }))
            .children(match &asked {
                // tmux's question, where tmux has its status line at the
                // top: across the strip there, shown or not.
                Some((text, true, asking)) => Some(
                    question(text, *asking, TAB_STRIP)
                        .pl(px(if bare { 0.0 } else { TITLE_BUTTONS } + 8.0))
                        .border_b_1()
                        .into_any_element(),
                ),
                _ => self
                    .place_strip_shown()
                    .then(|| strip.into_any_element()),
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .children(sidebar)
                    .child(
                        // Inset from the window's edges, in the terminal's
                        // background, so panes and chrome are one surface.
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .p(px(PANE_INSET))
                            .bg(c(t.background))
                            .child(area),
                    )
                    .children(self.panel.clone()),
            )
            // Always there, also with one window: where one is tells
            // what there is. tmux's question takes its place while it is
            // asked, as tmux's prompt takes its status line's.
            .child(match &asked {
                Some((text, false, asking)) => question(text, *asking, WINDOW_STRIP)
                    .pl_2()
                    .border_t_1()
                    .into_any_element(),
                _ => windows.into_any_element(),
            })
            .children((self.tmux_hint == Some(true)).then(|| {
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .px_3()
                    .py_1()
                    .text_size(px(11.0))
                    .text_color(c(t.muted))
                    .child(
                        "Your own tmux sessions stay on your tmux server; Dreamer uses its own (tmux -L dreamer). To show yours here, set tmux.server: default in dreamer.yaml.",
                    )
                    .child(
                        div()
                            .id("tmux-hint-dismiss")
                            .px_1()
                            .rounded_sm()
                            .bg(c(t.selected))
                            .child("Dismiss")
                            .on_click(cx.listener(|ws, _, _, cx| ws.dismiss_tmux_hint(cx))),
                    )
            }))
            // Last, so it floats over the panes rather than under them.
            .children(palette.map(|p| p.when(!overlay_clear, |d| d.opacity(0.0))))
            .children(menu.map(|m| m.when(!overlay_clear, |d| d.opacity(0.0))))
            .when(bare && !cfg!(target_os = "macos"), |d| {
                d.children(resize_edges())
            })
            // Painted last: the end of the frame's paint, for the benchmark.
            .when(frame_logged, |d| {
                d.child(
                    gpui::canvas(
                        |_, _, _| (),
                        |_, _, _, _| {
                            log_frame(true);
                        },
                    )
                    .absolute()
                    .size_0(),
                )
            })
    }
}

/// Show or hide the system's title bar and window buttons. macOS hides the
/// buttons (the window keeps its resizable frame); Linux asks for
/// client-side decorations and draws none.
pub(crate) fn decorate(window: &mut Window, decorations: workspace_config::Decorations) {
    let bare = decorations == workspace_config::Decorations::None;
    #[cfg(target_os = "macos")]
    window.set_native_titlebar_visibility(!bare);
    #[cfg(not(target_os = "macos"))]
    window.request_decorations(if bare {
        gpui::WindowDecorations::Client
    } else {
        gpui::WindowDecorations::Server
    });
}

/// Thin bands along a frameless window's edges and corners that resize it.
fn resize_edges() -> impl Iterator<Item = gpui::AnyElement> {
    use gpui::ResizeEdge as E;
    let w = px(RESIZE_EDGE);
    [
        E::Top,
        E::TopRight,
        E::Right,
        E::BottomRight,
        E::Bottom,
        E::BottomLeft,
        E::Left,
        E::TopLeft,
    ]
    .into_iter()
    .enumerate()
    .map(move |(i, edge)| {
        let d = div().id(("resize-edge", i)).absolute();
        let d = match edge {
            E::Top => d.top_0().left(w).right(w).h(w).cursor_ns_resize(),
            E::Bottom => d.bottom_0().left(w).right(w).h(w).cursor_ns_resize(),
            E::Left => d.left_0().top(w).bottom(w).w(w).cursor_ew_resize(),
            E::Right => d.right_0().top(w).bottom(w).w(w).cursor_ew_resize(),
            E::TopLeft => d.top_0().left_0().size(w).cursor_nwse_resize(),
            E::BottomRight => d.bottom_0().right_0().size(w).cursor_nwse_resize(),
            E::TopRight => d.top_0().right_0().size(w).cursor_nesw_resize(),
            E::BottomLeft => d.bottom_0().left_0().size(w).cursor_nesw_resize(),
        };
        d.on_mouse_down(MouseButton::Left, move |_, window, cx| {
            cx.stop_propagation();
            window.start_window_resize(edge);
        })
        .into_any_element()
    })
}

/// What a context menu is about: a pane, or a name in a strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum MenuFor {
    #[default]
    Pane,
    Session(u32),
    Window(u32),
}

/// What a context menu's entry does.
enum MenuDo {
    Action(Box<dyn gpui::Action>),
    /// Edit the name in its place.
    Rename(crate::rename::What),
    /// A palette command that asks before it runs.
    Confirm(crate::palette::Command),
}

/// The font of the window's own controls (strips, menus, the palette):
/// the system's, as every other window's. Terminals, and what apps draw,
/// keep the terminal's font.
const UI_FONT: &str = ".SystemUIFont";

/// A context menu's entries; `None` is a separator.
fn menu_items(what: MenuFor) -> Vec<Option<(&'static str, MenuDo)>> {
    use crate::keymap as k;
    use crate::rename::What;
    let action = |a: Box<dyn gpui::Action>| MenuDo::Action(a);
    match what {
        MenuFor::Pane => vec![
            Some(("Copy", action(Box::new(k::Copy)))),
            Some(("Paste", action(Box::new(k::Paste)))),
            None,
            Some(("New Window", action(Box::new(k::NewWindow)))),
            Some(("New Tab", action(Box::new(k::NewTab)))),
            Some(("Split Right", action(Box::new(k::SplitRight)))),
            Some(("Split Down", action(Box::new(k::SplitDown)))),
            None,
            Some(("Command Palette", action(Box::new(k::CommandPalette)))),
        ],
        MenuFor::Session(id) => vec![
            Some(("Rename", MenuDo::Rename(What::Session(id)))),
            None,
            Some(("New Window", action(Box::new(k::NewWindow)))),
            Some(("New Tab", action(Box::new(k::NewTab)))),
        ],
        MenuFor::Window(id) => vec![
            Some(("Rename", MenuDo::Rename(What::Window(id)))),
            None,
            Some(("New Tab", action(Box::new(k::NewTab)))),
            Some(("Split Right", action(Box::new(k::SplitRight)))),
            Some(("Split Down", action(Box::new(k::SplitDown)))),
            None,
            Some((
                "Close Tab…",
                MenuDo::Confirm(crate::palette::Command::KillWindow),
            )),
        ],
    }
}

/// The context menu's width.
const MENU_WIDTH: f32 = 220.0;

impl Workspace {
    /// A right click in a pane: the context menu, unless the program there
    /// takes the mouse (Shift+right-click opens it even then). App panes
    /// draw their own.
    fn right_click(
        &mut self,
        pane: u32,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(shell) = self.panes.get(&pane).and_then(PaneView::shell) else {
            return;
        };
        if shell.read(cx).frame.view.mouse_tracking && !ev.modifiers.shift {
            return;
        }
        if self.focused != Some(pane) {
            self.click_pane(pane, window, cx);
        }
        self.open_menu(MenuFor::Pane, ev.position, cx);
    }

    /// Open the context menu for `what` at `at`.
    fn open_menu(&mut self, what: MenuFor, at: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        self.menu_for = what;
        self.menu = Some(at);
        cx.notify();
    }

    /// Run a context menu's entry.
    fn menu_do(&mut self, what: &MenuDo, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        match what {
            MenuDo::Action(a) => window.dispatch_action(a.boxed_clone(), cx),
            MenuDo::Rename(what) => self.start_rename(*what, window, cx),
            MenuDo::Confirm(cmd) => {
                // Asked in the palette, as when chosen there.
                self.open_palette(window, cx);
                if let Some(p) = self.palette.as_mut() {
                    p.stage = crate::palette::Stage::Confirm(*cmd);
                }
            }
        }
        cx.notify();
    }

    /// The context menu at `at`, kept inside the window, over a backdrop
    /// that closes it on a click elsewhere.
    fn context_menu(
        &self,
        at: gpui::Point<gpui::Pixels>,
        t: crate::theme::Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let items = menu_items(self.menu_for);
        let viewport = window.viewport_size();
        let height = items
            .iter()
            .map(|i| if i.is_some() { 24.0 } else { 9.0 })
            .sum::<f32>()
            + 10.0;
        let x = f32::from(at.x).min(f32::from(viewport.width) - MENU_WIDTH - 4.0);
        let y = f32::from(at.y).min(f32::from(viewport.height) - height - 4.0);
        let close =
            |ws: &mut Workspace, _: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>| {
                ws.menu = None;
                cx.notify();
            };
        div()
            .id("menu-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .on_mouse_down(MouseButton::Left, cx.listener(close))
            .on_mouse_down(MouseButton::Right, cx.listener(close))
            .child(
                div()
                    .absolute()
                    .left(px(x.max(4.0)))
                    .top(px(y.max(4.0)))
                    .w(px(MENU_WIDTH))
                    .font_family(UI_FONT)
                    .p_1()
                    .rounded_md()
                    .shadow_lg()
                    .bg(c(t.raised))
                    .border_1()
                    .border_color(c(t.divider))
                    .text_size(px(12.0))
                    .text_color(c(t.text))
                    .children(items.into_iter().enumerate().map(|(i, item)| {
                        let Some((label, what)) = item else {
                            return div()
                                .my(px(4.0))
                                .h(px(1.0))
                                .bg(c(t.divider))
                                .into_any_element();
                        };
                        let keys = match &what {
                            MenuDo::Action(a) => crate::keymap::shortcut_label(&**a),
                            _ => None,
                        };
                        div()
                            .id(("menu-item", i))
                            .h(px(24.0))
                            .px_2()
                            .rounded_sm()
                            .flex()
                            .items_center()
                            .justify_between()
                            .hover(|s| s.bg(c(t.selected)))
                            .child(label)
                            .children(keys.map(|k| div().text_color(c(t.faint)).child(k)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |ws, _: &MouseDownEvent, window, cx| {
                                    ws.menu_do(&what, window, cx);
                                    cx.stop_propagation();
                                }),
                            )
                            .into_any_element()
                    })),
            )
    }
}

impl Workspace {
    /// The pane area: panes, divider handles, the drag preview, and the
    /// canvas that measures it.
    #[allow(clippy::too_many_arguments)]
    fn pane_area(
        &self,
        entity: Entity<Workspace>,
        m: terminal_render::CellMetrics,
        panes: Vec<gpui::AnyElement>,
        handles: Vec<gpui::AnyElement>,
        preview: Option<gpui::AnyElement>,
        notice: Option<gpui::AnyElement>,
        t: crate::theme::Theme,
    ) -> gpui::Div {
        div()
            .relative()
            .flex_1()
            .overflow_hidden()
            // tmux leaves one cell between panes; the divider handles draw
            // a hairline in it.
            .bg(c(t.background))
            .children(notice)
            // The rows' own area: a pane reaches `PANE_PAD_ROWS` past it,
            // above and below.
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(PANE_PAD_ROWS))
                    .bottom(px(PANE_PAD_ROWS))
                    .children(panes)
                    .children(handles)
                    .children(preview)
                    // Measures the area for window sizing.
                    .child({
                        let entity = entity.clone();
                        gpui::canvas(
                            |_, _, _| (),
                            move |bounds, _, window, cx| {
                                entity.update(cx, |ws, _| {
                                    ws.origin = Some(bounds.origin);
                                    ws.cell = Some((m.width, m.height));
                                });
                                // A drag follows the pointer anywhere until
                                // the button comes up.
                                let e = entity.clone();
                                window.on_mouse_event(
                                    move |ev: &gpui::MouseMoveEvent, phase, _, cx| {
                                        if phase == gpui::DispatchPhase::Bubble {
                                            e.update(cx, |ws, cx| {
                                                if ws.drag.is_some() {
                                                    ws.drag_to(ev.position, cx);
                                                }
                                            });
                                        }
                                    },
                                );
                                let e = entity.clone();
                                window.on_mouse_event(
                                    move |_: &gpui::MouseUpEvent, phase, _, cx| {
                                        if phase == gpui::DispatchPhase::Bubble {
                                            e.update(cx, |ws, cx| {
                                                if ws.drag.is_some() {
                                                    ws.end_drag(cx);
                                                }
                                            });
                                        }
                                    },
                                );
                                let cols =
                                    (f32::from(bounds.size.width) / f32::from(m.width)).floor();
                                let rows =
                                    (f32::from(bounds.size.height) / f32::from(m.height)).floor();
                                if cols >= 2.0 && rows >= 2.0 {
                                    entity.update(cx, |ws, cx| {
                                        ws.area_painted(cols as u32, rows as u32, cx)
                                    });
                                }
                            },
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                    }),
            )
    }
}

/// Keep `workspace` current with the daemon's topology; never polls.
pub(crate) fn follow_topology(
    any: gpui::AnyWindowHandle,
    workspace: Entity<Workspace>,
    topology: Arc<TopologyFeed>,
    cx: &mut gpui::App,
) {
    let weak = workspace.downgrade();
    cx.spawn(async move |cx| {
        while topology.wake.recv().await.is_ok() {
            let t = topology.take().and_then(|u| u.topology);
            let alive = cx.update_window(any, |_, window, cx| {
                weak.update(cx, |ws, cx| match t {
                    Some(t) => {
                        // A host's prefix can be read once the host
                        // answers, which its topology shows.
                        crate::prefix::ensure(cx, &ws.via);
                        ws.update_topology(t, window, cx);
                    }
                    // A status change: redraw the status.
                    None => cx.notify(),
                })
                .is_ok()
            });
            if !matches!(alive, Ok(true)) {
                return;
            }
        }
    })
    .detach();
}

/// Which smoke a workspace window runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SmokeRun {
    /// `--smoke-workspace`.
    Workspace,
    /// `--smoke-workspace-restore`: the second launch.
    Restore,
    /// `--smoke-clipboard`: copy and paste in every kind of pane.
    Clipboard,
    /// `--smoke-web DIR`: a page in a web pane, captured before and after
    /// a scroll into DIR.
    #[cfg_attr(not(feature = "web"), allow(dead_code))]
    Web(PathBuf),
    /// `--smoke-web-restart`: the browser's profile after a restart.
    WebRestart,
    /// `--smoke-web-color DIR`: a Display P3 color, live and as the
    /// page's snapshot, in the color space `web.color` names.
    #[cfg_attr(not(feature = "web"), allow(dead_code))]
    WebColor(PathBuf),
    /// `--smoke-web-install HOW`: with no Dreamer Web at the first start,
    /// the component added (or found) the way `HOW` says.
    #[cfg_attr(not(feature = "web"), allow(dead_code))]
    WebInstall(InstallSmoke),
}

/// How `--smoke-web-install` adds Dreamer Web at a first start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InstallSmoke {
    /// The first-start offer's "Add", a web pane waiting for it.
    Offer,
    /// The offer's "Later", then the web pane's button.
    Later,
    /// A start after "Later": no offer, the pane's button still there.
    Remembered,
    /// A copy already on the system (one the gate offers in a private
    /// directory), used in place with no download.
    System,
    /// Another Dreamer version's component in the data directory (Dreamer
    /// was updated): replaced with this version's at the start, unasked.
    Stale,
}

impl InstallSmoke {
    pub(crate) fn parse(how: Option<&str>) -> Result<InstallSmoke, String> {
        match how {
            Some("offer") => Ok(InstallSmoke::Offer),
            Some("later") => Ok(InstallSmoke::Later),
            Some("remembered") => Ok(InstallSmoke::Remembered),
            Some("system") => Ok(InstallSmoke::System),
            Some("stale") => Ok(InstallSmoke::Stale),
            other => Err(format!(
                "--smoke-web-install takes offer, later, remembered, system, or stale, not {other:?}"
            )),
        }
    }
}

/// What a window shows first.
#[derive(Debug, Clone)]
pub(crate) enum Start {
    /// A saved window's session (by id on the same tmux server, else by
    /// name), or with none the first session.
    Saved(Option<DesktopState>),
    /// A new session of its own, as a terminal's new window is a new shell.
    NewSession,
}

/// A smoke run: windows save their arrangement only in a private
/// directory the run was given (`DREAMER_DESKTOP_STATE_DIR`), never the
/// user's, including windows a smoke opens itself.
pub(crate) static SMOKE_RUN: AtomicBool = AtomicBool::new(false);

/// The one store of every window's arrangement for this process, if this
/// run saves one.
fn store() -> Option<Arc<DesktopStore>> {
    static STORE: std::sync::OnceLock<Option<Arc<DesktopStore>>> = std::sync::OnceLock::new();
    if SMOKE_RUN.load(Ordering::Relaxed) && std::env::var_os("DREAMER_DESKTOP_STATE_DIR").is_none()
    {
        return None;
    }
    STORE
        .get_or_init(|| {
            workspace_config::desktop_state::desktop_state_path()
                .map(|p| Arc::new(DesktopStore::new(p)))
        })
        .clone()
}

/// Windows' keys in the store, in opening order.
static NEXT_KEY: AtomicU64 = AtomicU64::new(1);

/// What a new window asks the daemon for: a new session running the
/// default shell in the home directory (tmux names it).
pub(crate) fn new_session_action(home: Option<PathBuf>) -> api::action::Kind {
    api::action::Kind::NewSession(api::NewSession {
        cwd: home
            .filter(|h| h.is_absolute())
            .map(|h| h.display().to_string()),
        ..api::NewSession::default()
    })
}

/// The session pane `pane` belongs to in `t`.
fn session_of_pane(t: &api::Topology, pane: u32) -> Option<u32> {
    let window = t.panes.iter().find(|p| p.id == pane)?.window;
    t.windows
        .iter()
        .find(|w| w.id == window)?
        .sessions
        .first()
        .copied()
}

/// Window `key` was closed: drop its entry from `store` and write the
/// rest, off the UI thread.
fn forget(store: Option<Arc<DesktopStore>>, key: u64, cx: &mut gpui::App) {
    if let Some(store) = store {
        store.forget(key);
        cx.background_spawn(async move {
            let _ = store.save();
        })
        .detach();
    }
}

/// Whether `new` describes another run of the tmux server than the one
/// `shown` came from. Session, window and pane ids start over with each
/// run, so a view never carries what it shows, or the sizes it asked for,
/// from one to the next.
fn server_ended(shown: Option<&api::Topology>, new: &api::Topology) -> bool {
    shown.is_some_and(|old| {
        old.endpoint == new.endpoint
            && old.incarnation != 0
            && new.incarnation != 0
            && old.incarnation != new.incarnation
    })
}

/// Close `window` (Close Window): it is not opened again at the next
/// launch. Its tmux session keeps running.
pub(crate) fn close_window(window: &mut Window, cx: &mut gpui::App) {
    if let Some(Some(ws)) = window.root::<Workspace>() {
        let (store, key) = {
            let w = ws.read(cx);
            (w.store.clone(), w.state_key)
        };
        forget(store, key, cx);
    }
    window.remove_window();
}

/// Open a workspace window following the daemon `launch` names. With
/// `smoke` (the daemon's arguments, to find the isolated tmux), run that
/// smoke.
pub(crate) fn open(
    cx: &mut gpui::App,
    launch: client::Launch,
    smoke: Option<(Vec<String>, SmokeRun)>,
    open_at_start: Vec<String>,
    start: Start,
) -> Result<(), String> {
    open_via(cx, launch, replica::Via::Local, smoke, open_at_start, start).map(drop)
}

/// At launch: every window saved last time, each on its own session, or
/// one window when none was saved. The first runs `smoke`, if any.
pub(crate) fn open_saved(
    cx: &mut gpui::App,
    launch: client::Launch,
    smoke: Option<(Vec<String>, SmokeRun)>,
    open_at_start: Vec<String>,
) -> Result<(), String> {
    let saved = store()
        .and_then(|s| workspace_config::desktop_state::load_desktop(s.path()))
        .unwrap_or_default();
    let mut windows = saved.into_iter().map(Some).collect::<Vec<_>>();
    if windows.is_empty() {
        windows.push(None);
    }
    let mut first = Some((smoke, open_at_start));
    for w in windows {
        let (smoke, open_at_start) = first.take().unwrap_or_default();
        // A window that showed a host shows it again, connected first.
        let via = match w.as_ref().and_then(|w| w.host.clone()) {
            Some(host) => {
                replica::hosts::connect_once(launch.clone(), host.clone());
                replica::Via::Host(host)
            }
            None => replica::Via::Local,
        };
        open_via(
            cx,
            launch.clone(),
            via,
            smoke,
            open_at_start,
            Start::Saved(w),
        )?;
    }
    Ok(())
}

/// The connection a window's prefix layer asks tmux through, once per
/// process, and the key options of the tmux this window shows: the local
/// daemon's, or a host's, which the local daemon reaches.
fn tmux_keys(socket: &std::path::Path, via: &replica::Via, cx: &mut gpui::App) {
    if crate::TMUX_BUFFERS.get().is_none()
        && let Ok(b) = replica::clipboard::TmuxBuffers::start(socket.to_path_buf())
    {
        let _ = crate::TMUX_BUFFERS.set(b);
    }
    crate::prefix::refresh(cx, via);
}

/// What a window on this machine's own tmux brings up, once per process:
/// the follower of tmux's paste buffers and the server of pane images.
fn local_services(any: gpui::AnyWindowHandle, socket: PathBuf, cx: &mut gpui::App) {
    static FOLLOWING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    tmux_keys(&socket, &replica::Via::Local, cx);
    // tmux's paste buffers: one follower per process, for the local
    // daemon. A copy in tmux reaches the clipboard when the settings say
    // so, under the same rule as a program's clipboard write. A host's
    // copies are not followed.
    if let Some(b) = crate::TMUX_BUFFERS.get()
        && !FOLLOWING.swap(true, std::sync::atomic::Ordering::AcqRel)
    {
        let copied = b.copied.clone();
        cx.spawn(async move |cx| {
            while let Ok(text) = copied.recv().await {
                let _ = cx.update_window(any, |_, window, cx| {
                    use workspace_config::ClipboardWrite;
                    let (from, write) =
                        crate::live::with(|l| (l.clipboard_tmux.from_tmux(), l.clipboard))
                            .unwrap_or((false, ClipboardWrite::Deny));
                    let allowed = from
                        && match write {
                            ClipboardWrite::Deny => false,
                            ClipboardWrite::Allow => true,
                            ClipboardWrite::Focused => {
                                window.is_window_active() || crate::clip::in_memory()
                            }
                        };
                    if allowed {
                        crate::clip::write(cx, text);
                    }
                });
            }
        })
        .detach();
    }
    // Images of panes for `dream app preview --png`: one server per
    // process, for the local daemon.
    crate::capture::serve(socket, cx);
}

/// The local topology feed, started when the process starts so the
/// daemon connection and the first topology overlap GPUI's own startup.
/// The first local window takes it; later windows start their own.
pub(crate) static EARLY_TOPOLOGY: std::sync::Mutex<Option<Arc<TopologyFeed>>> =
    std::sync::Mutex::new(None);

/// Run the remote smoke in a window opened with [`open_via`].
pub(crate) fn smoke_remote(
    cx: &mut gpui::App,
    window: (gpui::AnyWindowHandle, gpui::WeakEntity<Workspace>),
) {
    let (any, ws) = window;
    cx.spawn(async move |cx| smoke::remote(any, ws, cx).await)
        .detach();
}

/// Run the web smoke's host checks in a window opened with [`open_via`].
#[cfg(feature = "web")]
pub(crate) fn smoke_web_host(
    cx: &mut gpui::App,
    window: (gpui::AnyWindowHandle, gpui::WeakEntity<Workspace>),
) {
    let (any, ws) = window;
    cx.spawn(async move |cx| smoke::web::host(any, ws, cx).await)
        .detach();
}

/// Like [`open`], showing the tmux reached `via` (a host, through the
/// local daemon's coordinator).
pub(crate) fn open_via(
    cx: &mut gpui::App,
    launch: client::Launch,
    via: replica::Via,
    smoke: Option<(Vec<String>, SmokeRun)>,
    open_at_start: Vec<String>,
    start: Start,
) -> Result<(gpui::AnyWindowHandle, gpui::WeakEntity<Workspace>), String> {
    use gpui::{Bounds, WindowBounds, WindowOptions, size};
    let socket = launch.socket.clone();
    let daemon_args = launch.args.clone();
    let bench_daemon = daemon_args.clone();
    let socket_for_buffers = launch.socket.clone();
    let early = (via == replica::Via::Local)
        .then(|| EARLY_TOPOLOGY.lock().ok().and_then(|mut t| t.take()))
        .flatten();
    let topology = match early {
        Some(t) => t,
        None => Arc::new(
            TopologyFeed::start_via(socket.clone(), via.clone(), Some(launch))
                .map_err(|e| format!("cannot follow the tmux topology: {e}"))?,
        ),
    };
    // The saved arrangement. A smoke run uses one only in a private
    // directory it was given, never the user's. A host's window does not
    // save one: the arrangement is the local tmux's.
    let store = store();
    let key = NEXT_KEY.fetch_add(1, Ordering::Relaxed);
    let (saved, new_session) = match start {
        Start::Saved(s) => (s, false),
        Start::NewSession => (None, true),
    };
    // A new window sits a little below and right of the active one, as
    // new windows cascade in a terminal.
    let cascade = new_session
        .then(|| cx.active_window())
        .flatten()
        .and_then(|w| w.update(cx, |_, window, _| window.bounds()).ok())
        .map(|b| {
            let step = px(28.0);
            Bounds::new(gpui::point(b.origin.x + step, b.origin.y + step), b.size)
        });
    let bounds = match saved.as_ref().and_then(|s| s.bounds) {
        Some([x, y, w, h]) if w >= 200.0 && h >= 120.0 => {
            Bounds::new(gpui::point(px(x), px(y)), size(px(w), px(h)))
        }
        _ => cascade.unwrap_or_else(|| Bounds::centered(None, size(px(1000.), px(560.)), cx)),
    };
    let asked = new_session.then(|| {
        topology.act_then(new_session_action(
            std::env::var_os("HOME").map(PathBuf::from),
        ))
    });
    let closing = store.clone();
    let t = topology.clone();
    let decorations = crate::live::with(|l| l.decorations).unwrap_or_default();
    let window = cx
        .open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                app_id: Some(crate::APP_ID.into()),
                // macOS: no separate system title bar; the tab strip, in
                // the theme's colors, is the title bar.
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some("Dreamer".into()),
                    appears_transparent: cfg!(target_os = "macos"),
                    traffic_light_position: cfg!(target_os = "macos")
                        .then(|| gpui::point(px(12.0), px((TAB_STRIP - 14.0) / 2.0))),
                }),
                window_decorations: (decorations == workspace_config::Decorations::None)
                    .then_some(gpui::WindowDecorations::Client),
                // A bench run measures the app, not GPUI's unfocused limit.
                inactive_frame_interval: if crate::bench_gui::requested() {
                    None
                } else {
                    WindowOptions::default().inactive_frame_interval
                },
                ..Default::default()
            },
            |window, cx| {
                // Linux took its decorations from the options above.
                if cfg!(target_os = "macos") {
                    decorate(window, decorations);
                }
                let ws = cx.new(|cx| {
                    let mut ws = Workspace::fresh(
                        cx,
                        window,
                        t,
                        socket,
                        daemon_args,
                        via.clone(),
                        store,
                        key,
                        saved,
                    );
                    if new_session {
                        ws.opening = Opening::Asked;
                    }
                    ws
                });
                // Closed from its own button: not opened again at the
                // next launch.
                window.on_window_should_close(cx, move |_, cx| {
                    forget(closing.clone(), key, cx);
                    true
                });
                let focus = ws.read(cx).focus.clone();
                window.focus(&focus, cx);
                ws
            },
        )
        .map_err(|e| format!("could not open a window: {e:#}"))?;
    let any: gpui::AnyWindowHandle = window.into();
    let ws = window
        .update(cx, |_, _, cx| cx.entity())
        .map_err(|e| format!("{e:#}"))?;
    follow_topology(any, ws.clone(), topology, cx);
    if let Some(asked) = asked {
        // The new session's first pane, or (if the daemon could not make
        // one) the usual choice.
        let weak = ws.downgrade();
        cx.spawn(async move |cx| {
            let pane = asked.recv().await.ok().flatten().and_then(|r| {
                (r.state == api::ActionState::Completed as i32)
                    .then_some(r.new_pane)
                    .flatten()
            });
            if pane.is_none() {
                eprintln!("dreamer: the new window's session could not be made; showing another");
            }
            let _ = cx.update_window(any, |_, window, cx| {
                weak.update(cx, |ws, cx| {
                    ws.opening = match pane {
                        Some(p) => Opening::Pane(p, std::time::Instant::now()),
                        None => Opening::Ready,
                    };
                    if let Some(t) = ws.current.clone() {
                        ws.update_topology(t, window, cx);
                    }
                })
            });
        })
        .detach();
    }
    if !open_at_start.is_empty() {
        let _ = window.update(cx, |ws, window, cx| {
            if open_at_start.iter().any(|o| o == "sidebar") && !ws.sidebar {
                ws.toggle_sidebar(cx);
            }
            if open_at_start.iter().any(|o| o == "palette") {
                ws.open_palette(window, cx);
            }
            ws.rename_at_start = open_at_start.iter().any(|o| o == "rename");
            ws.menu_at_start = open_at_start.iter().any(|o| o == "tab-menu");
        });
    }
    if via == replica::Via::Local {
        local_services(any, socket_for_buffers.clone(), cx);
    } else {
        tmux_keys(&socket_for_buffers, &via, cx);
    }
    // The GUI benchmark (`cargo xtask bench gui`): measures this window.
    if via == replica::Via::Local
        && let Some(out) = std::env::var_os("DREAMER_BENCH_GUI")
    {
        let weak = ws.downgrade();
        let daemon = bench_daemon;
        cx.spawn(async move |cx| crate::bench_gui::run(any, weak, daemon, out.into(), cx).await)
            .detach();
    }
    if let Some((daemon, run)) = smoke {
        let weak = ws.downgrade();
        match run {
            SmokeRun::Restore => cx
                .spawn(async move |cx| smoke::restore(any, weak, cx).await)
                .detach(),
            SmokeRun::Workspace => cx
                .spawn(async move |cx| smoke::run(any, weak, daemon, cx).await)
                .detach(),
            SmokeRun::Clipboard => cx
                .spawn(async move |cx| smoke::clipboard::run(any, weak, daemon, cx).await)
                .detach(),
            #[cfg(feature = "web")]
            SmokeRun::Web(out) => cx
                .spawn(async move |cx| smoke::web::run(any, weak, out, cx).await)
                .detach(),
            #[cfg(feature = "web")]
            SmokeRun::WebRestart => cx
                .spawn(async move |cx| smoke::web::restart(any, weak, cx).await)
                .detach(),
            #[cfg(feature = "web")]
            SmokeRun::WebColor(out) => cx
                .spawn(async move |cx| smoke::web::color(any, weak, out, cx).await)
                .detach(),
            #[cfg(feature = "web")]
            SmokeRun::WebInstall(how) => cx
                .spawn(async move |cx| smoke::web::install(any, weak, how, cx).await)
                .detach(),
            #[cfg(not(feature = "web"))]
            SmokeRun::Web(_)
            | SmokeRun::WebRestart
            | SmokeRun::WebInstall(_)
            | SmokeRun::WebColor(_) => {
                let _ = daemon;
                eprintln!("smoke: this build has no web engine (the `web` feature)");
                std::process::exit(6);
            }
        }
    }
    Ok((any, ws.downgrade()))
}

mod smoke {
    //! `dreamer --smoke-workspace`: against an isolated tmux whose session
    //! `main` has two windows, the first split into three panes, each pane
    //! having printed `READY-%<pane id>`.

    mod approvals;
    pub(super) mod clipboard;
    mod envview;
    mod pinned;
    mod view_panes;
    #[cfg(feature = "web")]
    pub(super) mod web;
    #[cfg(all(feature = "web", target_os = "linux"))]
    mod x11;

    use std::time::{Duration, Instant};

    use gpui::{AnyWindowHandle, AppContext as _, AsyncApp, WeakEntity};

    use super::Workspace;

    fn fail(why: &str) -> ! {
        eprintln!("smoke: {why}");
        std::process::exit(3)
    }

    /// Read from the workspace (and its panes) on the UI thread.
    fn read<T>(
        any: AnyWindowHandle,
        ws: &WeakEntity<Workspace>,
        cx: &mut AsyncApp,
        f: impl FnOnce(&Workspace, &gpui::App) -> T,
    ) -> Option<T> {
        cx.update_window(any, |_, _, cx| ws.read_with(cx, |w, cx| f(w, cx)).ok())
            .ok()
            .flatten()
    }

    /// Poll (smoke only) until `check` holds or 10 s pass.
    async fn wait_for(
        any: AnyWindowHandle,
        ws: &WeakEntity<Workspace>,
        cx: &mut AsyncApp,
        what: &str,
        check: impl Fn(&Workspace, &gpui::App) -> bool,
    ) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while read(any, ws, cx, &check) != Some(true) {
            if Instant::now() > deadline {
                crate::stalled(any, cx, &format!("never saw: {what}")).await;
            }
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
        }
    }

    /// Every visible pane shows its own `READY-%<id>` line.
    fn panes_ready(ws: &Workspace, cx: &gpui::App, n: usize) -> bool {
        let ids = ws.pane_ids();
        ids.len() == n
            && ids.iter().all(|id| {
                ws.pane_shell(*id).is_some_and(|s| {
                    s.read(cx)
                        .frame
                        .text_dump()
                        .contains(&format!("READY-%{id}"))
                })
            })
    }

    fn tmux(daemon: &[String], args: &[&str]) {
        let opt = |name: &str| {
            daemon
                .iter()
                .position(|a| a == name)
                .and_then(|i| daemon.get(i + 1))
                .cloned()
        };
        let program = opt("--tmux").unwrap_or_else(|| "tmux".into());
        let Some(socket) = opt("--tmux-socket") else {
            fail("the workspace smoke needs an isolated tmux (-L)")
        };
        let ok = std::process::Command::new(program)
            .args(["-L", &socket])
            .args(args)
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            fail(&format!("tmux {args:?} failed"));
        }
    }

    fn tmux_output(daemon: &[String], args: &[&str]) -> String {
        let opt = |name: &str| {
            daemon
                .iter()
                .position(|a| a == name)
                .and_then(|i| daemon.get(i + 1))
                .cloned()
        };
        let program = opt("--tmux").unwrap_or_else(|| "tmux".into());
        let socket = opt("--tmux-socket").unwrap_or_default();
        std::process::Command::new(program)
            .args(["-L", &socket])
            .args(args)
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default()
    }

    /// Text into `pane`, through its feed (and so through the coordinator
    /// for a host).
    fn send_text(
        any: AnyWindowHandle,
        ws: &WeakEntity<Workspace>,
        cx: &mut AsyncApp,
        pane: u32,
        text: &str,
    ) {
        let text = text.to_owned();
        let _ = cx.update_window(any, move |_, _, cx| {
            let _ = ws.read_with(cx, |w, cx| {
                if let Some(s) = w.pane_shell(pane) {
                    s.read(cx)
                        .send_all([api::terminal_input::Event::Text(api::TextInput { text })]);
                }
            });
        });
    }

    /// The last line with anything on it that `pane` shows.
    fn pane_last_line(w: &Workspace, cx: &gpui::App, pane: u32) -> Option<String> {
        crate::last_line(&w.pane_shell(pane)?.read(cx).frame)
    }

    /// Wait until the shell in `pane` is at its prompt (see
    /// `crate::at_prompt`). Before anything is typed into a shell by another
    /// way than `type_line`.
    async fn wait_prompt(
        any: AnyWindowHandle,
        ws: &WeakEntity<Workspace>,
        cx: &mut AsyncApp,
        pane: u32,
    ) {
        let what = format!("the shell in pane %{pane} at its prompt");
        wait_long(any, ws, cx, &what, PROMPT_WAIT, move |w, cx| {
            w.pane_shell(pane)
                .is_some_and(|s| crate::at_prompt(&s.read(cx).frame))
        })
        .await;
    }

    /// How long a shell may take to come to its prompt, or the pane to show
    /// what was typed (a host's pane is fed over its connection).
    const PROMPT_WAIT: Duration = Duration::from_secs(20);

    /// Type a command line into the shell in `pane`, once the shell waits
    /// for one, and press Enter once the pane shows the typed text: the
    /// command's output is then on lines of its own, and the prompt this
    /// line was typed at is no longer the pane's last line.
    async fn type_line(
        any: AnyWindowHandle,
        ws: &WeakEntity<Workspace>,
        cx: &mut AsyncApp,
        pane: u32,
        line: &str,
    ) {
        wait_prompt(any, ws, cx, pane).await;
        let before = read(any, ws, cx, |w, cx| pane_last_line(w, cx, pane)).flatten();
        send_text(any, ws, cx, pane, line);
        let what = format!("the line typed into pane %{pane}");
        wait_long(any, ws, cx, &what, PROMPT_WAIT, move |w, cx| {
            pane_last_line(w, cx, pane) != before
        })
        .await;
        send_text(any, ws, cx, pane, "\r");
    }

    /// A command line into the shell in the first visible pane.
    async fn type_into_first(
        any: AnyWindowHandle,
        ws: &WeakEntity<Workspace>,
        cx: &mut AsyncApp,
        line: &str,
    ) {
        let pane = read(any, ws, cx, |w, _| w.pane_ids().first().copied())
            .flatten()
            .unwrap_or_else(|| fail("no pane to type into"));
        type_line(any, ws, cx, pane, line).await;
    }

    fn first_pane_has_line(w: &Workspace, cx: &gpui::App, line: &str) -> bool {
        w.pane_ids()
            .first()
            .and_then(|id| w.pane_shell(*id))
            .is_some_and(|s| {
                s.read(cx)
                    .frame
                    .text_dump()
                    .lines()
                    .any(|l| l.trim_end() == line)
            })
    }

    fn panes_following(w: &Workspace, cx: &gpui::App) -> bool {
        let ids = w.pane_ids();
        !ids.is_empty()
            && ids.iter().all(|id| {
                w.pane_shell(*id).is_some_and(|s| {
                    s.read(cx)
                        .feed
                        .as_ref()
                        .is_some_and(|f| matches!(f.status(), replica::feed::FeedStatus::Following))
                })
            })
    }

    /// `dreamer --smoke-remote --host NAME`: a host's session through the
    /// local daemon's coordinator. Its pane shows what the host's tmux has
    /// (`READY-REMOTE`); typed text reaches it; disconnecting the host marks
    /// the window stale and keeps the pane's content; reconnecting resumes.
    pub(super) async fn remote(any: AnyWindowHandle, ws: WeakEntity<Workspace>, cx: &mut AsyncApp) {
        let host = read(any, &ws, cx, |w, _| w.via.host().map(str::to_owned))
            .flatten()
            .unwrap_or_else(|| fail("the remote smoke needs --host"));
        let deadline = Duration::from_secs(20);
        wait_long(any, &ws, cx, "the host's pane", deadline, |w, cx| {
            panes_following(w, cx) && first_pane_has_line(w, cx, "READY-REMOTE")
        })
        .await;
        println!("smoke: host `{host}`: its session's pane is shown through the coordinator");
        type_into_first(any, &ws, cx, "echo REMOTE-$((6*7))").await;
        wait_long(any, &ws, cx, "REMOTE-42", deadline, |w, cx| {
            first_pane_has_line(w, cx, "REMOTE-42")
        })
        .await;
        println!("smoke: text typed in the window ran on the host: REMOTE-42");
        // tmux's prefix in the host's window is the host's own (C-a here,
        // where this machine's is C-b), and the key after it runs on the
        // host: prefix , asks in the pane and renames the host's window.
        let named = |w: &Workspace| w.active_window().map(|x| x.name.clone());
        let before = read(any, &ws, cx, |w, _| named(w)).flatten();
        let via = replica::Via::Host(host.clone());
        let host_prefix = replica::keys::Key {
            code: replica::keys::Code::Char('a'),
            ctrl: true,
            alt: false,
            shift: false,
        };
        wait_long(any, &ws, cx, "the host's prefix (C-a) read", deadline, {
            let via = via.clone();
            move |_, cx| {
                crate::prefix::ensure(cx, &via);
                crate::prefix::is_prefix(&via, &host_prefix)
            }
        })
        .await;
        if crate::prefix::is_prefix(&replica::Via::Local, &host_prefix) {
            fail("the host's prefix was taken for this machine's");
        }
        clipboard::press(any, cx, &["ctrl-a", ",", "ctrl-u", "f", "a", "r", "enter"]);
        wait_long(
            any,
            &ws,
            cx,
            "the host's window renamed by its prefix and `,`",
            deadline,
            |w, _| named(w).as_deref() == Some("far"),
        )
        .await;
        println!(
            "smoke: the host's prefix (C-a) and `,` asked in the pane and renamed the host's window from {before:?} to \"far\""
        );

        let socket = read(any, &ws, cx, |w, _| w.socket.clone())
            .unwrap_or_else(|| fail("the window went away"));
        let hosts = replica::hosts::HostsFeed::start(socket)
            .unwrap_or_else(|e| fail(&format!("hosts feed: {e}")));
        let stale = |w: &Workspace| {
            matches!(
                w.topology.status(),
                replica::topology::TopologyStatus::Reconnecting(_)
            )
        };
        hosts.disconnect(&host);
        wait_long(any, &ws, cx, "the window marked stale", deadline, |w, _| {
            stale(w)
        })
        .await;
        if read(any, &ws, cx, |w, cx| {
            first_pane_has_line(w, cx, "REMOTE-42")
        }) != Some(true)
        {
            fail("the pane lost its content when the host went away");
        }
        println!(
            "smoke: disconnecting the host marked the window stale and the pane kept its content"
        );
        hosts.reconnect(&host);
        wait_long(
            any,
            &ws,
            cx,
            "the window current again",
            deadline,
            |w, cx| !stale(w) && panes_following(w, cx),
        )
        .await;
        type_into_first(any, &ws, cx, "echo BACK-$((2+3))").await;
        wait_long(any, &ws, cx, "BACK-5", deadline, |w, cx| {
            first_pane_has_line(w, cx, "BACK-5")
        })
        .await;
        println!(
            "smoke: reconnecting resumed the window, and typing reached the host again: BACK-5"
        );
        // The place strip: this window shows this machine's tmux, then the
        // host again. Each switch replaces the window's workspace.
        let switch = |cx: &mut AsyncApp, ws: &WeakEntity<Workspace>, via: replica::Via| {
            let _ = cx.update_window(any, |_, window, cx| {
                if let Some(ws) = ws.upgrade() {
                    ws.update(cx, |w, cx| w.switch_place(via, window, cx));
                }
            });
        };
        let shown = |cx: &mut AsyncApp| {
            cx.update_window(any, |_, window, _| {
                window.root::<Workspace>().flatten().map(|w| w.downgrade())
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| fail("the window has no workspace"))
        };
        switch(cx, &ws, replica::Via::Local);
        let deadline_at = Instant::now() + deadline;
        let ws = loop {
            let now = shown(cx);
            if read(any, &now, cx, |w, _| w.via == replica::Via::Local) == Some(true) {
                break now;
            }
            if Instant::now() > deadline_at {
                fail("never saw: the window's workspace replaced by the local one");
            }
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
        };
        wait_long(any, &ws, cx, "this machine's panes", deadline, |w, cx| {
            !w.pane_ids().is_empty()
                && panes_following(w, cx)
                && !first_pane_has_line(w, cx, "BACK-5")
        })
        .await;
        println!("smoke: the place strip showed this machine's tmux in the same window");
        switch(cx, &ws, replica::Via::Host(host.clone()));
        let deadline_at = Instant::now() + deadline;
        let ws = loop {
            let now = shown(cx);
            if read(any, &now, cx, |w, _| w.via.host() == Some(host.as_str())) == Some(true) {
                break now;
            }
            if Instant::now() > deadline_at {
                fail("never saw: the window's workspace replaced by the host's");
            }
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
        };
        wait_long(any, &ws, cx, "the host's pane again", deadline, |w, cx| {
            panes_following(w, cx) && first_pane_has_line(w, cx, "BACK-5")
        })
        .await;
        type_into_first(any, &ws, cx, "echo AGAIN-$((4+4))").await;
        wait_long(any, &ws, cx, "AGAIN-8", deadline, |w, cx| {
            first_pane_has_line(w, cx, "AGAIN-8")
        })
        .await;
        println!(
            "smoke: and host `{host}` again, with its pane's content, and typing reached it: AGAIN-8"
        );
        profiles(any, &ws, cx).await;
        themes(any, &ws, cx).await;
        std::process::exit(0);
    }

    /// Host profiles edited through the palette form: add one, change its
    /// tags, remove it. Each change lands in hosts.yaml (the smoke's private
    /// configuration directory), and the other profile is kept intact.
    async fn profiles(any: AnyWindowHandle, ws: &WeakEntity<Workspace>, cx: &mut AsyncApp) {
        let Some(path) = workspace_config::hosts::hosts_path() else {
            fail("no configuration directory");
        };
        if std::env::var_os("DREAMER_CONFIG_DIR").is_none() {
            fail("the profile smoke needs a private DREAMER_CONFIG_DIR");
        }
        let original = workspace_config::hosts::load_hosts().unwrap_or_default();
        let file_has = |want: &dyn Fn(&[workspace_config::hosts::HostProfile]) -> bool| {
            workspace_config::hosts::load_hosts().is_ok_and(|p| want(&p))
        };
        async fn until(cx: &mut AsyncApp, what: &str, ok: impl Fn() -> bool) {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !ok() {
                if Instant::now() > deadline {
                    fail(&format!("never saw: {what}"));
                }
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
            }
        }
        palette(any, ws, cx, "add a host profile");
        palette_more(any, ws, cx, "smoke-added");
        palette_more(any, ws, cx, "me@smoke-dest");
        for _ in 0..3 {
            palette_more(any, ws, cx, "");
        }
        until(cx, "the added profile in hosts.yaml", || {
            file_has(&|p| {
                p.iter()
                    .any(|h| h.name == "smoke-added" && h.destination == "me@smoke-dest")
            })
        })
        .await;
        // Edit: the form opens filled in; go to Tags and submit.
        palette(any, ws, cx, "edit a host profile");
        palette_more(any, ws, cx, "smoke-added");
        wait_for(any, ws, cx, "the edit form", |w, _| {
            matches!(
                w.palette.as_ref().map(|p| &p.stage),
                Some(crate::palette::Stage::Form(f)) if f.fields[1].1 == "me@smoke-dest"
            )
        })
        .await;
        let _ = cx.update_window(any, |_, window, cx| {
            if let Some(ws) = ws.upgrade() {
                ws.update(cx, |w, cx| {
                    if let Some(p) = w.palette.as_mut() {
                        p.move_selection(false);
                        "lab".chars().for_each(|c| p.type_char(c));
                    }
                    w.palette_enter(window, cx);
                });
            }
        });
        until(cx, "the edited tags", || {
            file_has(&|p| {
                p.iter()
                    .any(|h| h.name == "smoke-added" && h.tags == ["lab"])
            })
        })
        .await;
        palette(any, ws, cx, "remove a host profile");
        palette_more(any, ws, cx, "smoke-added");
        until(cx, "the profile removed", || {
            file_has(&|p| !p.iter().any(|h| h.name == "smoke-added"))
        })
        .await;
        let after = workspace_config::hosts::load_hosts().unwrap_or_default();
        if after != original {
            fail(&format!(
                "other profiles changed: {original:?} -> {after:?}"
            ));
        }
        println!(
            "smoke: a host profile was added, edited, and removed from the palette ({})",
            path.display()
        );
    }

    /// Choosing a theme from the palette: the highlighted theme is written
    /// to dreamer.yaml for the terminals and drawn in the chrome; Escape
    /// puts the file back byte for byte; Enter keeps the theme, which is
    /// then in force.
    async fn themes(any: AnyWindowHandle, ws: &WeakEntity<Workspace>, cx: &mut AsyncApp) {
        if std::env::var_os("DREAMER_CONFIG_DIR").is_none() {
            fail("the theme smoke needs a private DREAMER_CONFIG_DIR");
        }
        let Some(path) = workspace_config::settings_path() else {
            fail("no configuration directory");
        };
        let original = std::fs::read_to_string(&path).ok();
        let file = || std::fs::read_to_string(&path).ok();
        async fn until(cx: &mut AsyncApp, what: &str, ok: impl Fn() -> bool) {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !ok() {
                if Instant::now() > deadline {
                    fail(&format!("never saw: {what}"));
                }
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
            }
        }
        // Type into the theme list as keys would, previewing as they do.
        let choose = |cx: &mut AsyncApp, typed: &str| {
            let typed = typed.to_owned();
            let _ = cx.update_window(any, |_, window, cx| {
                if let Some(ws) = ws.upgrade() {
                    ws.update(cx, |w, cx| {
                        w.open_palette(window, cx);
                        if let Some(p) = w.palette.as_mut() {
                            "theme".chars().for_each(|c| p.type_char(c));
                        }
                        w.palette_enter(window, cx);
                        if let Some(p) = w.palette.as_mut() {
                            typed.chars().for_each(|c| p.type_char(c));
                        }
                        w.preview_theme(cx);
                    });
                }
            });
        };
        let chrome = |cx: &mut AsyncApp| {
            cx.update(|_| crate::live::with(|l| l.preview.map(|t| t.background)).flatten())
        };
        let nord = crate::theme::for_scheme(
            terminal_ghostty::core::schemes::find("nord").unwrap_or_else(|| fail("no nord")),
        );
        choose(cx, "nord");
        if chrome(cx) != Some(nord.background) {
            fail("the chrome did not preview the highlighted theme");
        }
        until(cx, "the previewed theme in dreamer.yaml", || {
            file().is_some_and(|t| t.contains("theme: \"nord\""))
        })
        .await;
        let _ = cx.update_window(any, |_, window, cx| {
            if let Some(ws) = ws.upgrade() {
                ws.update(cx, |w, cx| w.close_palette(window, cx));
            }
        });
        until(cx, "dreamer.yaml put back as it was", || file() == original).await;
        if chrome(cx).is_some() {
            fail("the chrome kept the preview after Escape");
        }
        choose(cx, "gruvbox dark");
        let _ = cx.update_window(any, |_, window, cx| {
            if let Some(ws) = ws.upgrade() {
                ws.update(cx, |w, cx| w.palette_enter(window, cx));
            }
        });
        let kept = || crate::live::with(|l| l.scheme.name).unwrap_or_default();
        until(cx, "the chosen theme in force and in dreamer.yaml", || {
            kept().starts_with("gruvbox-dark")
                && file().is_some_and(|t| t.contains(&format!("theme: \"{}\"", kept())))
        })
        .await;
        let name = kept();
        let _ = workspace_config::edit::restore(&path, original.as_deref());
        println!(
            "smoke: a theme was previewed, put back, and chosen from the palette ({name}, {})",
            path.display()
        );
    }

    /// Like `wait_for`, with its own limit (a host connects over SSH).
    async fn wait_long(
        any: AnyWindowHandle,
        ws: &WeakEntity<Workspace>,
        cx: &mut AsyncApp,
        what: &str,
        limit: Duration,
        check: impl Fn(&Workspace, &gpui::App) -> bool,
    ) {
        let deadline = Instant::now() + limit;
        while read(any, ws, cx, &check) != Some(true) {
            if Instant::now() > deadline {
                crate::stalled(any, cx, &format!("never saw: {what}")).await;
            }
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
        }
    }

    /// Moving without knowing tmux: the shortcut for the pane on a side
    /// focuses it, here and in tmux, and the other way comes back; and
    /// the `prefix` label, a moment after the prefix, lists what the next
    /// key can do, from the server's own bindings.
    async fn pane_keys(any: AnyWindowHandle, ws: &WeakEntity<Workspace>, cx: &mut AsyncApp) {
        use replica::beside::Side;
        let chord = |side: Side| match (cfg!(target_os = "macos"), side) {
            (true, Side::Left) => "alt-cmd-left",
            (true, Side::Right) => "alt-cmd-right",
            (true, Side::Up) => "alt-cmd-up",
            (true, Side::Down) => "alt-cmd-down",
            (false, Side::Left) => "ctrl-shift-left",
            (false, Side::Right) => "ctrl-shift-right",
            (false, Side::Up) => "ctrl-shift-up",
            (false, Side::Down) => "ctrl-shift-down",
        };
        let (from, side, back, to) = read(any, ws, cx, |w, _| {
            [
                (Side::Left, Side::Right),
                (Side::Right, Side::Left),
                (Side::Up, Side::Down),
                (Side::Down, Side::Up),
            ]
            .into_iter()
            .find_map(|(side, back)| Some((w.focused?, side, back, w.beside(side)?)))
        })
        .flatten()
        .unwrap_or_else(|| fail("no pane beside the focused one"));
        let at = |pane: u32| {
            move |w: &Workspace, _: &gpui::App| {
                w.focused == Some(pane)
                    && w.active_window().and_then(|x| x.active_pane) == Some(pane)
            }
        };
        clipboard::press(any, cx, &[chord(side)]);
        wait_for(any, ws, cx, "focus on the pane beside", at(to)).await;
        // The pane come from was focused last, so it is the one beside.
        clipboard::press(any, cx, &[chord(back)]);
        wait_for(any, ws, cx, "focus back on the pane come from", at(from)).await;
        println!(
            "smoke: {} focused pane %{to} beside %{from}, here and in tmux, and {} came back",
            chord(side),
            chord(back)
        );

        // tmux's prefix, and then nothing: the label lists the keys.
        let via =
            read(any, ws, cx, |w, _| w.via.clone()).unwrap_or_else(|| fail("the window closed"));
        let prefix = replica::keys::Key {
            code: replica::keys::Code::Char('b'),
            ctrl: true,
            alt: false,
            shift: false,
        };
        wait_for(any, ws, cx, "tmux's prefix (C-b) read", {
            let via = via.clone();
            move |_, cx| {
                crate::prefix::ensure(cx, &via);
                crate::prefix::is_prefix(&via, &prefix)
            }
        })
        .await;
        let awaited = move |w: &Workspace, cx: &gpui::App| {
            w.pane_shell(from).is_some_and(|s| s.read(cx).prefixed)
        };
        clipboard::press(any, cx, &["ctrl-b"]);
        wait_for(any, ws, cx, "the hint after the prefix", {
            let via = via.clone();
            move |w, cx| awaited(w, cx) && crate::prefix::label(&via).contains("z zoom")
        })
        .await;
        let hint = crate::prefix::label(&via);
        // Any key ends it; Escape is bound to nothing after the prefix.
        clipboard::press(any, cx, &["escape"]);
        wait_for(any, ws, cx, "the prefix label gone", move |w, cx| {
            !awaited(w, cx)
        })
        .await;
        println!(
            "smoke: half a second after the prefix its label read `{hint}`, and a key ended it"
        );
    }

    /// tmux's prefix and a digit show the tab the strip has that number
    /// on, whichever session its window is in. The isolated tmux has two
    /// sessions: `main` with windows 0 and 1, and `other` with window 0,
    /// so the strip numbers its tabs 0, 1, 2, and tmux itself knows no
    /// window 2 anywhere. `n` and `p` follow the strip, around at its
    /// ends, and a digit with no tab says so in the strip. Ends on the
    /// tab it started on, the same pane focused.
    async fn prefix_tabs(
        any: AnyWindowHandle,
        ws: &WeakEntity<Workspace>,
        daemon: &[String],
        cx: &mut AsyncApp,
    ) {
        let (numbers, focused) = read(any, ws, cx, |w, _| (w.strip_numbers(), w.focused))
            .unwrap_or_else(|| fail("the window closed"));
        let [(main, first, 0), (also_main, second, 1), (other, third, 2)] = numbers[..] else {
            fail(&format!(
                "the strip's tabs (session, window, number) are {numbers:?}, not two sessions' numbered 0, 1, 2"
            ));
        };
        if main != also_main || other == main {
            fail(&format!(
                "tabs 0 and 1 are not one session's and tab 2 another's: {numbers:?}"
            ));
        }
        // The tab shown, with a pane of its window focused to take keys:
        // a pane takes the prefix once its feed has said which tmux pane
        // it follows, which a pane just made for a session shown has not
        // yet.
        let on = |session: u32, id: u32| {
            move |w: &Workspace, cx: &gpui::App| {
                let pane_there = w.focused.is_some_and(|f| {
                    w.pane_shell(f).is_some_and(|s| s.read(cx).tmux().is_some())
                        && w.topology()
                            .is_some_and(|t| t.panes.iter().any(|p| p.id == f && p.window == id))
                });
                w.session == Some(session)
                    && w.active_window().is_some_and(|x| x.id == id)
                    && pane_there
            }
        };
        wait_for(
            any,
            ws,
            cx,
            "tab 0 shown before the prefix",
            on(main, first),
        )
        .await;
        wait_for(
            any,
            ws,
            cx,
            "the keys that select a window read",
            |w, cx| {
                let zero = replica::keys::parse("0").unwrap_or_else(|| fail("0 is not a key"));
                crate::prefix::ensure(cx, &w.via);
                crate::prefix::tab_key(&w.via, &zero).is_some()
            },
        )
        .await;
        for (keys, what, session, id) in [
            // tmux has no window 2 in `main`: the strip's tab 2 is the
            // other session's window 0.
            (
                ["ctrl-b", "2"],
                "tab 2 after the prefix and 2",
                other,
                third,
            ),
            // tmux's window 0 there is the window shown: the strip's tab
            // 0 is the first session's.
            (["ctrl-b", "0"], "tab 0 after the prefix and 0", main, first),
            (
                ["ctrl-b", "1"],
                "tab 1 after the prefix and 1",
                main,
                second,
            ),
            (
                ["ctrl-b", "n"],
                "tab 2 after the prefix and n",
                other,
                third,
            ),
            (
                ["ctrl-b", "n"],
                "tab 0 after the prefix and n, around",
                main,
                first,
            ),
            (
                ["ctrl-b", "p"],
                "tab 2 after the prefix and p, around",
                other,
                third,
            ),
            (
                ["ctrl-b", "p"],
                "tab 1 after the prefix and p",
                main,
                second,
            ),
        ] {
            clipboard::press(any, cx, &keys);
            wait_for(any, ws, cx, what, on(session, id)).await;
        }
        // tmux selected the window too, in its own session.
        let d = daemon.to_vec();
        wait_for(
            any,
            ws,
            cx,
            "tmux's own window of `main` the tab shown",
            move |_, _| {
                let selected = tmux_output(
                    &d,
                    &["display-message", "-p", "-t", "main:", "#{window_id}"],
                );
                selected.trim() == format!("@{second}")
            },
        )
        .await;
        // No tab 7: nothing moves, and the strip says why.
        clipboard::press(any, cx, &["ctrl-b", "7"]);
        wait_for(
            any,
            ws,
            cx,
            "the strip saying there is no window 7",
            |w, _| {
                w.tmux_said
                    .as_ref()
                    .is_some_and(|(said, _)| said == "there is no window 7")
            },
        )
        .await;
        if read(any, ws, cx, on(main, second)) != Some(true) {
            fail("the prefix and a digit with no tab moved to another tab");
        }
        clipboard::press(any, cx, &["ctrl-b", "0"]);
        wait_for(
            any,
            ws,
            cx,
            "tab 0 and its focused pane again",
            move |w, cx| on(main, first)(w, cx) && w.focused == focused && w.pane_ids().len() == 4,
        )
        .await;
        println!(
            "smoke: tmux's prefix and 0, 1, 2 showed the strip's tabs of two sessions, n and p went along the strip and around, and the prefix and 7 said \"there is no window 7\""
        );
    }

    pub(super) async fn run(
        any: AnyWindowHandle,
        ws: WeakEntity<Workspace>,
        daemon: Vec<String>,
        cx: &mut AsyncApp,
    ) {
        wait_for(any, &ws, cx, "two tabs and three ready panes", |w, cx| {
            w.tab_count() == 2 && panes_ready(w, cx, 3)
        })
        .await;
        let ids = read(any, &ws, cx, |w, _| w.pane_ids()).unwrap_or_default();
        println!("smoke: workspace shows 2 tabs and panes {ids:?}, each following its own feed");

        // Another tmux client splits the window: the view follows.
        // The same shell as the gate's own panes: the checks below type
        // into whichever pane is focused, at its `$` prompt.
        tmux(
            &daemon,
            &["split-window", "-t", "main:0", "env PS1='$ ' /bin/sh"],
        );
        wait_for(any, &ws, cx, "the pane another client split off", |w, _| {
            w.pane_ids().len() == 4
        })
        .await;
        println!("smoke: a split made by another tmux client appeared");

        // Another client opens tmux copy mode in a pane: marked, with an
        // attach command whose target resolves to exactly this window.
        tmux(&daemon, &["copy-mode", "-t", "%0"]);
        wait_for(any, &ws, cx, "pane %0 marked as in copy-mode", |w, _| {
            w.pane_mode(0).as_deref() == Some("copy-mode")
        })
        .await;
        let (attach, window, session) = read(any, &ws, cx, |w, _| {
            let window = w.active_window()?.id;
            Some((w.attach_for(Some(window))?, window, w.session?))
        })
        .flatten()
        .unwrap_or_else(|| fail("no attach command"));
        let target = attach.argv.last().cloned().unwrap_or_default();
        let resolved = tmux_output(
            &daemon,
            &[
                "display-message",
                "-p",
                "-t",
                &target,
                "#{session_id}:#{window_id}",
            ],
        );
        if resolved.trim() != format!("${session}:@{window}") {
            fail(&format!(
                "the attach target {target:?} resolves to {resolved:?}"
            ));
        }
        tmux(&daemon, &["send-keys", "-t", "%0", "-X", "cancel"]);
        wait_for(any, &ws, cx, "pane %0 out of copy-mode", |w, _| {
            w.pane_mode(0).is_none()
        })
        .await;
        println!(
            "smoke: tmux copy-mode in a pane was marked with `{}`, whose target resolves to this window",
            attach.display
        );

        // Zoom the focused pane and back, through the typed zoom action.
        let toggle = |cx: &mut AsyncApp| {
            let _ = cx.update_window(any, |_, _, cx| {
                if let Some(ws) = ws.upgrade() {
                    ws.update(cx, |w, cx| w.toggle_zoom(cx));
                }
            });
        };
        toggle(cx);
        wait_for(any, &ws, cx, "the zoomed pane alone", |w, _| {
            w.zoomed() && w.pane_ids().len() == 1
        })
        .await;
        toggle(cx);
        wait_for(any, &ws, cx, "all panes after unzooming", |w, _| {
            !w.zoomed() && w.pane_ids().len() == 4
        })
        .await;
        println!("smoke: zoom showed the focused pane alone, and unzoom brought all four back");
        pane_keys(any, &ws, cx).await;
        prefix_tabs(any, &ws, &daemon, cx).await;
        palette_commands(any, &ws, cx).await;
        contributions(any, &ws, &daemon, cx).await;
        find_in_pane(any, &ws, cx).await;

        let painted = click_and_type(any, &ws, cx).await;
        if painted {
            decorations(any, &ws, &daemon, cx).await;
            panel(any, &ws, &daemon, cx).await;
        }

        // Selecting a tab switches the tmux window, seen in the topology.
        let second = read(any, &ws, cx, |w, _| {
            w.topology()
                .and_then(|t| t.windows.iter().find(|x| x.index == 1).map(|x| x.id))
        })
        .flatten()
        .unwrap_or_else(|| fail("no second window"));
        let _ = cx.update_window(any, |_, window, cx| {
            if let Some(ws) = ws.upgrade() {
                ws.update(cx, |w, cx| w.click_tab_for_smoke(second, window, cx));
            }
        });
        wait_for(
            any,
            &ws,
            cx,
            "the second window's pane after a tab click",
            |w, cx| panes_ready(w, cx, 1),
        )
        .await;
        println!("smoke: a tab click switched the tmux window, and only its pane is shown");

        // A name is edited where it is: typing replaces it, Return keeps
        // the new one, and Escape the old one.
        let name_of = move |w: &Workspace| {
            w.topology().and_then(|t| {
                t.windows
                    .iter()
                    .find(|x| x.id == second)
                    .map(|x| x.name.clone())
            })
        };
        let keys = |cx: &mut AsyncApp, keys: &'static [&'static str]| {
            let _ = cx.update_window(any, move |_, window, cx| {
                for k in keys {
                    if let Ok(ks) = gpui::Keystroke::parse(k) {
                        window.dispatch_keystroke(ks, cx);
                    }
                }
            });
        };
        for (typed, kept) in [
            (&["d", "o", "n", "e", "enter"][..], "done"),
            (&["x", "escape"][..], "done"),
        ] {
            let _ = cx.update_window(any, |_, window, cx| {
                if let Some(ws) = ws.upgrade() {
                    ws.update(cx, |w, cx| {
                        w.start_rename(crate::rename::What::Window(second), window, cx)
                    });
                }
            });
            wait_for(any, &ws, cx, "the tab's name opened for editing", |w, _| {
                w.rename.is_some()
            })
            .await;
            keys(cx, typed);
            wait_for(
                any,
                &ws,
                cx,
                "the name field closed and the name kept",
                move |w, _| w.rename.is_none() && name_of(w).as_deref() == Some(kept),
            )
            .await;
        }
        println!(
            "smoke: a window's name was edited in its tab: Return kept `done`, and Escape left it"
        );

        // The sidebar from the palette, and another session in this window
        // (what a click on its tab in the place strip does); the
        // arrangement is saved.
        palette(any, &ws, cx, "toggle sidebar");
        wait_for(any, &ws, cx, "the sidebar", |w, _| w.sidebar).await;
        let other = read(any, &ws, cx, |w, _| {
            w.topology()
                .and_then(|t| t.sessions.iter().find(|s| s.name == "other").map(|s| s.id))
        })
        .flatten()
        .unwrap_or_else(|| fail("no session `other`"));
        let _ = cx.update_window(any, |_, window, cx| {
            if let Some(ws) = ws.upgrade() {
                ws.update(cx, |w, cx| w.switch_session(other, window, cx));
            }
        });
        wait_for(any, &ws, cx, "session `other` in the window", |w, _| {
            w.session_name().as_deref() == Some("other") && w.pane_ids().len() == 1
        })
        .await;
        let path = workspace_config::desktop_state::desktop_state_path();
        let load = || {
            path.as_deref()
                .and_then(workspace_config::desktop_state::load_desktop)
                .unwrap_or_default()
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let saved = load();
            if saved
                .first()
                .is_some_and(|s| s.session_name.as_deref() == Some("other") && s.sidebar)
            {
                break;
            }
            if Instant::now() > deadline {
                fail(&format!("the arrangement was not saved: {saved:?}"));
            }
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
        }
        println!(
            "smoke: the palette opened the sidebar, the window switched to session `other`, and the arrangement was saved"
        );
        let name = second_window(any, &ws, cx).await;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let saved = load();
            if saved.len() == 2
                && saved[0].session_name.as_deref() == Some("other")
                && saved[1].session_name.as_deref() == Some(name.as_str())
            {
                break;
            }
            if Instant::now() > deadline {
                fail(&format!("both windows were not saved: {saved:?}"));
            }
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
        }
        println!("smoke: both windows were saved, each with its own session");
        std::process::exit(if painted { 0 } else { crate::INCONCLUSIVE });
    }

    /// A filter marks a line of the focused pane: the mark is drawn over
    /// the grid, hidden when switched off from the palette, and shown
    /// again, while tmux's copy of the line stays as the program wrote it.
    async fn decorations(
        any: AnyWindowHandle,
        ws: &WeakEntity<Workspace>,
        daemon: &[String],
        cx: &mut AsyncApp,
    ) {
        let (socket, pane) = read(any, ws, cx, |w, _| Some((w.socket.clone(), w.focused?)))
            .flatten()
            .unwrap_or_else(|| fail("no focused pane for the decoration check"));
        let spec = api::FilterSpec {
            name: "smoke-marks".into(),
            panes: vec![pane],
            pattern: "^MARKED-LINE".into(),
            decorate: api::DecorationStyle::Highlight as i32,
            grant: Some(api::ScriptGrant {
                methods: vec!["taps.subscribe".into()],
                panes: vec![pane],
                all_panes: false,
            }),
            ..api::FilterSpec::default()
        };
        let installed = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| e.to_string())?;
            rt.block_on(async {
                let c = client::Client::connect(&socket, "smoke")
                    .await
                    .map_err(|e| e.to_string())?;
                c.call(api::Request::FiltersInstall(spec))
                    .await
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            })
        })
        .join()
        .unwrap_or_else(|_| Err("the install thread panicked".into()));
        if let Err(e) = installed {
            fail(&format!("could not install a decorating filter: {e}"));
        }
        let target = format!("%{pane}");
        wait_prompt(any, ws, cx, pane).await;
        tmux(
            daemon,
            &[
                "send-keys",
                "-t",
                &target,
                "printf 'MARKED-LINE %s\\n' here",
                "Enter",
            ],
        );
        let drawn =
            move |w: &Workspace, cx: &gpui::App| w.pane_shell(pane).map(|s| s.read(cx).marks_drawn);
        wait_for(
            any,
            ws,
            cx,
            "the marked line drawn highlighted",
            move |w, cx| drawn(w, cx) == Some(1),
        )
        .await;
        palette(any, ws, cx, "decorations in this pane");
        wait_for(
            any,
            ws,
            cx,
            "the mark hidden after switching it off",
            move |w, cx| w.undecorated.contains(&pane) && drawn(w, cx) == Some(0),
        )
        .await;
        palette(any, ws, cx, "decorations in this pane");
        wait_for(
            any,
            ws,
            cx,
            "the mark drawn again after switching it on",
            move |w, cx| !w.undecorated.contains(&pane) && drawn(w, cx) == Some(1),
        )
        .await;
        let tmux_sees = tmux_output(daemon, &["capture-pane", "-p", "-t", &target]);
        if !tmux_sees
            .lines()
            .any(|l| l.trim_end() == "MARKED-LINE here")
        {
            fail(&format!(
                "tmux's copy of the marked line changed: {tmux_sees:?}"
            ));
        }
        println!(
            "smoke: a filter's mark was drawn over pane %{pane}, hidden from the palette, and drawn again; tmux's copy of the line was unchanged"
        );
    }

    /// One app package shown both ways: as a pane app (`dreamer-termapp`
    /// in a tmux window) and as a native panel drawn from the same model.
    /// Both show the same rows; a key pressed in the panel moves its
    /// selection; closing the panel ends its model.
    async fn panel(
        any: AnyWindowHandle,
        ws: &WeakEntity<Workspace>,
        daemon: &[String],
        cx: &mut AsyncApp,
    ) {
        const MANIFEST: &str = r#"schema_version = 1
id = "smoke.windows"
version = "0.1.0"
title = "Windows of main"
capabilities = ["tmux.topology"]

[data.windows]
method = "tmux.topology"
path = "windows"
events = ["tmux.topology"]

[view]
type = "table"
source = "windows"
row_key = "id"
columns = ["id", "name"]
"#;
        let socket = read(any, ws, cx, |w, _| w.socket.clone())
            .unwrap_or_else(|| fail("no workspace for the panel check"));
        let dir = std::env::temp_dir().join(format!("dreamer-smoke-panel-{}", std::process::id()));
        let manifest = dir.join("app.toml");
        if let Err(e) =
            std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&manifest, MANIFEST))
        {
            fail(&format!("could not write the app package: {e}"));
        }
        let termapp = std::env::current_exe()
            .ok()
            .and_then(|e| Some(e.parent()?.join("dreamer-termapp")))
            .filter(|p| p.exists())
            .unwrap_or_else(|| fail("no dreamer-termapp beside dreamer (build it first)"));
        let runtime = socket
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        // The pane app, in a window of its own.
        let command = format!("{} {}", termapp.display(), manifest.display());
        tmux(
            daemon,
            &[
                "new-window",
                "-d",
                "-n",
                "app-pane",
                "-t",
                "main",
                "-e",
                &format!("DREAMER_RUNTIME_DIR={runtime}"),
                &command,
            ],
        );
        // The same package as a panel.
        palette(any, ws, cx, "open an app package");
        palette_more(any, ws, cx, &manifest.display().to_string());
        let names = |w: &Workspace, cx: &gpui::App| -> Option<Vec<String>> {
            let shown = w.panel.as_ref()?.read(cx).shown.clone()?;
            (shown.link == app_model::Link::Live).then(|| {
                shown
                    .rows
                    .iter()
                    .map(|r| app_model::text(&r["name"]))
                    .collect()
            })
        };
        wait_for(
            any,
            ws,
            cx,
            "the panel drawing the windows, live",
            move |w, cx| names(w, cx).is_some_and(|n| n.iter().any(|n| n == "app-pane")),
        )
        .await;
        let in_panel = read(any, ws, cx, names).flatten().unwrap_or_default();
        let deadline = Instant::now() + Duration::from_secs(10);
        let in_pane = loop {
            let text = tmux_output(daemon, &["capture-pane", "-p", "-t", "main:app-pane"]);
            if text.contains("[live]") && in_panel.iter().all(|n| text.contains(n.as_str())) {
                break text;
            }
            if Instant::now() > deadline {
                fail(&format!(
                    "the pane app never showed the panel's rows {in_panel:?}:\n{text}"
                ));
            }
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
        };
        if !in_pane.contains("Windows of main") {
            fail(&format!("the pane app is not the same package:\n{in_pane}"));
        }
        // A real key press, dispatched to the focused panel.
        let selected = |w: &Workspace, cx: &gpui::App| {
            w.panel
                .as_ref()?
                .read(cx)
                .shown
                .as_ref()
                .map(|a| a.selected)
        };
        let before = read(any, ws, cx, selected).flatten();
        let _ = cx.update_window(any, |_, window, cx| {
            if let Ok(ks) = gpui::Keystroke::parse("down") {
                window.dispatch_keystroke(ks, cx);
            }
        });
        wait_for(
            any,
            ws,
            cx,
            "the panel's selection moved by a key",
            move |w, cx| selected(w, cx).is_some_and(|s| Some(s) != before),
        )
        .await;
        palette(any, ws, cx, "close the app panel");
        wait_for(any, ws, cx, "the panel closed", |w, _| w.panel.is_none()).await;
        tmux(daemon, &["kill-window", "-t", "main:app-pane"]);
        let _ = std::fs::remove_dir_all(&dir);
        println!(
            "smoke: one app package showed the same rows {in_panel:?} as a pane app and as a native panel; a key moved the panel's selection"
        );
    }

    /// Installed app packages' contributions: a package's palette command
    /// runs its typed action, its keybinding opens it as a panel, its
    /// sidebar entry and status item are there, and a package with a taken
    /// id and an invalid one are refused with reasons while the first
    /// loads.
    async fn contributions(
        any: AnyWindowHandle,
        ws: &WeakEntity<Workspace>,
        daemon: &[String],
        cx: &mut AsyncApp,
    ) {
        let Some(config) = std::env::var_os("DREAMER_CONFIG_DIR").map(std::path::PathBuf::from)
        else {
            fail("the contributions check needs a private DREAMER_CONFIG_DIR");
        };
        let apps = app_model::installed::apps_dir(&config);
        let first = tmux_output(
            daemon,
            &["display-message", "-p", "-t", "main:0", "#{window_id}"],
        );
        let Some(window) = first
            .trim()
            .strip_prefix('@')
            .and_then(|n| n.parse::<u32>().ok())
        else {
            fail(&format!("no id for window main:0: {first:?}"));
        };
        let package = format!(
            r#"schema_version = 1
id = "smoke.contrib"
version = "0.1.0"
title = "Contrib"
capabilities = ["tmux.topology", "actions.submit"]

[data.windows]
method = "tmux.topology"
path = "windows"

[view]
type = "table"
source = "windows"
columns = ["id", "name"]

[commands.rename]
key = "r"
method = "actions.submit"
params = {{ action = {{ kind = {{ rename_window = {{ window = {window}, name = "by-contribution" }} }} }} }}

[[contributes.commands]]
id = "rename-first"
title = "Rename the first window"
run = "rename"

[[contributes.commands]]
id = "show"
title = "Show windows"
opens = "panel"
key = "ctrl-alt-o"

[[contributes.sidebar]]
id = "windows"
title = "Contrib windows"

[[contributes.status]]
id = "count"
label = "windows"
source = "windows"
"#
        );
        let put = |dir: &str, text: &str| {
            let d = apps.join(dir);
            std::fs::create_dir_all(&d).and_then(|()| std::fs::write(d.join("app.toml"), text))
        };
        let written = put("a-contrib", &package)
            .and_then(|()| put("b-same-id", &package))
            .and_then(|()| put("c-invalid", "schema_version = 1\nid = \"Not Valid\"\n"));
        if let Err(e) = written {
            fail(&format!("could not install the packages: {e}"));
        }
        wait_for(
            any,
            ws,
            cx,
            "one package loaded, two refused, and its status item",
            |w, _| {
                let c = &w.contributed;
                c.packages.len() == 1
                    && c.problems.len() == 2
                    && c.status
                        .get("smoke.contrib.count")
                        .is_some_and(|v| v.starts_with("windows "))
            },
        )
        .await;
        let (problems, status) = read(any, ws, cx, |w, _| {
            (
                w.contributed.problems.clone(),
                w.contributed.status.values().cloned().collect::<Vec<_>>(),
            )
        })
        .unwrap_or_default();
        if !problems.iter().any(|p| p.contains("already installed"))
            || !problems.iter().any(|p| p.contains("c-invalid"))
        {
            fail(&format!("the refusals do not say why: {problems:?}"));
        }
        let sidebar = read(any, ws, cx, |w, _| {
            w.contributed
                .packages
                .iter()
                .flat_map(|p| {
                    p.manifest
                        .contributes
                        .sidebar
                        .iter()
                        .map(|e| e.title.clone())
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
        if sidebar != ["Contrib windows"] {
            fail(&format!("the sidebar entries are {sidebar:?}"));
        }

        // The palette command runs the package's typed action.
        palette(any, ws, cx, "rename the first window");
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let name = tmux_output(
                daemon,
                &[
                    "display-message",
                    "-p",
                    "-t",
                    &format!("@{window}"),
                    "#{window_name}",
                ],
            );
            if name.trim() == "by-contribution" {
                break;
            }
            if Instant::now() > deadline {
                let said = read(any, ws, cx, |w, _| w.contributed.outcome.clone()).flatten();
                fail(&format!(
                    "the contributed command never renamed the window: {said:?}"
                ));
            }
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
        }
        wait_for(any, ws, cx, "the command's outcome", |w, _| {
            w.contributed.outcome.as_deref() == Some("Rename the first window: done")
        })
        .await;

        // Its keybinding opens the package as a panel.
        let _ = cx.update_window(any, |_, window, cx| {
            if let Ok(ks) = gpui::Keystroke::parse("ctrl-alt-o") {
                window.dispatch_keystroke(ks, cx);
            }
        });
        wait_for(
            any,
            ws,
            cx,
            "the panel opened by a contributed key",
            |w, _| w.panel.is_some(),
        )
        .await;
        palette(any, ws, cx, "close the app panel");
        wait_for(any, ws, cx, "the panel closed", |w, _| w.panel.is_none()).await;
        let _ = std::fs::remove_dir_all(&apps);
        println!(
            "smoke: an installed package's palette command ran its action, its key opened its panel, its sidebar entry and status item ({}) were there, and a taken id and an invalid package were refused with reasons",
            status.join(", ")
        );
    }

    /// The second run, against a new tmux server: the saved session comes
    /// back by name (its old id belongs to the previous server), with the
    /// sidebar open.
    pub(super) async fn restore(
        any: AnyWindowHandle,
        ws: WeakEntity<Workspace>,
        cx: &mut AsyncApp,
    ) {
        wait_for(
            any,
            &ws,
            cx,
            "the restored session `other` with the sidebar",
            |w, _| w.session_name().as_deref() == Some("other") && w.sidebar,
        )
        .await;
        println!(
            "smoke: the saved arrangement came back on a new tmux server: session `other` by name, sidebar open"
        );
        // Every saved window came back, not only the first.
        let saved = workspace_config::desktop_state::desktop_state_path()
            .as_deref()
            .and_then(workspace_config::desktop_state::load_desktop)
            .map_or(0, |w| w.len());
        let open = cx.update(|cx| cx.windows().len());
        if open != saved.max(1) {
            fail(&format!("{saved} windows were saved but {open} opened"));
        }
        println!("smoke: all {open} saved windows opened again");
        std::process::exit(0);
    }

    /// New Window (Cmd-N, Ctrl+Shift+N): another OS window comes up on a
    /// session of its own that did not exist before, while this window
    /// keeps its session. Returns the new session's name.
    async fn second_window(
        any: AnyWindowHandle,
        ws: &WeakEntity<Workspace>,
        cx: &mut AsyncApp,
    ) -> String {
        let (before, here) = read(any, ws, cx, |w, _| {
            let ids: Vec<u32> = w
                .topology()
                .map(|t| t.sessions.iter().map(|s| s.id).collect())
                .unwrap_or_default();
            (ids, w.session)
        })
        .unwrap_or_else(|| fail("no workspace"));
        cx.update(|cx| cx.dispatch_action(&crate::keymap::NewWindow));
        let deadline = Instant::now() + Duration::from_secs(10);
        let name = loop {
            let other = cx.update(|cx| cx.windows().into_iter().find(|w| *w != any));
            let shown = other.and_then(|h| {
                cx.update_window(h, |root, _, cx| {
                    let ws = root.downcast::<Workspace>().ok()?;
                    let w = ws.read(cx);
                    let s = w.session?;
                    (!w.pane_ids().is_empty()).then(|| (s, w.session_name()))
                })
                .ok()
                .flatten()
            });
            match shown {
                Some((s, _)) if before.contains(&s) => {
                    fail(&format!("the new window shows the existing session ${s}"))
                }
                Some((_, Some(name))) => break name,
                _ => {}
            }
            if Instant::now() > deadline {
                fail("New Window did not open a window on a new session");
            }
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
        };
        if read(any, ws, cx, |w, _| w.session) != Some(here) {
            fail("the first window changed session when another opened");
        }
        println!("smoke: New Window opened a second window on a new session `{name}`");
        name
    }

    /// Type `filter` into a freshly opened palette and press Enter; then
    /// type `name` and press Enter, if given.
    fn palette(any: AnyWindowHandle, ws: &WeakEntity<Workspace>, cx: &mut AsyncApp, filter: &str) {
        let filter = filter.to_owned();
        let _ = cx.update_window(any, |_, window, cx| {
            if let Some(ws) = ws.upgrade() {
                ws.update(cx, |w, cx| {
                    w.open_palette(window, cx);
                    if let Some(p) = w.palette.as_mut() {
                        filter.chars().for_each(|c| p.type_char(c));
                    }
                    w.palette_enter(window, cx);
                });
            }
        });
    }

    fn palette_more(
        any: AnyWindowHandle,
        ws: &WeakEntity<Workspace>,
        cx: &mut AsyncApp,
        text: &str,
    ) {
        let text = text.to_owned();
        let _ = cx.update_window(any, |_, window, cx| {
            if let Some(ws) = ws.upgrade() {
                ws.update(cx, |w, cx| {
                    if let Some(p) = w.palette.as_mut() {
                        text.chars().for_each(|c| p.type_char(c));
                    }
                    w.palette_enter(window, cx);
                });
            }
        });
    }

    /// Find in a pane: text typed while the bar is open is the query, never
    /// input for the program; the mirror's match is found (and named by its
    /// row and cells); Escape closes the bar and its matches.
    async fn find_in_pane(any: AnyWindowHandle, ws: &WeakEntity<Workspace>, cx: &mut AsyncApp) {
        type_into_first(any, ws, cx, "echo FIND''-ME-7").await;
        wait_for(any, ws, cx, "FIND-ME-7 in the first pane", |w, cx| {
            first_pane_has_line(w, cx, "FIND-ME-7")
        })
        .await;
        let first = |w: &Workspace| w.pane_ids().first().and_then(|id| w.pane_shell(*id));
        let _ = cx.update_window(any, |_, window, cx| {
            let Some(ws) = ws.upgrade() else { return };
            let shell = ws
                .read(cx)
                .pane_ids()
                .first()
                .and_then(|id| ws.read(cx).pane_shell(*id));
            if let Some(s) = shell {
                s.update(cx, |s, cx| {
                    use gpui::EntityInputHandler;
                    s.open_find(cx);
                    s.replace_text_in_range(None, "find-me", window, cx);
                });
            }
        });
        wait_for(any, ws, cx, "the match found in the mirror", |w, cx| {
            first(w).is_some_and(|s| {
                let s = s.read(cx);
                let Some(f) = &s.find else { return false };
                let one = f.found.as_ref().is_some_and(|x| x.hits.len() == 1);
                let Some(hit) = f.current().filter(|_| one) else {
                    return false;
                };
                // The row it names holds the line, at the cells it names.
                let view = s.frame.view;
                hit.start_col == 0
                    && hit.end_col == 7
                    && hit
                        .row
                        .checked_sub(view.offset)
                        .and_then(|i| s.frame.rows.get(usize::try_from(i).ok()?))
                        .is_some_and(|r| r.text().starts_with("FIND-ME-7"))
            })
        })
        .await;
        cx.background_executor()
            .timer(Duration::from_millis(300))
            .await;
        let leaked = read(any, ws, cx, |w: &Workspace, cx: &gpui::App| {
            first(w).is_some_and(|s| s.read(cx).frame.text_dump().contains("find-me"))
        });
        if leaked != Some(false) {
            fail("text typed into the find bar reached the program");
        }
        let _ = cx.update_window(any, |_, _, cx| {
            let Some(ws) = ws.upgrade() else { return };
            let shell = ws
                .read(cx)
                .pane_ids()
                .first()
                .and_then(|id| ws.read(cx).pane_shell(*id));
            if let Some(s) = shell {
                s.update(cx, |s, cx| s.close_find(cx));
            }
        });
        wait_for(any, ws, cx, "the find bar closed", |w, cx| {
            first(w).is_some_and(|s| s.read(cx).find.is_none())
        })
        .await;
        println!(
            "smoke: find in a pane matched FIND-ME-7 in its mirror, and nothing typed into the bar reached the program"
        );
    }

    /// Every palette command's effect shows up in tmux; a kill needs the
    /// second Enter.
    async fn palette_commands(any: AnyWindowHandle, ws: &WeakEntity<Workspace>, cx: &mut AsyncApp) {
        palette(any, ws, cx, "split pane right");
        wait_for(any, ws, cx, "a fifth pane from the palette", |w, _| {
            w.pane_ids().len() == 5
        })
        .await;

        palette(any, ws, cx, "kill pane");
        cx.background_executor()
            .timer(Duration::from_millis(400))
            .await;
        let still = read(any, ws, cx, |w, _| {
            (w.pane_ids().len(), w.palette.is_some())
        });
        if still != Some((5, true)) {
            fail(&format!(
                "the first Enter on a kill must only ask: {still:?}"
            ));
        }
        palette_more(any, ws, cx, "");
        wait_for(any, ws, cx, "the pane killed after confirming", |w, _| {
            w.pane_ids().len() == 4
        })
        .await;

        let before = read(any, ws, cx, |w, _| w.focused).flatten();
        palette(any, ws, cx, "focus next pane");
        wait_for(any, ws, cx, "focus on the next pane", |w, _| {
            w.focused != before
        })
        .await;

        palette(any, ws, cx, "new window");
        wait_for(any, ws, cx, "a third window from the palette", |w, _| {
            w.tab_count() == 3 && w.pane_ids().len() == 1
        })
        .await;
        // The palette opens the name in its tab, where it is typed.
        palette(any, ws, cx, "rename window");
        wait_for(
            any,
            ws,
            cx,
            "the tab's name opened from the palette",
            |w, _| {
                w.palette.is_none()
                    && matches!(
                        w.rename.as_ref().map(|r| r.what),
                        Some(crate::rename::What::Window(_))
                    )
            },
        )
        .await;
        let _ = cx.update_window(any, |_, window, cx| {
            if let Some(ws) = ws.upgrade() {
                ws.update(cx, |w, cx| w.rename_for_smoke("from-palette", window, cx));
            }
        });
        wait_for(
            any,
            ws,
            cx,
            "the window renamed from the palette",
            |w, _| w.active_window().is_some_and(|x| x.name == "from-palette"),
        )
        .await;
        // Next follows the strip, which has every session's windows: from
        // the last window of `main` to the window of `other`, and from
        // there around to the first; previous goes back the same way.
        let in_session = |w: &Workspace, name: &str| {
            w.sessions()
                .iter()
                .any(|s| Some(s.id) == w.session && s.name == name)
        };
        let first = |w: &Workspace| {
            in_session(w, "main")
                && w.active_window().is_some_and(|x| x.index == 0)
                && w.pane_ids().len() == 4
        };
        palette(any, ws, cx, "next window");
        wait_for(
            any,
            ws,
            cx,
            "the window of the next session after the last of this one",
            |w, _| in_session(w, "other") && w.pane_ids().len() == 1,
        )
        .await;
        palette(any, ws, cx, "next window");
        wait_for(any, ws, cx, "the first window after wrapping", |w, _| {
            first(w)
        })
        .await;
        palette(any, ws, cx, "previous window");
        wait_for(
            any,
            ws,
            cx,
            "the other session's window after wrapping back",
            |w, _| in_session(w, "other") && w.pane_ids().len() == 1,
        )
        .await;
        palette(any, ws, cx, "previous window");
        wait_for(
            any,
            ws,
            cx,
            "the last window of the first session again",
            |w, _| {
                in_session(w, "main") && w.active_window().is_some_and(|x| x.name == "from-palette")
            },
        )
        .await;
        palette(any, ws, cx, "next window");
        wait_for(any, ws, cx, "the other session's window again", |w, _| {
            in_session(w, "other") && w.pane_ids().len() == 1
        })
        .await;
        palette(any, ws, cx, "next window");
        wait_for(any, ws, cx, "the first window again", |w, _| first(w)).await;
        println!(
            "smoke: the palette split, killed only after confirming, moved focus, made and renamed a window, and stepped through the windows of both sessions and around"
        );
    }

    /// With a refreshing display: click a pane that is not focused, require
    /// focus to move there, type a line, and require only that pane to run
    /// it. Without one (a locked screen), say so and return `false`.
    async fn click_and_type(
        any: AnyWindowHandle,
        ws: &WeakEntity<Workspace>,
        cx: &mut AsyncApp,
    ) -> bool {
        use gpui::{Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput, point};
        let before = terminal_render::paint_count();
        let _ = cx.update_window(any, |_, window, _| window.refresh());
        cx.background_executor()
            .timer(Duration::from_millis(500))
            .await;
        // Every visible pane must have been painted for clicks to land.
        let painted = read(any, ws, cx, |w, cx| {
            w.pane_ids()
                .iter()
                .all(|id| w.pane_shell(*id).is_some_and(|s| s.read(cx).grid.is_some()))
        });
        if terminal_render::paint_count() == before || painted != Some(true) {
            println!(
                "smoke: the display did not refresh (screen locked or asleep?); click and keyboard checks not run"
            );
            return false;
        }
        // This window owns the tmux window's size: tmux follows its area.
        // A wait that runs out says both sizes, since this one has failed
        // under load with nothing to go on.
        let sizes =
            |w: &Workspace, _: &gpui::App| (w.active_window().map(|x| (x.width, x.height)), w.area);
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let seen = read(any, ws, cx, sizes);
            if matches!(seen, Some((shown, Some(area))) if shown == Some(area)) {
                break;
            }
            if Instant::now() > deadline {
                crate::stalled(
                    any,
                    cx,
                    &format!(
                        "never saw: the tmux window sized to the workspace (tmux's window and the painted area: {seen:?})"
                    ),
                )
                .await;
            }
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
        }
        let area = read(any, ws, cx, |w, _| w.area)
            .flatten()
            .unwrap_or_default();
        println!(
            "smoke: tmux sized the window to the workspace's {}x{} cells",
            area.0, area.1
        );
        let Some((target, grid)) = read(any, ws, cx, |w, cx| {
            let target = w.pane_ids().into_iter().find(|id| Some(*id) != w.focused)?;
            Some((target, w.pane_shell(target)?.read(cx).grid?))
        })
        .flatten() else {
            fail("no unfocused, painted pane to click")
        };
        let at = point(
            grid.origin.x + grid.cell.width * 2.5,
            grid.origin.y + grid.cell.height * 1.5,
        );
        for ev in [
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }),
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::default(),
                click_count: 1,
            }),
        ] {
            let _ = cx.update_window(any, move |_, window, cx| {
                window.dispatch_event(ev, cx);
            });
        }
        wait_for(any, ws, cx, "focus on the clicked pane", |w, _| {
            w.focused == Some(target)
        })
        .await;
        println!("smoke: clicking pane %{target} focused it");
        wait_prompt(any, ws, cx, target).await;
        const KEYS: [&str; 12] = [
            "e", "c", "h", "o", "space", "t", "y", "p", "e", "d", "space", "x",
        ];
        for key in KEYS {
            let _ = cx.update_window(any, move |_, window, cx| {
                if let Ok(ks) = gpui::Keystroke::parse(key) {
                    window.dispatch_keystroke(ks, cx);
                }
            });
        }
        let _ = cx.update_window(any, |_, window, cx| {
            if let Ok(ks) = gpui::Keystroke::parse("enter") {
                window.dispatch_keystroke(ks, cx);
            }
        });
        let typed = |w: &Workspace, cx: &gpui::App, id: u32| {
            w.pane_shell(id).is_some_and(|s| {
                s.read(cx)
                    .frame
                    .text_dump()
                    .lines()
                    .any(|l| l.trim_end() == "typed x")
            })
        };
        wait_for(
            any,
            ws,
            cx,
            "the typed line in the focused pane",
            |w, cx| typed(w, cx, target),
        )
        .await;
        let elsewhere = read(any, ws, cx, |w, cx| {
            w.pane_ids()
                .into_iter()
                .filter(|id| *id != target && typed(w, cx, *id))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
        if !elsewhere.is_empty() {
            fail(&format!("typed text also reached {elsewhere:?}"));
        }
        println!("smoke: typed text reached only the focused pane %{target}");
        // The palette opens from the keyboard and Escape closes it.
        let shortcut = if cfg!(target_os = "macos") {
            "cmd-shift-p"
        } else {
            "ctrl-shift-p"
        };
        let _ = cx.update_window(any, move |_, window, cx| {
            if let Ok(ks) = gpui::Keystroke::parse(shortcut) {
                window.dispatch_keystroke(ks, cx);
            }
        });
        wait_for(any, ws, cx, "the palette opened by its shortcut", |w, _| {
            w.palette.is_some()
        })
        .await;
        let _ = cx.update_window(any, |_, window, cx| {
            if let Ok(ks) = gpui::Keystroke::parse("escape") {
                window.dispatch_keystroke(ks, cx);
            }
        });
        wait_for(any, ws, cx, "the palette closed by Escape", |w, _| {
            w.palette.is_none()
        })
        .await;
        println!("smoke: the palette opened from the keyboard and Escape closed it");
        drag_divider(any, ws, cx).await;
        true
    }

    /// Drag a vertical divider ten cells to the left in ten moves: tmux
    /// must end at that width, with no more resizes than moves.
    async fn drag_divider(any: AnyWindowHandle, ws: &WeakEntity<Workspace>, cx: &mut AsyncApp) {
        use gpui::{
            Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput,
            point,
        };
        let Some((d, zone, origin, (cw, ch))) = read(any, ws, cx, |w, _| {
            let d = w
                .dividers()
                .into_iter()
                .find(|d| d.axis == super::Axis::Cols)?;
            Some((d, w.divider_zone(&d)?, w.origin?, w.cell?))
        })
        .flatten() else {
            fail("no vertical divider to drag")
        };
        // From the middle of the divider's zone, in whole cells.
        let y = origin.y + gpui::px(zone.top) + ch * 1.5;
        let middle = origin.x + gpui::px(zone.left + zone.width / 2.0);
        let x = |cells: f32| middle + cw * cells;
        let start = 0.0;
        let mut events = vec![PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: point(x(start), y),
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        })];
        for step in 1..=10 {
            events.push(PlatformInput::MouseMove(MouseMoveEvent {
                position: point(x(start - step as f32), y),
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::default(),
            }));
        }
        events.push(PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position: point(x(start - 10.0), y),
            modifiers: Modifiers::default(),
            click_count: 1,
        }));
        for ev in events {
            let _ = cx.update_window(any, move |_, window, cx| {
                window.dispatch_event(ev, cx);
            });
            cx.background_executor()
                .timer(Duration::from_millis(15))
                .await;
        }
        let want = d.at - 10 - d.base;
        wait_for(any, ws, cx, "the dragged pane at its new width", |w, _| {
            w.topology()
                .and_then(|t| t.panes.iter().find(|p| p.id == d.pane))
                .is_some_and(|p| p.width == want)
        })
        .await;
        let sent = read(any, ws, cx, |w, _| w.resizes_sent).unwrap_or(0);
        if !(1..=11).contains(&sent) {
            fail(&format!("{sent} resize commands for a 10-move drag"));
        }
        println!(
            "smoke: dragging a divider resized pane %{} to {want} columns with {sent} resize commands",
            d.pane
        );
    }
}

/// Which way a divider moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Axis {
    /// A vertical divider: dragging changes the left pane's width.
    Cols,
    /// A horizontal divider: dragging changes the upper pane's height.
    Rows,
}

/// A draggable gap between two panes: tmux leaves one cell between them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Divider {
    /// The pane on the left of (or above) the gap: the one resized.
    pub pane: u32,
    pub axis: Axis,
    /// The gap's column (Cols) or row (Rows).
    pub at: u32,
    /// Its extent along the other axis, start inclusive, end exclusive.
    pub from: u32,
    pub to: u32,
    /// The resized pane's left (Cols) or top (Rows).
    pub base: u32,
}

/// A rectangle in the pane area, in pixels from its top left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Placed {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

/// The least width of a divider's hit zone, in pixels.
const DIVIDER_GRIP: f32 = 7.0;

/// Where each pane is drawn, for cells `cw` by `ch` pixels.
///
/// tmux leaves one cell between neighbouring panes. With `gap: None`
/// that cell is drawn as it is, so every pane sits on the cell grid. With
/// `Some(pixels)` (at most a cell) the panes move together until only
/// that much is between them. The places are those of the panes' rows:
/// a pane is drawn `PANE_PAD_ROWS` taller above and below, and panes one
/// above the other are that much further apart. A pane keeps the pixels its cells need,
/// from its top left; where its neighbours along another row or column
/// need more, it is stretched to stay flush with them, and panes at the
/// right and bottom edges end together.
pub(crate) fn place_panes(
    panes: &[api::Pane],
    cw: f32,
    ch: f32,
    gap: Option<f32>,
) -> HashMap<u32, Placed> {
    let xs: Vec<_> = panes
        .iter()
        .map(|p| (p.left, p.width, p.top, p.height))
        .collect();
    let ys: Vec<_> = panes
        .iter()
        .map(|p| (p.top, p.height, p.left, p.width))
        .collect();
    let (xs, ys) = (spans(&xs, cw, gap), spans(&ys, ch, row_gap(gap)));
    panes
        .iter()
        .zip(xs.into_iter().zip(ys))
        .map(|(p, ((left, width), (top, height)))| {
            (
                p.id,
                Placed {
                    left,
                    top,
                    width,
                    height,
                },
            )
        })
        .collect()
}

/// The width of the frame around the focused pane, in pixels.
const FRAME: f32 = 1.0;

/// How far the focused pane's frame reaches past the pane's left and
/// right edges. The frame belongs in the space between panes, so that it
/// covers no part of a cell; where there is no such space (no gap, or the
/// edge of the area) it is drawn over the outermost pixels of the pane.
/// Above and below, a pane already has room of its own.
fn frame_outset(at: &Placed, gap: Option<f32>, cell: f32, area_width: f32) -> (f32, f32) {
    // A neighbour starts `between` after this pane ends, and is painted
    // over what reaches it.
    let between = gap.map_or(cell, |g| g.clamp(0.0, cell));
    if between < FRAME {
        return (0.0, 0.0);
    }
    let left = if at.left >= FRAME { FRAME } else { 0.0 };
    let right = if at.left + at.width + FRAME <= area_width {
        FRAME
    } else {
        0.0
    };
    (left, right)
}

/// The gap between the rows of two panes, one above the other: the gap
/// between the panes and the room each keeps inside itself.
fn row_gap(gap: Option<f32>) -> Option<f32> {
    gap.map(|g| g + 2.0 * PANE_PAD_ROWS)
}

/// [`place_panes`] along one axis: for each `(start, length, cross start, cross
/// length)` in cells, its start and length in pixels.
fn spans(items: &[(u32, u32, u32, u32)], cell: f32, gap: Option<f32>) -> Vec<(f32, f32)> {
    let natural =
        |&(start, len, _, _): &(u32, u32, u32, u32)| (start as f32 * cell, len as f32 * cell);
    let Some(gap) = gap.map(|g| g.clamp(0.0, cell)) else {
        return items.iter().map(natural).collect();
    };
    // Two items are neighbours when one cell lies between them and they
    // share cells along the other axis.
    let beside = |a: &(u32, u32, u32, u32), b: &(u32, u32, u32, u32)| {
        a.0 + a.1 + 1 == b.0 && a.2.max(b.2) < (a.2 + a.3).min(b.2 + b.3)
    };
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by_key(|i| items[*i].0);
    // Starts, in order: after the furthest end of the neighbours before.
    let mut start = vec![0.0f32; items.len()];
    for (n, i) in order.iter().enumerate() {
        start[*i] = order[..n]
            .iter()
            .filter(|j| beside(&items[**j], &items[*i]))
            .map(|j| start[*j] + items[*j].1 as f32 * cell + gap)
            .reduce(f32::max)
            .unwrap_or(natural(&items[*i]).0);
    }
    let cells = items.iter().map(|i| i.0 + i.1).max().unwrap_or(0);
    let extent = (0..items.len())
        .map(|i| start[i] + items[i].1 as f32 * cell)
        .fold(0.0, f32::max);
    (0..items.len())
        .map(|i| {
            let end = (0..items.len())
                .filter(|j| beside(&items[i], &items[*j]))
                .map(|j| start[j] - gap)
                .reduce(f32::min)
                .unwrap_or(if items[i].0 + items[i].1 == cells {
                    extent
                } else {
                    start[i] + items[i].1 as f32 * cell
                });
            (start[i], (end - start[i]).max(0.0))
        })
        .collect()
}

/// The line shown while a divider is dragged: where the gap will be once
/// its pane is `asked` cells. `zone` is the gap where it is drawn now and
/// `now` the pane as tmux has it, so the line is ahead of the gap only by
/// what tmux has not applied yet, and on it once it has.
fn drag_line(zone: &Placed, axis: Axis, asked: u32, now: &api::Pane, cw: f32, ch: f32) -> Placed {
    const THICK: f32 = 2.0;
    match axis {
        Axis::Cols => Placed {
            left: zone.left + zone.width / 2.0 - THICK / 2.0
                + cw * (asked as f32 - now.width as f32),
            top: zone.top,
            width: THICK,
            height: zone.height,
        },
        Axis::Rows => Placed {
            left: zone.left,
            top: zone.top + zone.height / 2.0 - THICK / 2.0
                + ch * (asked as f32 - now.height as f32),
            width: zone.width,
            height: THICK,
        },
    }
}

/// A divider's hit zone: the gap after its pane, widened to be easy to
/// take hold of when the gap is thin. `panes` and `placed` are the panes
/// the divider was made from and their places.
pub(crate) fn divider_zone(
    d: &Divider,
    panes: &[api::Pane],
    placed: &HashMap<u32, Placed>,
    cw: f32,
    ch: f32,
    gap: Option<f32>,
) -> Option<Placed> {
    let p = panes.iter().find(|p| p.id == d.pane)?;
    let at = placed.get(&d.pane)?;
    // Along the divider: the part of the pane's edge it runs along.
    let along = |edge: u32, len: u32, origin: f32, size: f32, cell: f32| {
        let from = origin + d.from.saturating_sub(edge) as f32 * cell;
        let to = if d.to == edge + len {
            origin + size
        } else {
            origin + d.to.saturating_sub(edge) as f32 * cell
        };
        (from, to - from)
    };
    // Across it: the gap, or the grip around its middle. `pad` is the
    // room each pane keeps inside itself on this side.
    let across = |end: f32, cell: f32, gap: Option<f32>, pad: f32| {
        let between = gap.map_or(cell, |g| g.clamp(0.0, cell));
        let gap = (between - 2.0 * pad).max(0.0);
        let grip = gap.max(DIVIDER_GRIP.min(cell));
        (end + between / 2.0 - grip / 2.0, grip)
    };
    Some(match d.axis {
        Axis::Cols => {
            let (left, width) = across(at.left + at.width, cw, gap, 0.0);
            let (top, height) = along(p.top, p.height, at.top, at.height, ch);
            Placed {
                left,
                top,
                width,
                height,
            }
        }
        Axis::Rows => {
            let (top, height) = across(at.top + at.height, ch, row_gap(gap), PANE_PAD_ROWS);
            let (left, width) = along(p.left, p.width, at.left, at.width, cw);
            Placed {
                left,
                top,
                width,
                height,
            }
        }
    })
}

/// The dividers between a window's panes, one per neighbouring pair.
pub(crate) fn dividers(panes: &[api::Pane]) -> Vec<Divider> {
    let mut out = Vec::new();
    for p in panes {
        let right = p.left + p.width;
        let bottom = p.top + p.height;
        for q in panes {
            let rows = (p.top.max(q.top), bottom.min(q.top + q.height));
            if q.left == right + 1 && rows.0 < rows.1 {
                out.push(Divider {
                    pane: p.id,
                    axis: Axis::Cols,
                    at: right,
                    from: rows.0,
                    to: rows.1,
                    base: p.left,
                });
            }
            let cols = (p.left.max(q.left), right.min(q.left + q.width));
            if q.top == bottom + 1 && cols.0 < cols.1 {
                out.push(Divider {
                    pane: p.id,
                    axis: Axis::Rows,
                    at: bottom,
                    from: cols.0,
                    to: cols.1,
                    base: p.top,
                });
            }
        }
    }
    // One divider per pane and gap: segments along several neighbours merge.
    out.sort_by_key(|d| (d.pane, d.axis as u8, d.at, d.from));
    let mut merged: Vec<Divider> = Vec::new();
    for d in out {
        match merged.last_mut() {
            Some(m) if m.pane == d.pane && m.axis == d.axis && m.at == d.at => {
                m.from = m.from.min(d.from);
                m.to = m.to.max(d.to);
            }
            _ => merged.push(d),
        }
    }
    merged
}

/// A theme in miniature: its background, holding its foreground and six
/// ANSI colors (red to cyan) as dots.
/// What a host's tab asks of the user before it can be shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Needs {
    /// SSH has a question: an unknown host key, or a passphrase.
    Verify,
    /// The host has no server, or one of another version.
    Install,
}

/// How a host is drawn in the place strip: its state as a mark and a
/// color, a word when it is not live, and what a click must do first.
struct HostLook {
    mark: &'static str,
    color: u32,
    word: Option<String>,
    needs: Option<Needs>,
}

/// This machine's name as the place strip says it: its short host name.
fn this_machine() -> String {
    let name = platform::host_name();
    name.split('.').next().unwrap_or(name.as_str()).to_owned()
}

fn host_look(h: &api::HostStatus, t: &crate::theme::Theme) -> HostLook {
    let state = api::LinkState::try_from(h.state).unwrap_or(api::LinkState::Unspecified);
    let failure = (state == api::LinkState::Failed)
        .then(|| api::HostFailure::try_from(h.failure).ok())
        .flatten();
    let needs = match failure {
        Some(api::HostFailure::Auth | api::HostFailure::HostKey) => Some(Needs::Verify),
        Some(api::HostFailure::NotInstalled | api::HostFailure::Incompatible) => {
            Some(Needs::Install)
        }
        _ => None,
    };
    let (mark, color, word) = match state {
        api::LinkState::Live => ("●", t.accent, None),
        api::LinkState::Connecting => ("◐", t.warning, Some("connecting".to_owned())),
        api::LinkState::Failed => (
            "○",
            t.danger,
            Some(match (needs, h.next_retry_unix_ms) {
                (Some(Needs::Verify), _) => "verify".to_owned(),
                (Some(Needs::Install), _) => "install".to_owned(),
                (None, Some(_)) => format!("retrying ({})", h.attempts),
                (None, None) => "failed".to_owned(),
            }),
        ),
        api::LinkState::Closed | api::LinkState::Unspecified => ("○", t.faint, None),
    };
    HostLook {
        mark,
        color,
        word,
        needs,
    }
}

fn swatch(s: &'static terminal_ghostty::core::schemes::Scheme) -> gpui::Div {
    let hex = |c: terminal_ghostty::core::Rgb| {
        gpui::rgb((u32::from(c.r) << 16) | (u32::from(c.g) << 8) | u32::from(c.b))
    };
    let dot = |c| div().size(px(7.0)).rounded_full().bg(hex(c));
    div()
        .flex()
        .gap(px(3.0))
        .px(px(5.0))
        .py(px(4.0))
        .rounded_sm()
        .bg(hex(s.background))
        .child(dot(s.foreground))
        .children(s.ansi[1..7].iter().map(|&c| dot(c)))
}

/// Present once the tmux line was dismissed.
fn tmux_hint_marker() -> Option<std::path::PathBuf> {
    workspace_config::desktop_state::state_dir().map(|d| d.join("tmux-hint-dismissed"))
}

/// A local daemon from another version, for the tab strip: an older one
/// offers a restart (tmux sessions keep running), a newer one asks for an
/// update of this app.
fn server_age(
    age: &client::Age,
    t: &crate::theme::Theme,
    ws: Entity<Workspace>,
) -> Option<gpui::Div> {
    let row = div().flex().items_center().gap_1().px_2();
    match age {
        client::Age::Same => None,
        client::Age::Older { daemon, ours } => Some(
            row.child(div().text_color(c(t.warning)).child(format!(
                "Dreamer's server is {daemon}, older than this app ({ours})"
            )))
            .child(crate::webcomp::strip_button(
                "server-restart",
                "Restart it",
                t.accent,
                move |cx| ws.read(cx).topology.restart(),
            ))
            .child(div().text_color(c(t.muted)).child("sessions keep running")),
        ),
        client::Age::Newer { daemon, ours } => Some(row.text_color(c(t.warning)).child(format!(
            "Dreamer's server is {daemon}, newer than this app ({ours}): reopen Dreamer"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moded(id: u32, mode: Option<&str>, text: &[&str]) -> api::Pane {
        api::Pane {
            id,
            mode: mode.map(str::to_owned),
            mode_text: text.iter().map(|l| (*l).to_owned()).collect(),
            ..api::Pane::default()
        }
    }

    #[test]
    fn a_view_mode_s_message_is_shown_and_another_mode_gets_the_command_where_there_is_one() {
        let failed = ["'layout.sh' returned 1".to_owned()];
        // tmux's own message: shown, on this machine and on a host alike,
        // with how to dismiss it and no command.
        for attachable in [true, false] {
            let b = mode_banner("view-mode", &failed, attachable);
            assert_eq!(b.shown, failed);
            assert!(!b.attach);
            assert!(
                b.says.contains("Typing in the pane dismisses it"),
                "{}",
                b.says
            );
        }
        // A daemon from before API 1.95 gives no text: still marked.
        let b = mode_banner("view-mode", &[], false);
        assert!(b.shown.is_empty());
        assert!(
            b.says.contains("Typing in the pane dismisses it"),
            "{}",
            b.says
        );
        // A mode to work in: named, with the attach command only where a
        // local tmux command reaches the server. Never told to type.
        let local = mode_banner("copy-mode", &[], true);
        assert!(
            local.attach && local.says.ends_with("To use it:"),
            "{}",
            local.says
        );
        let host = mode_banner("copy-mode", &[], false);
        assert!(
            !host.attach && host.says.contains("tmux copy-mode"),
            "{}",
            host.says
        );
        assert!(!host.says.contains("To use it") && !host.says.contains("Typing"));
        // Text is a view mode's only.
        assert!(mode_banner("copy-mode", &failed, true).shown.is_empty());
    }

    #[test]
    fn what_a_view_mode_showed_is_said_once_the_mode_has_ended() {
        let shown = [
            moded(
                0,
                Some("view-mode"),
                &["relayout", "'layout.sh' returned 1"],
            ),
            moded(1, Some("copy-mode"), &[]),
            moded(2, None, &[]),
        ];
        let now = |panes: Vec<api::Pane>| api::Topology {
            panes,
            ..api::Topology::default()
        };
        // Still in the mode: the banner has it.
        assert_eq!(tmux_said(&shown, &now(shown.to_vec())), None);
        // Left (typing does that): its last line, the command's status.
        let left = now(vec![
            moded(0, None, &[]),
            moded(1, None, &[]),
            moded(2, None, &[]),
        ]);
        assert_eq!(
            tmux_said(&shown, &left).as_deref(),
            Some("tmux showed: 'layout.sh' returned 1")
        );
        // A pane that closed had nobody left to tell; copy mode ending
        // says nothing.
        assert_eq!(tmux_said(&shown, &now(vec![moded(1, None, &[])])), None);
        // A long line is cut.
        let long = [moded(0, Some("view-mode"), &[&"x".repeat(300)])];
        let said = tmux_said(&long, &left).expect("said");
        assert_eq!(said.chars().count(), "tmux showed: ".len() + 101, "{said}");
    }

    #[test]
    fn a_size_tmux_does_not_show_is_asked_for_again_unless_another_view_owns_it() {
        use replica::topology::SizeAnswer::{Applied, Failed, Follows};
        let (asked, other) = ((608, 117), Some((80, 24)));
        // tmux shows it: done, whatever was answered.
        assert!(!size_again(Some(asked), asked, Some(Failed)));
        // A request that failed is made again, even for a window the
        // topology does not show (yet).
        assert!(size_again(other, asked, Some(Failed)));
        assert!(size_again(None, asked, Some(Failed)));
        // Given to tmux, or not answered yet, and tmux shows another size.
        assert!(size_again(other, asked, Some(Applied)));
        assert!(size_again(other, asked, None));
        assert!(!size_again(None, asked, None));
        // Another view sizes the window: this one stops asking.
        assert!(!size_again(other, asked, Some(Follows)));
    }

    #[test]
    fn only_the_view_that_owns_a_window_s_size_asks_again_when_tmux_loses_it() {
        use replica::topology::SizeAnswer::{Applied, Failed, Follows};
        let (asked, other) = ((608, 117), Some((80, 24)));
        // This view's size was given to tmux, and tmux shows another now.
        assert!(size_lost(other, asked, Some(Applied)));
        // Another view sizes the window: its sizes are not answered.
        assert!(!size_lost(other, asked, Some(Follows)));
        // tmux shows the size, or the window is gone: nothing was lost.
        assert!(!size_lost(Some(asked), asked, Some(Applied)));
        assert!(!size_lost(None, asked, Some(Applied)));
        // A request that failed or has no answer owns nothing. (One that
        // failed is followed up until tmux shows the size anyway.)
        assert!(!size_lost(other, asked, Some(Failed)));
        assert!(!size_lost(other, asked, None));
        // The request a loss starts is the one a follower stops at: a
        // view whose "applied" is out of date asks once, is answered that
        // it follows, and from then on loses nothing.
        assert!(!size_again(other, asked, Some(Follows)));
    }

    #[test]
    fn a_size_lost_again_and_again_is_asked_for_less_and_less_often() {
        let start = std::time::Instant::now();
        let at = |s: u64| start + std::time::Duration::from_secs(s);
        let mut l = SizeLosses::default();
        // The first loss: asked for a second later, like a new request.
        assert_eq!(size_wait(l.lost(start)), SIZE_CHECK);
        // Taken again each time it comes back: 2, 4, 8, 16 seconds, then
        // twice a minute for as long as that goes on.
        let waits: Vec<u64> = (1..=7)
            .map(|n| size_wait(l.lost(at(n * 10))).as_secs())
            .collect();
        assert_eq!(waits, [2, 4, 8, 16, 30, 30, 30]);
        // Held for a minute and lost again: a second later once more.
        assert_eq!(size_wait(l.lost(at(70 + 60))), SIZE_CHECK);
        assert_eq!(size_wait(l.lost(at(70 + 61))), SIZE_CHECK * 2);
    }

    #[test]
    fn size_requests_never_stop_but_come_at_most_twice_a_minute_in_the_end() {
        for tries in 0..=SIZE_RETRIES {
            assert_eq!(size_wait(tries), SIZE_CHECK);
        }
        assert_eq!(size_wait(SIZE_RETRIES + 1), SIZE_CHECK * 2);
        assert_eq!(size_wait(SIZE_RETRIES + 2), SIZE_CHECK * 4);
        assert_eq!(size_wait(SIZE_RETRIES + 5), SIZE_CHECK_MAX);
        assert_eq!(size_wait(u32::MAX), SIZE_CHECK_MAX);
    }

    #[test]
    fn a_tab_s_number_is_tmux_s_with_one_session_and_its_place_with_several() {
        // One session: what tmux's prefix and a digit select there.
        assert_eq!(tab_numbers(&[0, 1, 3], false), [0, 1, 3]);
        // Several: each session counts from its own first window, so the
        // strip counts on from the first tab and no number is there twice.
        assert_eq!(tab_numbers(&[0, 1, 0, 0, 4], true), [0, 1, 2, 3, 4]);
        // tmux's `base-index 1`.
        assert_eq!(tab_numbers(&[1, 2, 1], true), [1, 2, 3]);
        assert_eq!(tab_numbers(&[], true), [0u32; 0]);
    }

    #[test]
    fn the_strip_tells_panes_that_gave_up_from_panes_catching_up() {
        assert_eq!(panes_behind(0, 0), None);
        assert_eq!(panes_behind(1, 0).as_deref(), Some("1 pane catching up"));
        assert_eq!(panes_behind(2, 0).as_deref(), Some("2 panes catching up"));
        assert_eq!(
            panes_behind(0, 2).as_deref(),
            Some("2 panes not updating; trying again")
        );
        assert_eq!(
            panes_behind(1, 1).as_deref(),
            Some("1 pane catching up, 1 pane not updating; trying again")
        );
    }

    #[test]
    fn a_topology_from_another_run_of_the_tmux_server_ends_what_a_window_shows() {
        let run = |endpoint: &str, incarnation: u64| api::Topology {
            endpoint: endpoint.into(),
            incarnation,
            ..api::Topology::default()
        };
        // The last shell exited and the daemon started the server again:
        // the new session has the old one's ids, and is not the old one.
        assert!(server_ended(Some(&run("local", 7)), &run("local", 8)));
        // The same server, the first topology, another machine's server,
        // and a topology with no server behind it.
        assert!(!server_ended(Some(&run("local", 7)), &run("local", 7)));
        assert!(!server_ended(None, &run("local", 8)));
        assert!(!server_ended(Some(&run("local", 7)), &run("grumpy", 8)));
        assert!(!server_ended(Some(&run("local", 7)), &run("local", 0)));
        assert!(!server_ended(Some(&run("local", 0)), &run("local", 8)));
    }

    #[test]
    fn places_step_through_this_machine_and_the_hosts_and_around() {
        use replica::Via;
        let hosts = ["devbox".to_owned(), "quark".to_owned()];
        let host = |n: &str| Via::Host(n.to_owned());
        assert_eq!(place_after(&Via::Local, &hosts, true), Some(host("devbox")));
        assert_eq!(
            place_after(&host("devbox"), &hosts, true),
            Some(host("quark"))
        );
        assert_eq!(place_after(&host("quark"), &hosts, true), Some(Via::Local));
        assert_eq!(place_after(&Via::Local, &hosts, false), Some(host("quark")));
        assert_eq!(
            place_after(&host("devbox"), &hosts, false),
            Some(Via::Local)
        );
        // A host the daemon no longer lists steps as this machine does.
        assert_eq!(
            place_after(&host("gone"), &hosts, true),
            Some(host("devbox"))
        );
        // Nowhere else to go.
        assert_eq!(place_after(&Via::Local, &[], true), None);
        // A host in view with none listed: back to this machine, either way.
        assert_eq!(place_after(&host("gone"), &[], true), Some(Via::Local));
        assert_eq!(place_after(&host("gone"), &[], false), Some(Via::Local));
    }

    #[test]
    fn a_new_window_asks_for_a_new_session_with_the_default_shell_at_home() {
        let api::action::Kind::NewSession(a) = new_session_action(Some("/home/me".into())) else {
            panic!("a new window must ask for a new session, not reuse one");
        };
        assert_eq!(a.name, None, "tmux names it");
        assert!(a.argv.is_empty(), "the default shell");
        assert_eq!(a.cwd.as_deref(), Some("/home/me"));
        let api::action::Kind::NewSession(a) = new_session_action(Some("relative".into())) else {
            panic!("new session");
        };
        assert_eq!(a.cwd, None, "never a relative directory");
    }

    #[test]
    fn a_new_sessions_pane_finds_its_session() {
        let t = api::Topology {
            panes: vec![api::Pane {
                id: 7,
                window: 3,
                ..api::Pane::default()
            }],
            windows: vec![api::Window {
                id: 3,
                sessions: vec![5],
                ..api::Window::default()
            }],
            ..api::Topology::default()
        };
        assert_eq!(session_of_pane(&t, 7), Some(5));
        assert_eq!(session_of_pane(&t, 8), None);
    }

    fn pane(id: u32, left: u32, top: u32, width: u32, height: u32) -> api::Pane {
        api::Pane {
            id,
            left,
            top,
            width,
            height,
            ..api::Pane::default()
        }
    }

    #[test]
    fn a_pane_whose_program_is_an_app_host_draws_the_app() {
        let local = replica::Via::Local;
        let mut p = pane(1, 0, 0, 40, 10);
        assert_eq!(app_drawn(&p, &local), None);
        // Also once its host stopped: the last view, marked stale.
        p.app = Some(api::PaneApp {
            instance: "local.x-1".into(),
            app_id: "local.x".into(),
            live: false,
            ..api::PaneApp::default()
        });
        assert_eq!(app_drawn(&p, &local), Some(("local.x-1", None)));
        // A host's panes are drawn the same: its daemon serves their views
        // through this one.
        assert_eq!(
            app_drawn(&p, &replica::Via::Host("h".into())),
            Some(("local.x-1", None))
        );
        // A view pane: the instance's view it shows, so another view of
        // the same instance is another drawing.
        p.app = Some(api::PaneApp {
            instance: "board".into(),
            app_id: "local.x".into(),
            live: true,
            view: "chart".into(),
            view_pane: true,
        });
        assert_eq!(app_drawn(&p, &local), Some(("board", Some("chart"))));
    }

    #[test]
    fn dividers_sit_in_the_gaps_tmux_leaves_between_panes() {
        // 100x30: %0 on the left (49 wide); %1 top right, %2 below it.
        let panes = [
            pane(0, 0, 0, 49, 30),
            pane(1, 50, 0, 50, 14),
            pane(2, 50, 15, 50, 15),
        ];
        let d = dividers(&panes);
        assert_eq!(
            d,
            vec![
                Divider {
                    pane: 0,
                    axis: Axis::Cols,
                    at: 49,
                    from: 0,
                    to: 30,
                    base: 0
                },
                Divider {
                    pane: 1,
                    axis: Axis::Rows,
                    at: 14,
                    from: 50,
                    to: 100,
                    base: 0
                },
            ],
            "{d:#?}"
        );
        // A single pane has none.
        assert!(dividers(&panes[..1]).is_empty());
    }

    #[test]
    fn the_focused_pane_s_frame_is_drawn_between_panes_and_not_over_cells() {
        let at = |left: f32, width: f32| Placed {
            left,
            top: 0.0,
            width,
            height: 100.0,
        };
        // Between two panes there is the gap: the frame goes there.
        assert_eq!(
            frame_outset(&at(402.0, 300.0), Some(2.0), 8.0, 1000.0),
            (1.0, 1.0)
        );
        assert_eq!(
            frame_outset(&at(408.0, 300.0), None, 8.0, 1000.0),
            (1.0, 1.0)
        );
        // At the area's edges there is nothing beside the pane.
        assert_eq!(
            frame_outset(&at(0.0, 400.0), Some(2.0), 8.0, 1000.0),
            (0.0, 1.0)
        );
        assert_eq!(
            frame_outset(&at(600.0, 400.0), Some(2.0), 8.0, 1000.0),
            (1.0, 0.0)
        );
        // With no gap a neighbour begins where the pane ends.
        assert_eq!(
            frame_outset(&at(400.0, 300.0), Some(0.0), 8.0, 1000.0),
            (0.0, 0.0)
        );
    }

    #[test]
    fn panes_move_together_to_the_gap_and_stay_flush() {
        // 100x30 in 10x20 pixel cells: %0 on the left (49 wide); %1 top
        // right, %2 below it.
        let panes = [
            pane(0, 0, 0, 49, 30),
            pane(1, 50, 0, 50, 14),
            pane(2, 50, 15, 50, 15),
        ];
        let at = |left, top, width, height| Placed {
            left,
            top,
            width,
            height,
        };
        // On the cell grid: tmux's cell between panes, as it is.
        let grid = place_panes(&panes, 10.0, 20.0, None);
        assert_eq!(grid[&0], at(0.0, 0.0, 490.0, 600.0));
        assert_eq!(grid[&1], at(500.0, 0.0, 500.0, 280.0));
        assert_eq!(grid[&2], at(500.0, 300.0, 500.0, 300.0));
        // Two pixels: the right column starts two pixels after %0, and %2
        // two pixels under %1, whose rows are 12 more apart for the room
        // each pane keeps above and below them. %0 keeps its 30 rows; the
        // column beside it needs 6 pixels less, so its last pane is
        // stretched to end with %0.
        let near = place_panes(&panes, 10.0, 20.0, Some(2.0));
        assert_eq!(near[&0], at(0.0, 0.0, 490.0, 600.0));
        assert_eq!(near[&1], at(492.0, 0.0, 500.0, 280.0));
        assert_eq!(near[&2], at(492.0, 294.0, 500.0, 306.0));
        // A pane above two: the right one of the pair is stretched to
        // the edge.
        let over = [
            pane(0, 0, 0, 100, 10),
            pane(1, 0, 11, 49, 19),
            pane(2, 50, 11, 50, 19),
        ];
        let near = place_panes(&over, 10.0, 20.0, Some(2.0));
        assert_eq!(near[&0], at(0.0, 0.0, 1000.0, 200.0));
        assert_eq!(near[&1], at(0.0, 214.0, 490.0, 380.0));
        assert_eq!(near[&2], at(492.0, 214.0, 508.0, 380.0));
        // A gap is never more than a cell, and none is none.
        assert_eq!(place_panes(&panes, 10.0, 20.0, Some(64.0)), grid);
        let none = place_panes(&panes, 10.0, 20.0, Some(0.0));
        assert_eq!(none[&1].left, 490.0);
        assert_eq!(none[&2].top, 292.0);

        // A divider's zone is the gap, widened to a grip when it is thin.
        let d = dividers(&panes);
        let near = place_panes(&panes, 10.0, 20.0, Some(2.0));
        assert_eq!(
            divider_zone(&d[0], &panes, &near, 10.0, 20.0, Some(2.0)),
            Some(at(487.5, 0.0, 7.0, 600.0))
        );
        assert_eq!(
            divider_zone(&d[1], &panes, &near, 10.0, 20.0, Some(2.0)),
            Some(at(492.0, 283.5, 500.0, 7.0))
        );
        assert_eq!(
            divider_zone(&d[0], &panes, &grid, 10.0, 20.0, None),
            Some(at(490.0, 0.0, 10.0, 600.0))
        );
    }

    /// The line of a drag is where the gap will be: ahead of the gap by
    /// what tmux has not applied yet, and on it once tmux has. (Counted
    /// from the size the drag began at, it ran ahead by the whole drag
    /// again as the panes followed.)
    #[test]
    fn a_drag_s_line_is_on_the_gap_once_tmux_has_resized() {
        let pane = |id, left, width| api::Pane {
            id,
            left,
            top: 0,
            width,
            height: 30,
            ..api::Pane::default()
        };
        // %0 is dragged from 49 columns to 59.
        let before = [pane(0, 0, 49), pane(1, 50, 50)];
        let d = dividers(&before)[0];
        let zone = |panes: &[api::Pane]| {
            let placed = place_panes(panes, 10.0, 20.0, None);
            divider_zone(&d, panes, &placed, 10.0, 20.0, None).expect("zone")
        };
        let middle = |z: &Placed| z.left + z.width / 2.0;
        let line = drag_line(&zone(&before), Axis::Cols, 59, &before[0], 10.0, 20.0);
        assert_eq!(middle(&line), middle(&zone(&before)) + 100.0);
        // tmux applied part of it, then all of it: the line stays put.
        let partly = [pane(0, 0, 54), pane(1, 55, 45)];
        let l = drag_line(&zone(&partly), Axis::Cols, 59, &partly[0], 10.0, 20.0);
        assert_eq!(middle(&l), middle(&line));
        let after = [pane(0, 0, 59), pane(1, 60, 40)];
        let l = drag_line(&zone(&after), Axis::Cols, 59, &after[0], 10.0, 20.0);
        assert_eq!(middle(&l), middle(&zone(&after)));
        assert_eq!(middle(&l), middle(&line));
        // Rows the same way.
        let tall = |id, top, height| api::Pane {
            id,
            left: 0,
            top,
            width: 80,
            height,
            ..api::Pane::default()
        };
        let rows = [tall(0, 0, 10), tall(1, 11, 10)];
        let d = dividers(&rows)[0];
        let placed = place_panes(&rows, 10.0, 20.0, None);
        let z = divider_zone(&d, &rows, &placed, 10.0, 20.0, None).expect("zone");
        let l = drag_line(&z, Axis::Rows, 7, &rows[0], 10.0, 20.0);
        assert_eq!(l.top + l.height / 2.0, z.top + z.height / 2.0 - 60.0);
    }
}

#[cfg(test)]
mod no_session_tests {
    use super::{host_not_shown, no_session};
    use replica::topology::TopologyStatus;

    /// An empty window says why in the window, and a tmux that cannot be
    /// run gets the advice to install it; a window that is connecting or
    /// showing a session says nothing.
    #[test]
    fn an_empty_window_says_why_and_what_to_do() {
        let missing = "cannot run tmux: No such file or directory (os error 2) (code -32004)";
        let lines = no_session(&TopologyStatus::Reconnecting(missing.into()))
            .unwrap_or_default()
            .join("\n");
        assert!(lines.contains(missing), "{lines}");
        assert!(lines.contains("brew install tmux"), "{lines}");
        assert!(lines.contains("dreamerd.log"), "{lines}");

        let other = no_session(&TopologyStatus::CannotStart("no such file".into()))
            .unwrap_or_default()
            .join("\n");
        assert!(
            other.contains("did not start") && other.contains("no such file"),
            "{other}"
        );
        assert!(!other.contains("brew install"), "{other}");

        assert_eq!(no_session(&TopologyStatus::Connecting), None);
        assert_eq!(no_session(&TopologyStatus::Following), None);
    }

    /// A window on a host that is not there says which host, SSH's reason
    /// and what happens next; a live host whose sessions are on their way
    /// says nothing.
    #[test]
    fn a_host_with_nothing_to_show_says_why() {
        let not_connected = TopologyStatus::Reconnecting("host `devbox` is not connected".into());
        let host = |state: api::LinkState, failure: api::HostFailure| api::HostStatus {
            name: "devbox".into(),
            destination: "me@devbox.example".into(),
            state: state as i32,
            failure: failure as i32,
            detail: Some("ssh: Could not resolve hostname devbox.example".into()),
            attempts: 3,
            next_retry_unix_ms: Some(1),
            ..Default::default()
        };
        let said = |h: Option<&api::HostStatus>, s: &TopologyStatus| {
            host_not_shown("devbox", h, s).map(|l| l.join("\n"))
        };
        let failed = said(
            Some(&host(api::LinkState::Failed, api::HostFailure::Transient)),
            &not_connected,
        )
        .expect("said");
        assert!(
            failed.starts_with("Cannot reach devbox (me@devbox.example)."),
            "{failed}"
        );
        assert!(
            failed.contains("Could not resolve hostname devbox.example"),
            "{failed}"
        );
        assert!(failed.contains("keeps trying (tried 3 times)"), "{failed}");

        let auth = said(
            Some(&host(api::LinkState::Failed, api::HostFailure::Auth)),
            &not_connected,
        )
        .expect("said");
        assert!(auth.contains("Verify host in a terminal"), "{auth}");
        let missing = said(
            Some(&host(
                api::LinkState::Failed,
                api::HostFailure::NotInstalled,
            )),
            &not_connected,
        )
        .expect("said");
        assert!(
            missing.contains("Install or update the server"),
            "{missing}"
        );

        let connecting = said(
            Some(&host(
                api::LinkState::Connecting,
                api::HostFailure::Unspecified,
            )),
            &TopologyStatus::Connecting,
        )
        .expect("said");
        assert!(
            connecting.starts_with("Connecting to devbox"),
            "{connecting}"
        );

        let unknown = said(None, &not_connected).expect("said");
        assert!(unknown.contains("no host named devbox"), "{unknown}");
        assert!(unknown.contains("is not connected"), "{unknown}");

        let live = host(api::LinkState::Live, api::HostFailure::Unspecified);
        assert_eq!(said(Some(&live), &TopologyStatus::Following), None);
        assert_eq!(said(Some(&live), &TopologyStatus::Connecting), None);
    }
}
