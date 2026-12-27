//! Clicks and keys for the web smoke on X11, where a page is Chromium's
//! own window and takes the mouse and keys from the X server: they are
//! sent through the server's XTEST extension, so they reach whichever
//! window is under the pointer or has the input focus, as a person's do.
//!
//! XTEST moves the server's pointer and types into the focused window, so
//! keys are sent only while the focus is in this process's window.

use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{ConnectionExt as _, MapState, Window};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

/// X event codes, as XTEST takes them.
const KEY_PRESS: u8 = 2;
const KEY_RELEASE: u8 = 3;
const BUTTON_PRESS: u8 = 4;
const BUTTON_RELEASE: u8 = 5;
const MOTION: u8 = 6;

/// The mouse's buttons as the X server numbers them: the side buttons
/// come after the wheel's four.
pub(super) const LEFT: u8 = 1;
pub(super) const BACK: u8 = 8;
pub(super) const FORWARD: u8 = 9;

fn said(e: impl std::fmt::Display) -> String {
    format!("X11: {e}")
}

/// A connection with XTEST, and the screen's root window.
fn connect() -> Result<(RustConnection, Window), String> {
    let (c, screen) = x11rb::connect(None).map_err(said)?;
    c.xtest_get_version(2, 2)
        .map_err(said)?
        .reply()
        .map_err(|_| "the X server has no XTEST extension to send clicks and keys through")?;
    let root = c.setup().roots[screen].root;
    Ok((c, root))
}

/// Why clicks and keys cannot be sent here, if they cannot.
pub(super) fn unavailable() -> Option<String> {
    connect()
        .and_then(|(c, root)| toplevel(&c, root).map(drop))
        .err()
}

/// This process's window: the largest one shown that names this process
/// (`_NET_WM_PID`, which the toolkit sets), among the root's children and
/// theirs (a window manager may have put it in a frame of its own).
fn toplevel(c: &RustConnection, root: Window) -> Result<Window, String> {
    let pid = c
        .intern_atom(false, b"_NET_WM_PID")
        .map_err(said)?
        .reply()
        .map_err(said)?
        .atom;
    let children = |w: Window| -> Vec<Window> {
        c.query_tree(w)
            .ok()
            .and_then(|r| r.reply().ok())
            .map(|t| t.children)
            .unwrap_or_default()
    };
    let mut found: Option<(u32, Window)> = None;
    for outer in children(root) {
        for w in std::iter::once(outer).chain(children(outer)) {
            let mine = c
                .get_property(
                    false,
                    w,
                    pid,
                    x11rb::protocol::xproto::AtomEnum::CARDINAL,
                    0,
                    1,
                )
                .ok()
                .and_then(|r| r.reply().ok())
                .and_then(|p| p.value32().and_then(|mut v| v.next()))
                == Some(std::process::id());
            if !mine {
                continue;
            }
            let shown = c
                .get_window_attributes(w)
                .ok()
                .and_then(|r| r.reply().ok())
                .is_some_and(|a| a.map_state == MapState::VIEWABLE);
            let Some(g) = c.get_geometry(w).ok().and_then(|r| r.reply().ok()) else {
                continue;
            };
            let area = u32::from(g.width) * u32::from(g.height);
            if shown && found.is_none_or(|(a, _)| area > a) {
                found = Some((area, w));
            }
        }
    }
    found
        .map(|(_, w)| w)
        .ok_or_else(|| "this process has no window shown on the X server".to_owned())
}

/// Whether the X server's input focus is `window` or inside it.
fn focus_inside(c: &RustConnection, window: Window) -> bool {
    let Some(mut at) = c
        .get_input_focus()
        .ok()
        .and_then(|r| r.reply().ok())
        .map(|r| r.focus)
    else {
        return false;
    };
    for _ in 0..16 {
        if at == window {
            return true;
        }
        match c.query_tree(at).ok().and_then(|r| r.reply().ok()) {
            Some(t) if t.parent != 0 && t.parent != t.root => at = t.parent,
            _ => return false,
        }
    }
    false
}

/// Move the pointer to (`x`, `y`) in this process's window, in device
/// pixels from its top left, as a mouse's own motion (so the press that
/// follows comes from a device the window has seen move). A server that
/// leaves the pointer where it was (a compositor's own pointer is over
/// the window) is an error.
pub(super) fn point(x: f32, y: f32) -> Result<(), String> {
    let (c, root) = connect()?;
    let window = toplevel(&c, root)?;
    let (x, y) = (x.round() as i16, y.round() as i16);
    let at = c
        .translate_coordinates(window, root, x, y)
        .map_err(said)?
        .reply()
        .map_err(said)?;
    c.warp_pointer(x11rb::NONE, window, 0, 0, 0, 0, x, y)
        .map_err(said)?;
    // Absolute, on the root window.
    c.xtest_fake_input(MOTION, 0, x11rb::CURRENT_TIME, root, at.dst_x, at.dst_y, 0)
        .map_err(said)?;
    let now = c
        .query_pointer(window)
        .map_err(said)?
        .reply()
        .map_err(said)?;
    if (now.win_x, now.win_y) != (x, y) {
        return Err(format!(
            "the X server left the pointer at {},{} of the window, not at {x},{y}",
            now.win_x, now.win_y
        ));
    }
    Ok(())
}

/// Press (`down`) or release mouse button `button` where the pointer is.
pub(super) fn button(button: u8, down: bool) -> Result<(), String> {
    let (c, root) = connect()?;
    let event = if down { BUTTON_PRESS } else { BUTTON_RELEASE };
    c.xtest_fake_input(event, button, x11rb::CURRENT_TIME, root, 0, 0, 0)
        .map_err(said)?;
    sent(&c)
}

/// Wait until the server has taken what was sent: a connection closed
/// with requests unread loses them.
fn sent(c: &RustConnection) -> Result<(), String> {
    c.get_input_focus()
        .map_err(said)?
        .reply()
        .map(drop)
        .map_err(said)
}

/// The X keysym of a key as the keymap names it (`l`, `=`, `enter`).
fn keysym(key: &str) -> Option<u32> {
    Some(match key {
        "ctrl" => 0xffe3,
        "shift" => 0xffe1,
        "alt" => 0xffe9,
        "enter" => 0xff0d,
        "escape" => 0xff1b,
        "backspace" => 0xff08,
        "left" => 0xff51,
        "right" => 0xff53,
        k => {
            let mut chars = k.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) if c.is_ascii_graphic() => u32::from(c),
                _ => return None,
            }
        }
    })
}

/// Press and release the keys of `chord`, as the keymap writes it
/// (`ctrl-shift-l`, `enter`): its modifiers held around its key. The
/// focus must be in this process's window.
pub(super) fn press(chord: &str) -> Result<(), String> {
    let (c, root) = connect()?;
    let window = toplevel(&c, root)?;
    if !focus_inside(&c, window) {
        return Err(NOT_FOCUSED.into());
    }
    let setup = c.setup();
    let (first, last) = (setup.min_keycode, setup.max_keycode);
    let map = c
        .get_keyboard_mapping(first, last - first + 1)
        .map_err(said)?
        .reply()
        .map_err(said)?;
    let per = usize::from(map.keysyms_per_keycode).max(1);
    let code = |key: &str| -> Result<u8, String> {
        let sym = keysym(key).ok_or_else(|| format!("no X keysym for the key `{key}`"))?;
        map.keysyms
            .chunks(per)
            .position(|syms| syms.first() == Some(&sym))
            .map(|i| first + i as u8)
            .ok_or_else(|| format!("the X server's keyboard has no key for `{key}`"))
    };
    let codes: Vec<u8> = chord.split('-').map(code).collect::<Result<_, _>>()?;
    let events = codes
        .iter()
        .map(|c| (KEY_PRESS, *c))
        .chain(codes.iter().rev().map(|c| (KEY_RELEASE, *c)));
    for (event, code) in events {
        c.xtest_fake_input(event, code, x11rb::CURRENT_TIME, root, 0, 0, 0)
            .map_err(said)?;
    }
    sent(&c)
}

/// What [`press`] says when another window has the input focus.
pub(super) const NOT_FOCUSED: &str =
    "the X server's input focus is not in Dreamer's window, so keys would go elsewhere";
