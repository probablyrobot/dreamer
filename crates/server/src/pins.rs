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

/// A global user option: `name=N` per pin, N the newest window id when the
/// pin came into force (`-1`: every window is new).
pub const PINS_FROM: &str = "@dreamer_pins_from";

/// A global user option the daemon sets on a tmux server it starts itself,
/// until pins are first applied: the server's first window is then new to
/// every pin.
pub const FRESH: &str = "@dreamer_fresh";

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
    window_pins.split_whitespace().collect()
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
    conn: &Connection,
    inv: &Inventory,
    w: TmuxWindowId,
    pin: &Pin,
) -> Result<Option<TmuxPaneId>, CommandError> {
    let Some(target) = anchor(inv, w) else {
        return Ok(None);
    };
    let (l, typed) = launch(pin);
    let pane = ops::split_full(conn, target, side(pin.side), Some(size(pin.size)), &l).await?;
    ops::set_pane_option(conn, pane, ops::PIN, &pin.name).await?;
    if let PinWhat::Web(url) = &pin.what {
        ops::set_pane_option(conn, pane, ops::SURFACE, &format!("web:{url}")).await?;
    }
    if let Some(c) = typed {
        ops::send_keys(conn, pane, &["-l".into(), c]).await?;
        ops::send_keys(conn, pane, &["Enter".into()]).await?;
    }
    Ok(Some(pane))
}

async fn list_on(conn: &Connection, w: TmuxWindowId, names: &[&str]) -> Result<(), CommandError> {
    ops::set_window_option(conn, w, ops::WINDOW_PINS, &names.join(" ")).await
}

/// Bring tmux in line with the configured pins: record when new pins came
/// into force, close the panes of pins no longer configured, and add pins
/// to the windows that should have them. Returns whether tmux changed, so
/// the caller reads the inventory again.
pub async fn apply(conn: &Connection, inv: &Inventory, pins: &[Pin]) -> Result<bool, CommandError> {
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
        if !pinnable(inv, *w) {
            continue;
        }
        let listed = added(&info.pins);
        let mut names: Vec<&str> = listed
            .iter()
            .copied()
            .filter(|n| pins.iter().any(|p| p.name == *n))
            .collect();
        let mut dirty = names.len() != listed.len();
        let (cols, rows) = window_size(inv, *w);
        for pin in pins {
            if names.contains(&pin.name.as_str()) || pin.except.contains(&info.name) {
                continue;
            }
            let new = i64::from(w.0) > from.get(&pin.name).copied().unwrap_or(i64::MAX);
            if !(new || pin.existing) || !fits(pin, cols, rows) {
                continue;
            }
            if let Some(pane) = add(conn, inv, *w, pin).await? {
                log::info(format!(
                    "pins: added `{}` to window @{} as pane %{}",
                    pin.name, w.0, pane.0
                ));
                names.push(&pin.name);
                dirty = true;
                changed = true;
            }
        }
        if dirty {
            list_on(conn, *w, &names).await?;
            changed = true;
        }
    }
    Ok(changed)
}

/// Apply the configured pins to the endpoint's tmux server, and read the
/// inventory again when that changed it. A failure is logged; the next
/// change to tmux tries again.
pub async fn sync(state: &crate::service::State, ep: &mut workspace_host::Endpoint) {
    let pins = state.pins.lock().map(|p| p.clone()).unwrap_or_default();
    match apply(&ep.conn, ep.tracker.inventory(), &pins).await {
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
    let pane = add(conn, inv, w, pin).await?;
    if pane.is_some() {
        let listed = inv
            .windows
            .get(&w)
            .map(|i| i.pins.clone())
            .unwrap_or_default();
        let mut names = added(&listed);
        if !names.contains(&pin.name.as_str()) {
            names.push(&pin.name);
        }
        list_on(conn, w, &names).await?;
    }
    Ok(pane)
}

/// Close `pin`'s pane in window `w` and list the pin there, so it is not
/// added back (`pins.hide`). Returns whether there was a pane.
pub async fn hide(
    conn: &Connection,
    inv: &Inventory,
    w: TmuxWindowId,
    name: &str,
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
    let mut names = added(&listed);
    if !names.contains(&name) && inv.windows.contains_key(&w) {
        names.push(name);
        list_on(conn, w, &names).await?;
    }
    for p in &panes {
        ops::kill_pane(conn, *p).await?;
    }
    Ok(!panes.is_empty())
}

fn describe(pin: &Pin) -> (String, String, String) {
    let what = match &pin.what {
        PinWhat::Exec(argv) => format!("exec: {}", argv.join(" ")),
        PinWhat::Shell(c) => format!("shell: {c}"),
        PinWhat::Run(c) => format!("run: {c}"),
        PinWhat::Web(url) => format!("web: {url}"),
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
                api::PinInfo {
                    name: pin.name.clone(),
                    what,
                    side,
                    size,
                    panes,
                    windows,
                    hidden,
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
            show(&ep.conn, inv, window, &pin).await.map_err(refused)?
        } else {
            None
        }
    } else {
        hide(&ep.conn, inv, window, &pin.name)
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
