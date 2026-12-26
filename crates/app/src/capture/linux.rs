//! A window of this desktop as an image, on Linux.
//!
//! GPUI reads no frame back here, so the image comes from the display:
//!
//! - **X11** (an X server's or Xwayland's window): ImageMagick's `import
//!   -window ID` reads the window's own pixels from the X server.
//! - **Wayland**: under Hyprland or sway, which say where a process's
//!   window is (`hyprctl clients -j`, `swaymsg -t get_tree`), `grim -g`
//!   captures that rectangle of the screen. The gate's headless display
//!   is sway.
//!
//! Anything else answers what is missing. A rectangle of the screen
//! holds whatever is drawn there: a window above Dreamer's is in the
//! image, and so is a lock screen (Hyprland says when it is locked, and
//! nothing is captured then).
//!
//! [`Shown::of`] runs on the UI thread and only reads the window's
//! handle; [`shot`] starts the tools and waits for them, on any other
//! thread.

use std::path::Path;
use std::process::Command;

use raw_window_handle::{HasWindowHandle, RawWindowHandle};

/// A window as the display knows it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Shown {
    /// The X11 window, for a window on X11.
    x11: Option<u32>,
    /// The window's size in points, to tell this process's windows apart.
    size: (f32, f32),
}

impl Shown {
    pub(crate) fn of(window: &gpui::Window) -> Shown {
        let x11 = match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Xcb(h)) => Some(h.window.get()),
            Ok(RawWindowHandle::Xlib(h)) => u32::try_from(h.window).ok(),
            _ => None,
        };
        let size = window.bounds().size;
        Shown {
            x11,
            size: (f32::from(size.width), f32::from(size.height)),
        }
    }
}

/// Write the whole window as a PNG at `path`, at the display's scale.
/// Waits for the tools: not for the UI thread.
pub(crate) fn shot(shown: Shown, path: &Path) -> Result<(), String> {
    let _ = std::fs::remove_file(path);
    if let Some(id) = shown.x11 {
        let mut to = std::ffi::OsString::from("png:");
        to.push(path);
        let import = Command::new("import")
            .args(["-window", &format!("{id:#x}")])
            .arg(to)
            .output()
            .map_err(|e| missing("import", "ImageMagick's `import`", &e))?;
        if !path.is_file() {
            return Err(format!(
                "the window could not be captured: import: {}",
                String::from_utf8_lossy(&import.stderr).trim()
            ));
        }
        return Ok(());
    }
    let rect = on_screen(shown)?;
    let grim = Command::new("grim")
        .args(["-g", &rect])
        .arg(path)
        .output()
        .map_err(|e| missing("grim", "`grim`", &e))?;
    if !path.is_file() {
        return Err(format!(
            "the window could not be captured: grim: {}",
            String::from_utf8_lossy(&grim.stderr).trim()
        ));
    }
    Ok(())
}

fn hyprland() -> bool {
    std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some_and(|v| !v.is_empty())
}

fn sway() -> bool {
    std::env::var_os("SWAYSOCK").is_some_and(|v| !v.is_empty())
}

/// Why `tool` (`named` in full) did not start.
fn missing(tool: &str, named: &str, e: &std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::NotFound {
        format!("the window could not be captured: {named} is not installed")
    } else {
        format!("the window could not be captured: {tool}: {e}")
    }
}

/// What `tool` printed as JSON.
fn asked(tool: &str, args: &[&str]) -> Result<serde_json::Value, String> {
    let out = Command::new(tool)
        .args(args)
        .output()
        .map_err(|e| missing(tool, &format!("`{tool}`"), &e))?;
    serde_json::from_slice(&out.stdout).map_err(|_| {
        format!(
            "the window could not be captured: {tool} {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        )
    })
}

/// The window's rectangle in the compositor's layout, as `grim -g` takes
/// it (`x,y wxh`).
fn on_screen(shown: Shown) -> Result<String, String> {
    let pid = std::process::id();
    let windows = if hyprland() {
        let locked = asked("hyprctl", &["-j", "locked"])
            .ok()
            .and_then(|v| v["locked"].as_bool())
            .unwrap_or(false);
        if locked {
            return Err(
                "the window could not be captured: the session is locked, and a capture \
                 would show the lock screen"
                    .into(),
            );
        }
        hyprland_windows(&asked("hyprctl", &["clients", "-j"])?, pid)
    } else if sway() {
        let mut found = Vec::new();
        sway_windows(
            &asked("swaymsg", &["-t", "get_tree", "-r"])?,
            pid,
            &mut found,
        );
        found
    } else {
        return Err(
            "the window could not be captured: a Wayland window needs Hyprland or sway \
             (and `grim`); this compositor does not say where a window is"
                .into(),
        );
    };
    closest(&windows, shown.size)
        .map(|[x, y, w, h]| format!("{x},{y} {w}x{h}"))
        .ok_or_else(|| "this desktop's window is not on the screen".to_owned())
}

/// A window's rectangle in the layout: x, y, width, height.
type Rect = [i64; 4];

/// The rectangle whose size is nearest `size`: this process may show
/// several windows, and a Wayland window does not know where it is.
fn closest(windows: &[Rect], size: (f32, f32)) -> Option<Rect> {
    let off = |r: &Rect| (r[2] as f32 - size.0).abs() + (r[3] as f32 - size.1).abs();
    windows
        .iter()
        .min_by(|a, b| off(a).total_cmp(&off(b)))
        .copied()
}

/// The visible windows of `pid` in sway's tree. A Wayland client's and an
/// Xwayland client's node both carry `pid` and `rect`.
fn sway_windows(tree: &serde_json::Value, pid: u32, found: &mut Vec<Rect>) {
    let r = &tree["rect"];
    let rect = [&r["x"], &r["y"], &r["width"], &r["height"]].map(|v| v.as_i64());
    if tree["pid"].as_u64() == Some(u64::from(pid))
        && tree["visible"].as_bool() == Some(true)
        && let [Some(x), Some(y), Some(w), Some(h)] = rect
        && w > 0
        && h > 0
    {
        found.push([x, y, w, h]);
    }
    for kind in ["nodes", "floating_nodes"] {
        for node in tree[kind].as_array().into_iter().flatten() {
            sway_windows(node, pid, found);
        }
    }
}

/// The mapped windows of `pid` among Hyprland's clients.
fn hyprland_windows(clients: &serde_json::Value, pid: u32) -> Vec<Rect> {
    clients
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| {
            c["pid"].as_u64() == Some(u64::from(pid))
                && c["mapped"].as_bool() == Some(true)
                && c["hidden"].as_bool() != Some(true)
        })
        .filter_map(|c| {
            Some([
                c["at"][0].as_i64()?,
                c["at"][1].as_i64()?,
                c["size"][0].as_i64()?,
                c["size"][1].as_i64()?,
            ])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_window_is_this_process_s_visible_one_of_the_nearest_size() {
        // sway: another process's window, this process's window on a
        // workspace that is not shown, and two that are shown (one
        // floating).
        let tree = json!({
            "rect": { "x": 0, "y": 0, "width": 1920, "height": 1200 },
            "nodes": [{
                "nodes": [
                    { "pid": 7, "visible": true,
                      "rect": { "x": 0, "y": 0, "width": 960, "height": 1200 } },
                    { "pid": 42, "visible": false,
                      "rect": { "x": 0, "y": 0, "width": 800, "height": 600 } },
                    { "pid": 42, "visible": true,
                      "rect": { "x": 960, "y": 0, "width": 960, "height": 1200 } },
                ],
                "floating_nodes": [
                    { "pid": 42, "visible": true,
                      "rect": { "x": 100, "y": 80, "width": 800, "height": 600 } },
                ],
            }],
        });
        let mut found = Vec::new();
        sway_windows(&tree, 42, &mut found);
        assert_eq!(found, [[960, 0, 960, 1200], [100, 80, 800, 600]]);
        assert_eq!(closest(&found, (800.0, 600.0)), Some([100, 80, 800, 600]));
        assert_eq!(closest(&found, (960.0, 1200.0)), Some([960, 0, 960, 1200]));

        // Hyprland: the same, from its list of clients.
        let clients = json!([
            { "pid": 7, "mapped": true, "hidden": false, "at": [0, 0], "size": [960, 1200] },
            { "pid": 42, "mapped": false, "hidden": false, "at": [0, 0], "size": [1, 1] },
            { "pid": 42, "mapped": true, "hidden": true, "at": [0, 0], "size": [800, 600] },
            { "pid": 42, "mapped": true, "hidden": false, "at": [966, 6], "size": [948, 1188] },
        ]);
        let found = hyprland_windows(&clients, 42);
        assert_eq!(found, [[966, 6, 948, 1188]]);
        assert_eq!(closest(&found, (948.0, 1188.0)), Some([966, 6, 948, 1188]));
        assert_eq!(closest(&[], (948.0, 1188.0)), None);
    }
}
