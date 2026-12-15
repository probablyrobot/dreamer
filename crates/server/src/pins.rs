//! Pinned panes (`pinned:` in the settings): the daemon adds each pin as
//! a pane across a side of every tmux window created after the pin came
//! into force (`docs/settings.md`, "Pinned panes").
//!
//! Everything is kept in tmux, so a restarted daemon carries on where it
//! left off and other tmux clients see the same panes:
//!
//! - a pinned pane carries the pin's name ([`ops::PIN`]);
//! - a window lists the pins ever added to it ([`ops::WINDOW_PINS`]), so a
//!   pin the user closed in a window is not added there again;
//! - the server records, per pin, the newest window that existed when the
//!   pin came into force ([`PINS_FROM`]): windows with a higher id are new
//!   and get the pin; older ones only with `existing: true`.

use std::collections::BTreeMap;

use domain::{TmuxPaneId, TmuxWindowId};
use tmux_backend::ops::{self, Launch, Side, Size};
use tmux_backend::{CommandError, Connection, Inventory};
use workspace_config::pins::{Pin, PinSide, PinSize, PinWhat};

use crate::log;
use crate::pinned_apps;

/// A global user option: `name=N` per pin, N the newest window id when the
/// pin came into force (`-1`: every window is new).
pub const PINS_FROM: &str = "@dreamer_pins_from";

/// A global user option the daemon sets on a tmux server it starts itself,
/// until pins are first applied: the server's first window is then new to
/// every pin.
pub const FRESH: &str = "@dreamer_fresh";

/// `@dreamer_pins` of a window that gets no pins: a window app whose
/// `window.yaml` says `pinned: false`.
pub const NO_PINS: &str = "-";

/// The other panes keep at least this many columns (left, right) or rows
/// (top, bottom); a smaller window gets no pin until it grows.
const MIN_COLS: u32 = 20;
const MIN_ROWS: u32 = 5;

/// Sessions Dreamer keeps for itself (holding sessions) get no pins.
const OWN_SESSION_PREFIX: &str = "_dreamer_";

fn parse_from(text: &str) -> BTreeMap<String, i64> {
    text.split_whitespace()
        .filter_map(|kv| {
            let (k, v) = kv.split_once('=')?;
            Some((k.to_owned(), v.parse().ok()?))
        })
        .collect()
}

fn format_from(from: &BTreeMap<String, i64>) -> String {
    from.iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The pin names a window lists.
pub fn added(window_pins: &str) -> Vec<&str> {
    window_pins
        .split_whitespace()
        .filter_map(|t| t.split('/').next())
        .collect()
}

/// What a window remembers about one of its pins (`@dreamer_pins`): only
/// that it was added (`name`), the size the daemon last gave it and the
/// window's width or height then (`name/SET/EXTENT`), or that the user
/// sized or moved it (`name/user`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub size: Sizing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sizing {
    /// Added; no size recorded yet.
    Added,
    /// The daemon set it to `set` cells in a window `extent` wide (left,
    /// right) or high (top, bottom).
    Set { set: u32, extent: u32 },
    /// The user changed its size or place: left alone.
    User,
}

pub fn parse_entries(text: &str) -> Vec<Entry> {
    text.split_whitespace()
        .map(|t| {
            let mut parts = t.split('/');
            let name = parts.next().unwrap_or_default().to_owned();
            let size = match (parts.next(), parts.next()) {
                (Some("user"), None) => Sizing::User,
                (Some(s), Some(e)) => match (s.parse(), e.parse()) {
                    (Ok(set), Ok(extent)) => Sizing::Set { set, extent },
                    _ => Sizing::Added,
                },
                _ => Sizing::Added,
            };
            Entry { name, size }
        })
        .collect()
}

pub fn format_entries(entries: &[Entry]) -> String {
    entries
        .iter()
        .map(|e| match e.size {
            Sizing::Added => e.name.clone(),
            Sizing::Set { set, extent } => format!("{}/{set}/{extent}", e.name),
            Sizing::User => format!("{}/user", e.name),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// What to do about a pin's size in a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resize {
    Keep,
    /// Give it this many cells, and record it.
    To(u32),
    /// Record that the user changed it.
    User,
    /// Record the size it has now.
    Record(u32),
}

/// The decision for a pin `actual` cells wide (or high) in a window
/// `extent` cells wide (or high), wanting `desired`, at its side or not.
pub fn decide(state: Sizing, actual: u32, extent: u32, desired: u32, at_side: bool) -> Resize {
    match state {
        Sizing::User => Resize::Keep,
        _ if !at_side => Resize::User,
        Sizing::Added if actual == desired => Resize::Record(actual),
        Sizing::Added => Resize::To(desired),
        Sizing::Set { set, extent: was } if was == extent => {
            if actual != set {
                Resize::User
            } else if desired != set {
                // The configured size changed.
                Resize::To(desired)
            } else {
                Resize::Keep
            }
        }
        // The window's size changed: the configured size again.
        Sizing::Set { .. } if actual == desired => Resize::Record(actual),
        Sizing::Set { .. } => Resize::To(desired),
    }
}

/// `entries` with `name` listed as just added, unless it is already.
fn with_added(mut entries: Vec<Entry>, name: &str, reset: bool) -> Vec<Entry> {
    match entries.iter_mut().find(|e| e.name == name) {
        Some(e) if reset => e.size = Sizing::Added,
        Some(_) => {}
        None => entries.push(Entry {
            name: name.to_owned(),
            size: Sizing::Added,
        }),
    }
    entries
}

fn side(s: PinSide) -> Side {
    match s {
        PinSide::Left => Side::Left,
        PinSide::Right => Side::Right,
        PinSide::Top => Side::Top,
        PinSide::Bottom => Side::Bottom,
    }
}

fn size(s: PinSize) -> Size {
    match s {
        PinSize::Percent(p) => Size::Percent(p),
        PinSize::Cells(c) => Size::Cells(c),
    }
}

/// Whether a window of `cols` x `rows` has room for the pin beside its
/// other panes.
pub fn fits(pin: &Pin, cols: u32, rows: u32) -> bool {
    let (total, least) = if pin.side.vertical() {
        (cols, MIN_COLS)
    } else {
        (rows, MIN_ROWS)
    };
    let cells = pin.size.cells(total);
    total.saturating_sub(cells + 1) >= least
}

fn window_size(inv: &Inventory, w: TmuxWindowId) -> (u32, u32) {
    match inv.windows.get(&w).map(|i| &i.layout) {
        Some(domain::WindowLayout::Tiled(node)) => {
            let r = node.rect();
            (u32::from(r.cols), u32::from(r.rows))
        }
        _ => (0, 0),
    }
}

/// Whether pins go in this window: it is in at least one session that is
/// not one of Dreamer's own.
fn pinnable(inv: &Inventory, w: TmuxWindowId) -> bool {
    inv.windows.get(&w).is_some_and(|info| {
        info.sessions.iter().any(|s| {
            inv.sessions
                .get(s)
                .is_some_and(|s| !s.name.starts_with(OWN_SESSION_PREFIX))
        })
    })
}

/// The pane a pin goes beside: the window's active pane, or any of its.
fn anchor(inv: &Inventory, w: TmuxWindowId) -> Option<TmuxPaneId> {
    inv.windows.get(&w).and_then(|i| i.active_pane).or_else(|| {
        inv.panes
            .iter()
            .find(|(_, p)| p.window == w)
            .map(|(id, _)| *id)
    })
}

/// The pane program for a pin, and a command to type into it afterwards.
fn launch(pin: &Pin) -> (Launch, Option<String>) {
    let (argv, typed) = match &pin.what {
        PinWhat::Exec(argv) => (argv.clone(), None),
        PinWhat::Shell(c) => (vec!["/bin/sh".into(), "-c".into(), c.clone()], None),
        PinWhat::Run(c) => (Vec::new(), Some(c.clone()).filter(|c| !c.is_empty())),
        PinWhat::Web(url) => (crate::web::placeholder(url, ""), None),
        // A view pane: made in `add_view`.
        PinWhat::App { .. } => (Vec::new(), None),
    };
    (
        Launch {
            argv,
            background: true,
            ..Launch::default()
        },
        typed,
    )
}

/// Add `pin` across its side of window `w`, tagged, and list it on the
/// window. Focus stays where it was.
async fn add(
    state: &std::sync::Arc<crate::service::State>,
    conn: &Connection,
    inv: &Inventory,
    w: TmuxWindowId,
    pin: &Pin,
) -> Result<Option<TmuxPaneId>, CommandError> {
    let Some(target) = anchor(inv, w) else {
        return Ok(None);
    };
    if let PinWhat::App { app, view } = &pin.what {
        return add_view(state, conn, target, pin, app, view).await;
    }
    let (l, typed) = launch(pin);
    let pane = ops::split_full(conn, target, side(pin.side), Some(size(pin.size)), &l).await?;
    ops::set_pane_option(conn, pane, ops::PIN, &pin.name).await?;
    if let PinWhat::Web(url) = &pin.what {
        ops::set_pane_option(conn, pane, ops::SURFACE, &format!("web:{url}")).await?;
    }
    if let Some(c) = typed {
        ops::type_text(conn, pane, &c).await?;
        ops::send_keys(conn, pane, &["Enter".into()]).await?;
    }
    Ok(Some(pane))
}

/// Add pinned app `app`'s pane beside `target`: a view pane showing
/// `view` of the pin's instance, started now when it is not running. An
/// app that cannot run adds nothing (`pins.list` says why).
async fn add_view(
    state: &std::sync::Arc<crate::service::State>,
    conn: &Connection,
    target: TmuxPaneId,
    pin: &Pin,
    app: &str,
    view: &str,
) -> Result<Option<TmuxPaneId>, CommandError> {
    let Ok(ready) = state.pinned_apps.ready(app).await else {
        return Ok(None);
    };
    let instance = pinned_apps::instance_name(&pin.name);
    let running = state.instances.app_of(&instance);
    if running.as_ref().is_some_and(|id| *id != ready.app_id) {
        // The pin names another app now.
        let _ = state.instances.stop(state, &instance);
    }
    if running.as_ref() != Some(&ready.app_id) {
        let started = state.instances.start_as(
            state,
            instance.clone(),
            api::StartApp {
                app_id: ready.app_id.clone(),
                grant: Some(ready.grant.clone()),
                argv: vec![
                    ready.termapp.display().to_string(),
                    "--instance".to_owned(),
                    ready.manifest.display().to_string(),
                ],
                cwd: None,
            },
            None,
        );
        if let Err(e) = started {
            log::warn(format!(
                "pins: `{}` could not start: {}",
                pin.name, e.message
            ));
            return Ok(None);
        }
        log::info(format!(
            "pins: `{}` runs {} as {instance}",
            pin.name, ready.app_id
        ));
    }
    let wire = if view == app_protocol::MAIN_VIEW {
        ""
    } else {
        view
    };
    let argv = vec![
        ready.termapp.display().to_string(),
        "--view".to_owned(),
        instance.clone(),
        view.to_owned(),
    ];
    let (id, env) = match state
        .apps
        .prepare_holder(&instance, wire, argv.clone())
        .await
    {
        Ok(h) => h,
        Err(e) => {
            log::warn(format!("pins: `{}`: {}", pin.name, e.message));
            return Ok(None);
        }
    };
    let l = Launch {
        argv,
        env,
        background: true,
        ..Launch::default()
    };
    let pane = match ops::split_full(conn, target, side(pin.side), Some(size(pin.size)), &l).await {
        Ok(p) => p,
        Err(e) => {
            state.apps.abandon(&id).await;
            return Err(e);
        }
    };
    ops::set_pane_option(conn, pane, ops::PIN, &pin.name).await?;
    ops::set_pane_option(conn, pane, ops::VIEW, &format!("{instance}/{wire}")).await?;
    state.apps.launched(&id, pane.0).await;
    Ok(Some(pane))
}

async fn list_on(
    conn: &Connection,
    w: TmuxWindowId,
    entries: &[Entry],
) -> Result<(), CommandError> {
    ops::set_window_option(conn, w, ops::WINDOW_PINS, &format_entries(entries)).await
}

/// A pane's rectangle in its window's layout.
fn rect(inv: &Inventory, pane: TmuxPaneId) -> Option<domain::CellRect> {
    let info = inv.panes.get(&pane)?;
    match &inv.windows.get(&info.window)?.layout {
        domain::WindowLayout::Tiled(node) => node
            .panes()
            .into_iter()
            .find(|(p, _)| *p == pane)
            .map(|(_, r)| r),
        domain::WindowLayout::Unsupported { .. } => None,
    }
}

/// How deep each pane of a layout is: 0 for the root's own pane, one more
/// for each split around it. A pin added later is around the ones before
/// it, so it is less deep.
fn depths(node: &domain::LayoutNode, depth: u32, out: &mut BTreeMap<TmuxPaneId, u32>) {
    match node {
        domain::LayoutNode::Pane { pane, .. } => {
            out.insert(*pane, depth);
        }
        domain::LayoutNode::Split { children, .. } => {
            for c in children {
                depths(c, depth + 1, out);
            }
        }
    }
}

/// Whether the pane at `r` is still at `side` of window `w`: nothing but
/// pins lies between it and that edge (another pin on the same side goes
/// outside it).
fn at_side(
    inv: &Inventory,
    w: TmuxWindowId,
    pane: TmuxPaneId,
    r: domain::CellRect,
    side: PinSide,
) -> bool {
    let end = |a: u16, b: u16| u32::from(a) + u32::from(b);
    let Some(domain::WindowLayout::Tiled(node)) = inv.windows.get(&w).map(|i| &i.layout) else {
        return false;
    };
    node.panes().into_iter().all(|(other, o)| {
        let beyond = match side {
            PinSide::Left => end(o.x, o.cols) <= u32::from(r.x),
            PinSide::Right => u32::from(o.x) >= end(r.x, r.cols),
            PinSide::Top => end(o.y, o.rows) <= u32::from(r.y),
            PinSide::Bottom => u32::from(o.y) >= end(r.y, r.rows),
        };
        other == pane || !beyond || inv.panes.get(&other).is_some_and(|p| p.pin.is_some())
    })
}

/// Give the pins across one direction of window `w` (left and right, or
/// top and bottom) their configured sizes again, after one of them was
/// added, closed or sized: tmux takes the room for a pane that spans the
/// window from every pane beside it, and gives a closed one's room back
/// the same way, so the other pins of that direction change with it.
///
/// The ones around the others go first, since sizing a pin moves the ones
/// inside it and never the ones around it: `added` (panes made since
/// `inv` was read, the last one outermost), then the pins `inv` has, by
/// their depth in the layout. A pin the user sized or moved, `gone` (a
/// pin whose pane was just closed) and a pin the window has no room for
/// are left alone. `entries` records each size given.
async fn settle(
    conn: &Connection,
    inv: &Inventory,
    w: TmuxWindowId,
    pins: &[Pin],
    entries: &mut [Entry],
    (added, gone): (&[(String, TmuxPaneId)], Option<&str>),
    vertical: bool,
) -> Result<(), CommandError> {
    let across = |name: &str| {
        pins.iter()
            .find(|p| p.name == name && p.side.vertical() == vertical)
    };
    if inv.windows.get(&w).is_none_or(|i| i.zoomed) {
        // Sized when the window is no longer zoomed.
        for e in entries.iter_mut() {
            if e.size != Sizing::User && across(&e.name).is_some() {
                e.size = Sizing::Added;
            }
        }
        return Ok(());
    }
    let mut depth = BTreeMap::new();
    if let Some(domain::WindowLayout::Tiled(node)) = inv.windows.get(&w).map(|i| &i.layout) {
        depths(node, 0, &mut depth);
    }
    let mut order: Vec<(&Pin, TmuxPaneId)> = added
        .iter()
        .rev()
        .filter_map(|(name, pane)| Some((across(name)?, *pane)))
        .collect();
    let mut there: Vec<(u32, &Pin, TmuxPaneId)> = inv
        .panes
        .iter()
        .filter(|(_, p)| p.window == w)
        .filter_map(|(id, p)| {
            let name = p.pin.as_deref()?;
            if Some(name) == gone || added.iter().any(|(n, _)| n == name) {
                return None;
            }
            let pin = across(name)?;
            let at = rect(inv, *id).is_some_and(|r| at_side(inv, w, *id, r, pin.side));
            at.then(|| (depth.get(id).copied().unwrap_or(u32::MAX), pin, *id))
        })
        .collect();
    there.sort_by_key(|(d, _, id)| (*d, id.0));
    order.extend(there.into_iter().map(|(_, pin, id)| (pin, id)));
    let (cols, rows) = window_size(inv, w);
    let extent = if vertical { cols } else { rows };
    for (pin, pane) in order {
        let Some(entry) = entries.iter_mut().find(|e| e.name == pin.name) else {
            continue;
        };
        if entry.size == Sizing::User || !fits(pin, cols, rows) {
            continue;
        }
        let n = pin.size.cells(extent);
        let (c, r) = if vertical {
            (Some(n), None)
        } else {
            (None, Some(n))
        };
        ops::resize_pane(conn, pane, c, r).await?;
        entry.size = Sizing::Set { set: n, extent };
    }
    Ok(())
}

/// Keep a pin's size in window `w`: the configured size again after the
/// window's size changed, a new configured size, and nothing once the
/// user sized or moved it. Returns the entry's new state when it changed,
/// and whether the pane was given a size (the pins of its direction are
/// then settled, [`settle`]).
async fn keep_size(
    conn: &Connection,
    inv: &Inventory,
    w: TmuxWindowId,
    pin: &Pin,
    state: Sizing,
) -> Result<(Option<Sizing>, bool), CommandError> {
    if state == Sizing::User || inv.windows.get(&w).is_none_or(|i| i.zoomed) {
        return Ok((None, false));
    }
    let Some((pane, _)) = inv
        .panes
        .iter()
        .find(|(_, p)| p.window == w && p.pin.as_deref() == Some(pin.name.as_str()))
    else {
        return Ok((None, false));
    };
    let (Some(r), (cols, rows)) = (rect(inv, *pane), window_size(inv, w)) else {
        return Ok((None, false));
    };
    let (width, height) = (u32::from(r.cols), u32::from(r.rows));
    let at_side = at_side(inv, w, *pane, r, pin.side);
    let (actual, extent) = if pin.side.vertical() {
        (width, cols)
    } else {
        (height, rows)
    };
    // In a window too small for it, the pin keeps what tmux gave it.
    let desired = if fits(pin, cols, rows) {
        pin.size.cells(extent)
    } else {
        actual
    };
    Ok(match decide(state, actual, extent, desired, at_side) {
        Resize::Keep => (None, false),
        Resize::User => (Some(Sizing::User), false),
        Resize::Record(n) => (Some(Sizing::Set { set: n, extent }), false),
        Resize::To(n) => {
            let (c, r) = if pin.side.vertical() {
                (Some(n), None)
            } else {
                (None, Some(n))
            };
            ops::resize_pane(conn, *pane, c, r).await?;
            (Some(Sizing::Set { set: n, extent }), true)
        }
    })
}

/// Bring tmux in line with the configured pins: record when new pins came
/// into force, close the panes of pins no longer configured, and add pins
/// to the windows that should have them. Returns whether tmux changed, so
/// the caller reads the inventory again.
pub async fn apply(
    state: &std::sync::Arc<crate::service::State>,
    conn: &Connection,
    inv: &Inventory,
    pins: &[Pin],
    first: bool,
) -> Result<bool, CommandError> {
    // Nothing pinned and nothing left of earlier pins: no tmux round trip
    // on this re-read (they come with every structural change). The first
    // apply after connecting always runs, so a server Dreamer started is
    // unmarked even with no pins: windows made later are not its first.
    if !first
        && pins.is_empty()
        && inv.panes.values().all(|p| p.pin.is_none())
        && inv.windows.values().all(|w| w.pins.is_empty())
    {
        return Ok(false);
    }
    let mut changed = false;
    let mut from = parse_from(&ops::global_option(conn, PINS_FROM).await?);
    let fresh = !ops::global_option(conn, FRESH).await?.is_empty();
    let newest = inv
        .windows
        .keys()
        .map(|w| i64::from(w.0))
        .max()
        .unwrap_or(-1);
    let before = from.clone();
    from.retain(|name, _| pins.iter().any(|p| &p.name == name));
    for pin in pins {
        from.entry(pin.name.clone())
            .or_insert(if fresh { -1 } else { newest });
    }
    if from != before {
        ops::set_global_option(conn, PINS_FROM, &format_from(&from)).await?;
    }
    if fresh {
        ops::set_global_option(conn, FRESH, "").await?;
    }

    // Pins no longer configured: their panes close, and windows forget
    // them, so a pin added again later starts afresh.
    for (pane, info) in &inv.panes {
        if let Some(name) = &info.pin
            && !pins.iter().any(|p| &p.name == name)
        {
            ops::kill_pane(conn, *pane).await?;
            changed = true;
        }
    }

    for (w, info) in &inv.windows {
        if !pinnable(inv, *w) || info.pins.trim() == NO_PINS {
            continue;
        }
        // The last pane of the user's own closed: the window goes with
        // it, rather than staying as a tab of pinned panes alone. Only
        // pins this window was given count, so a pinned pane the user
        // moved into a window of its own stays.
        let given = added(&info.pins);
        let here: Vec<Option<&str>> = inv
            .panes
            .values()
            .filter_map(|p| (p.window == *w).then_some(p.pin.as_deref()))
            .collect();
        if !here.is_empty()
            && here
                .iter()
                .all(|pin| pin.is_some_and(|n| given.contains(&n)))
        {
            log::info(format!(
                "pins: window @{} closed: only pinned panes were left",
                w.0
            ));
            ops::kill_window(conn, *w).await?;
            changed = true;
            continue;
        }
        let listed = parse_entries(&info.pins);
        let mut entries: Vec<Entry> = listed
            .iter()
            .filter(|e| pins.iter().any(|p| p.name == e.name))
            .cloned()
            .collect();
        let mut dirty = entries.len() != listed.len();
        let (cols, rows) = window_size(inv, *w);
        // The directions (across the width, across the height) in which
        // a pin was added or given a size: their pins are settled below.
        let mut unsettled = [false, false];
        let mut made: Vec<(String, TmuxPaneId)> = Vec::new();
        for pin in pins {
            if let Some(i) = entries.iter().position(|e| e.name == pin.name) {
                let (next, sized) = keep_size(conn, inv, *w, pin, entries[i].size).await?;
                if let Some(next) = next {
                    entries[i].size = next;
                    dirty = true;
                }
                unsettled[usize::from(pin.side.vertical())] |= sized;
                continue;
            }
            if pin.except.contains(&info.name) {
                continue;
            }
            let new = i64::from(w.0) > from.get(&pin.name).copied().unwrap_or(i64::MAX);
            if !(new || pin.existing) || !fits(pin, cols, rows) {
                continue;
            }
            if let Some(pane) = add(state, conn, inv, *w, pin).await? {
                log::info(format!(
                    "pins: added `{}` to window @{} as pane %{}",
                    pin.name, w.0, pane.0
                ));
                entries.push(Entry {
                    name: pin.name.clone(),
                    size: Sizing::Added,
                });
                dirty = true;
                unsettled[usize::from(pin.side.vertical())] = true;
                made.push((pin.name.clone(), pane));
            }
        }
        for vertical in [false, true] {
            if unsettled[usize::from(vertical)] {
                settle(conn, inv, *w, pins, &mut entries, (&made, None), vertical).await?;
            }
        }
        if dirty {
            list_on(conn, *w, &entries).await?;
            changed = true;
        }
    }
    Ok(changed)
}

/// Apply the configured pins to the endpoint's tmux server, and read the
/// inventory again when that changed it. A failure is logged; the next
/// change to tmux tries again.
pub async fn sync(
    state: &std::sync::Arc<crate::service::State>,
    ep: &mut workspace_host::Endpoint,
    first: bool,
) {
    let pins = state.pins.lock().map(|p| p.clone()).unwrap_or_default();
    // A pinned app's instance ends with its pin; hiding its panes leaves
    // it running while the pin is configured.
    for name in state.instances.names() {
        if pinned_apps::is_pin_instance(&name)
            && !pins.iter().any(|p| {
                matches!(p.what, PinWhat::App { .. }) && pinned_apps::instance_name(&p.name) == name
            })
        {
            log::info(format!("pins: {name} stopped with its pin"));
            let _ = state.instances.stop(state, &name);
        }
    }
    match apply(state, &ep.conn, ep.tracker.inventory(), &pins, first).await {
        Ok(true) => {
            if let Err(e) = ep.tracker.refresh().await {
                log::warn(format!("pins: re-reading tmux: {e}"));
            }
        }
        Ok(false) => {}
        Err(e) => log::warn(format!("pins: {}", ops::failure_message(&e))),
    }
}

/// Add `pin` to window `w` now, whatever its record says (`pins.show`).
pub async fn show(
    state: &std::sync::Arc<crate::service::State>,
    conn: &Connection,
    inv: &Inventory,
    w: TmuxWindowId,
    pin: &Pin,
) -> Result<Option<TmuxPaneId>, CommandError> {
    if let Some((pane, _)) = inv
        .panes
        .iter()
        .find(|(_, p)| p.window == w && p.pin.as_deref() == Some(pin.name.as_str()))
    {
        return Ok(Some(*pane));
    }
    let pane = add(state, conn, inv, w, pin).await?;
    if let Some(new) = pane {
        let listed = inv
            .windows
            .get(&w)
            .map(|i| i.pins.clone())
            .unwrap_or_default();
        let mut entries = with_added(parse_entries(&listed), &pin.name, true);
        // The pins first, then the other panes within what is left.
        let pins = state.pins.lock().map(|p| p.clone()).unwrap_or_default();
        let added = [(pin.name.clone(), new)];
        let vertical = pin.side.vertical();
        settle(conn, inv, w, &pins, &mut entries, (&added, None), vertical).await?;
        list_on(conn, w, &entries).await?;
        restore_sizes(conn, inv, w, &pin.name).await;
    }
    Ok(pane)
}

/// A hidden pin, the size each other pane of its window had then (`(pane,
/// cols, rows)`), and the other pins shown there then (`None` in a record
/// written before these were kept).
type KeptSizes = (String, Vec<(u32, u16, u16)>, Option<Vec<String>>);

/// The sizes kept for each pin hidden in a window, from the window's
/// option: `(pin, [(pane, cols, rows)])`.
fn parse_sizes(text: &str) -> Vec<KeptSizes> {
    text.split(';')
        .filter_map(|entry| {
            let (pin, rest) = entry.split_once('|')?;
            let (panes, beside) = match rest.split_once('|') {
                Some((panes, names)) => (
                    panes,
                    Some(
                        names
                            .split(',')
                            .filter(|n| !n.is_empty())
                            .map(str::to_owned)
                            .collect(),
                    ),
                ),
                None => (rest, None),
            };
            let panes = panes
                .split(',')
                .filter_map(|p| {
                    let (id, size) = p.split_once(':')?;
                    let (cols, rows) = size.split_once('x')?;
                    Some((
                        id.strip_prefix('%')?.parse().ok()?,
                        cols.parse().ok()?,
                        rows.parse().ok()?,
                    ))
                })
                .collect();
            Some((pin.to_owned(), panes, beside))
        })
        .collect()
}

fn format_sizes(all: &[KeptSizes]) -> String {
    all.iter()
        .map(|(pin, panes, beside)| {
            let panes: Vec<String> = panes
                .iter()
                .map(|(id, c, r)| format!("%{id}:{c}x{r}"))
                .collect();
            match beside {
                Some(names) => format!("{pin}|{}|{}", panes.join(","), names.join(",")),
                None => format!("{pin}|{}", panes.join(",")),
            }
        })
        .collect::<Vec<_>>()
        .join(";")
}

/// The pins shown in window `w` other than `name`, in order.
fn pins_shown(inv: &Inventory, w: TmuxWindowId, name: &str) -> Vec<String> {
    let mut names: Vec<String> = inv
        .panes
        .values()
        .filter(|p| p.window == w)
        .filter_map(|p| p.pin.clone())
        .filter(|n| n != name)
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// Keep the sizes the window's other panes have now, for `restore_sizes`
/// when pin `name` is shown again: closing its pane gives its room to a
/// neighbour, and adding it back takes room from wherever tmux finds it.
async fn keep_sizes(conn: &Connection, inv: &Inventory, w: TmuxWindowId, name: &str) {
    let panes: Vec<(u32, u16, u16)> = inv
        .panes
        .iter()
        .filter(|(_, p)| p.window == w && p.pin.is_none())
        .map(|(id, p)| (id.0, p.cols, p.rows))
        .collect();
    if panes.is_empty() {
        return;
    }
    let kept = ops::window_option(conn, w, ops::WINDOW_PIN_SIZES)
        .await
        .unwrap_or_default();
    let mut all = parse_sizes(&kept);
    all.retain(|(pin, _, _)| pin != name);
    all.push((name.to_owned(), panes, Some(pins_shown(inv, w, name))));
    let _ = ops::set_window_option(conn, w, ops::WINDOW_PIN_SIZES, &format_sizes(&all)).await;
}

/// Give the window's panes the sizes they had when pin `name` was hidden
/// (those that are still there), and forget them. They are for the pins
/// that were shown beside it then: with other pins shown now, the panes
/// have other room to share, and are left as tmux made them.
async fn restore_sizes(conn: &Connection, inv: &Inventory, w: TmuxWindowId, name: &str) {
    let Ok(kept) = ops::window_option(conn, w, ops::WINDOW_PIN_SIZES).await else {
        return;
    };
    let mut all = parse_sizes(&kept);
    let Some(at) = all.iter().position(|(pin, _, _)| pin == name) else {
        return;
    };
    let (_, panes, beside) = all.remove(at);
    let same = beside.is_none_or(|then| then == pins_shown(inv, w, name));
    for (id, cols, rows) in panes {
        let pane = TmuxPaneId(id);
        if same && inv.panes.get(&pane).is_some_and(|p| p.window == w) {
            // One a split no longer allows is left as tmux made it.
            let _ =
                ops::resize_pane(conn, pane, Some(u32::from(cols)), Some(u32::from(rows))).await;
        }
    }
    let _ = ops::set_window_option(conn, w, ops::WINDOW_PIN_SIZES, &format_sizes(&all)).await;
}

/// Close `pin`'s pane in window `w` and list the pin there, so it is not
/// added back (`pins.hide`). Returns whether there was a pane.
pub async fn hide(
    conn: &Connection,
    inv: &Inventory,
    w: TmuxWindowId,
    name: &str,
    pins: &[Pin],
) -> Result<bool, CommandError> {
    let panes: Vec<TmuxPaneId> = inv
        .panes
        .iter()
        .filter(|(_, p)| p.window == w && p.pin.as_deref() == Some(name))
        .map(|(id, _)| *id)
        .collect();
    // Listed first: closing the window's last pane closes the window.
    let listed = inv
        .windows
        .get(&w)
        .map(|i| i.pins.clone())
        .unwrap_or_default();
    let mut entries = parse_entries(&listed);
    if !entries.iter().any(|e| e.name == name) && inv.windows.contains_key(&w) {
        entries = with_added(entries, name, false);
        list_on(conn, w, &entries).await?;
    }
    if !panes.is_empty() {
        keep_sizes(conn, inv, w, name).await;
    }
    for p in &panes {
        ops::kill_pane(conn, *p).await?;
    }
    // The room it had went to every pane beside it: the other pins of its
    // direction get their sizes again, when the window is still there.
    let others = inv
        .panes
        .iter()
        .any(|(id, p)| p.window == w && !panes.contains(id));
    if let (false, true, Some(pin)) = (
        panes.is_empty(),
        others,
        pins.iter().find(|p| p.name == name),
    ) {
        let before = entries.clone();
        let vertical = pin.side.vertical();
        settle(
            conn,
            inv,
            w,
            pins,
            &mut entries,
            (&[], Some(name)),
            vertical,
        )
        .await?;
        if entries != before {
            list_on(conn, w, &entries).await?;
        }
    }
    Ok(!panes.is_empty())
}

/// Close what showed instance `instance`, which was stopped: its view
/// panes would otherwise stay as panes that draw nothing. A pin's pane
/// is hidden in its window, as `pins.hide` does it (the pin shows the
/// app again, started anew, where it is next shown); any other view pane
/// is closed. Whether anything closed.
pub async fn close_views(
    state: &std::sync::Arc<crate::service::State>,
    instance: &str,
) -> Result<bool, api::RpcError> {
    let mut guard = state.endpoint().await?;
    let Some(ep) = guard.as_mut() else {
        return Ok(false);
    };
    let inv = ep.tracker.inventory();
    let pins = state.pins.lock().map(|p| p.clone()).unwrap_or_default();
    let shown: Vec<(TmuxPaneId, TmuxWindowId, Option<String>)> = inv
        .panes
        .iter()
        .filter(|(_, p)| {
            p.view
                .as_deref()
                .and_then(|v| v.split_once('/'))
                .is_some_and(|(i, _)| i == instance)
        })
        .map(|(id, p)| (*id, p.window, p.pin.clone()))
        .collect();
    if shown.is_empty() {
        return Ok(false);
    }
    let mut hidden: Vec<(TmuxWindowId, &str)> = Vec::new();
    for (pane, window, pin) in &shown {
        let closed = match pin.as_deref() {
            Some(name) if hidden.contains(&(*window, name)) => Ok(()),
            Some(name) => {
                hidden.push((*window, name));
                hide(&ep.conn, inv, *window, name, &pins).await.map(|_| ())
            }
            None => ops::kill_pane(&ep.conn, *pane).await,
        };
        if let Err(e) = closed {
            log::warn(format!(
                "apps: view pane %{} of {instance} was not closed: {}",
                pane.0,
                ops::failure_message(&e)
            ));
        }
    }
    ep.tracker.refresh().await.map_err(|e| {
        api::RpcError::new(api::code::UNAVAILABLE, format!("cannot read tmux: {e}"))
    })?;
    crate::service::publish_topology(state, ep);
    Ok(true)
}

fn describe(pin: &Pin) -> (String, String, String) {
    let what = match &pin.what {
        PinWhat::Exec(argv) => format!("exec: {}", argv.join(" ")),
        PinWhat::Shell(c) => format!("shell: {c}"),
        PinWhat::Run(c) => format!("run: {c}"),
        PinWhat::Web(url) => format!("web: {url}"),
        PinWhat::App { app, view } if view == app_protocol::MAIN_VIEW => format!("app: {app}"),
        PinWhat::App { app, view } => format!("app: {app}, view: {view}"),
    };
    let side = match pin.side {
        PinSide::Left => "left",
        PinSide::Right => "right",
        PinSide::Top => "top",
        PinSide::Bottom => "bottom",
    };
    let size = match pin.size {
        PinSize::Percent(p) => format!("{p}%"),
        PinSize::Cells(c) => c.to_string(),
    };
    (what, side.to_owned(), size)
}

fn invalid(msg: impl Into<String>) -> api::RpcError {
    api::RpcError::new(api::code::INVALID_PARAMS, msg)
}

fn unconnected() -> api::RpcError {
    api::RpcError::new(api::code::UNAVAILABLE, "endpoint not connected")
}

/// `pins.list`.
pub async fn list(
    state: &std::sync::Arc<crate::service::State>,
) -> Result<api::PinList, api::RpcError> {
    let pins = state.pins.lock().map(|p| p.clone()).unwrap_or_default();
    let guard = state.endpoint().await?;
    let ep = guard.as_ref().ok_or_else(unconnected)?;
    let inv = ep.tracker.inventory();
    Ok(api::PinList {
        pins: pins
            .iter()
            .map(|pin| {
                let (what, side, size) = describe(pin);
                let (panes, windows): (Vec<u32>, Vec<u32>) = inv
                    .panes
                    .iter()
                    .filter(|(_, p)| p.pin.as_deref() == Some(pin.name.as_str()))
                    .map(|(id, p)| (id.0, p.window.0))
                    .unzip();
                let hidden = inv
                    .windows
                    .iter()
                    .filter(|(w, info)| {
                        added(&info.pins).contains(&pin.name.as_str()) && !windows.contains(&w.0)
                    })
                    .map(|(w, _)| w.0)
                    .collect();
                let (problem, instance) = match &pin.what {
                    PinWhat::App { app, .. } => {
                        let instance = pinned_apps::instance_name(&pin.name);
                        (
                            state.pinned_apps.problem(app),
                            state.instances.app_of(&instance).map(|_| instance),
                        )
                    }
                    _ => (None, None),
                };
                api::PinInfo {
                    name: pin.name.clone(),
                    what,
                    side,
                    size,
                    panes,
                    windows,
                    hidden,
                    problem,
                    instance,
                }
            })
            .collect(),
    })
}

/// `pins.show` (`show`) and `pins.hide`.
pub async fn change(
    state: &std::sync::Arc<crate::service::State>,
    p: api::PinsRequest,
    show_it: bool,
) -> Result<api::PinChange, api::RpcError> {
    let pins = state.pins.lock().map(|p| p.clone()).unwrap_or_default();
    let pin = match &p.name {
        Some(n) => pins
            .iter()
            .find(|pin| &pin.name == n)
            .ok_or_else(|| invalid(format!("no pin is named `{n}`")))?,
        None => match pins.as_slice() {
            [one] => one,
            [] => {
                return Err(invalid(
                    "no pins are configured (`pinned:` in dreamer.yaml)",
                ));
            }
            _ => return Err(invalid("name the pin: more than one is configured")),
        },
    }
    .clone();
    let mut guard = state.endpoint().await?;
    let ep = guard.as_mut().ok_or_else(unconnected)?;
    let inv = ep.tracker.inventory();
    let window = match (p.window, p.pane) {
        (Some(w), _) => TmuxWindowId(w),
        (None, Some(pane)) => inv
            .panes
            .get(&TmuxPaneId(pane))
            .map(|i| i.window)
            .ok_or_else(|| invalid(format!("no pane %{pane}")))?,
        (None, None) => inv
            .sessions
            .iter()
            .filter(|(_, s)| !s.name.starts_with(OWN_SESSION_PREFIX))
            .max_by_key(|(_, s)| s.attached)
            .and_then(|(_, s)| s.active_window)
            .ok_or_else(|| invalid("name a window or a pane"))?,
    };
    if !inv.windows.contains_key(&window) {
        return Err(invalid(format!("no window @{}", window.0)));
    }
    let refused = |e: CommandError| invalid(ops::failure_message(&e));
    let pane = if show_it {
        let (cols, rows) = window_size(inv, window);
        if fits(&pin, cols, rows) {
            show(state, &ep.conn, inv, window, &pin)
                .await
                .map_err(refused)?
        } else {
            None
        }
    } else {
        hide(&ep.conn, inv, window, &pin.name, &pins)
            .await
            .map_err(refused)?;
        None
    };
    ep.tracker.refresh().await.map_err(|e| {
        api::RpcError::new(api::code::UNAVAILABLE, format!("cannot read tmux: {e}"))
    })?;
    crate::service::publish_topology(state, ep);
    Ok(api::PinChange {
        name: pin.name.clone(),
        window: window.0,
        pane: pane.map(|p| p.0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_remembers_each_pin_and_how_it_was_sized() {
        let text = "side/34/200 board/user notes junk/x/y";
        let e = parse_entries(text);
        assert_eq!(
            e.iter().map(|e| e.size).collect::<Vec<_>>(),
            vec![
                Sizing::Set {
                    set: 34,
                    extent: 200
                },
                Sizing::User,
                Sizing::Added,
                Sizing::Added
            ]
        );
        assert_eq!(added(text), vec!["side", "board", "notes", "junk"]);
        assert_eq!(format_entries(&e[..3]), "side/34/200 board/user notes");
    }

    #[test]
    fn a_size_comes_back_after_the_window_changes_and_never_against_the_user() {
        let set = |set, extent| Sizing::Set { set, extent };
        // Just added: record what it got, or put the configured size.
        assert_eq!(decide(Sizing::Added, 25, 100, 25, true), Resize::Record(25));
        assert_eq!(decide(Sizing::Added, 20, 100, 25, true), Resize::To(25));
        // The window shrank and tmux took it from the pin: back to size.
        assert_eq!(decide(set(34, 200), 8, 120, 34, true), Resize::To(34));
        assert_eq!(decide(set(50, 200), 8, 120, 30, true), Resize::To(30));
        // Same window size, another pane size: the user resized it.
        assert_eq!(decide(set(34, 200), 50, 200, 34, true), Resize::User);
        assert_eq!(decide(Sizing::User, 8, 120, 34, true), Resize::Keep);
        // Moved away from its side: left alone from then on.
        assert_eq!(decide(set(34, 200), 34, 200, 34, false), Resize::User);
        // A new configured size, on a pin the user did not touch.
        assert_eq!(decide(set(34, 200), 34, 200, 40, true), Resize::To(40));
        assert_eq!(decide(set(34, 200), 34, 200, 34, true), Resize::Keep);
    }

    #[test]
    fn the_record_round_trips_and_ignores_what_it_cannot_read() {
        let from = parse_from("usage=12 btop=-1 junk notes=x");
        assert_eq!(from.len(), 2);
        assert_eq!(from["btop"], -1);
        assert_eq!(parse_from(&format_from(&from)), from);
    }

    #[test]
    fn a_pin_goes_only_where_the_other_panes_keep_room() {
        let pin = |side, size| Pin {
            name: "a".into(),
            what: PinWhat::Run("a".into()),
            side,
            size,
            except: vec![],
            existing: false,
        };
        let right = pin(PinSide::Right, PinSize::Cells(30));
        assert!(fits(&right, 51, 10));
        assert!(!fits(&right, 50, 10));
        let bottom = pin(PinSide::Bottom, PinSize::Percent(25));
        // A quarter of 7 rows is 1, leaving 5; of 6 rows, 1 leaves 4.
        assert!(fits(&bottom, 10, 7));
        assert!(!fits(&bottom, 10, 6));
    }
}
