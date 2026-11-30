//! Pinned panes in the desktop, part of `dreamer --smoke-clipboard` (on a
//! private configuration directory and an isolated server): an app pinned
//! from the palette is in each new tab from the first state the window
//! sees of it, drawn natively; hiding and showing it work, and the
//! next-pane command never lands on it.

use std::time::Duration;

use gpui::{AnyWindowHandle, AppContext as _, AsyncApp, WeakEntity};

use super::super::{PaneView, Workspace};
use super::{fail, read, wait_long};
use crate::palette::Command;

const MANIFEST: &str = r#"schema_version = 2
id = "smoke.pincount"
version = "0.1.0"
title = "Pinned count"

[script]
source = "app.js"
"#;

const APP_JS: &str = r#"import { app, ui } from "dreamer";

app({
  state: { n: 0 },
  view: (s) => ui.text({ key: "said", text: "pinned " + s.n }),
});
"#;

const TEN: Duration = Duration::from_secs(10);

fn command(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    cmd: Command,
    name: Option<&str>,
) {
    let name = name.map(str::to_owned);
    let _ = cx.update_window(any, |_, window, cx| {
        let _ = ws.update(cx, |w, cx| w.run_command(cmd, name, window, cx));
    });
}

/// Whether the daemon has pin `name` in force, with nothing keeping its
/// app from running.
fn pinned_in_daemon(socket: &std::path::Path, name: &str) -> bool {
    let socket = socket.to_owned();
    let name = name.to_owned();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok()?;
        rt.block_on(async {
            let c = client::Client::connect(&socket, "smoke").await.ok()?;
            match c
                .call(api::Request::PinsList(api::PinsRequest::default()))
                .await
                .ok()?
            {
                api::Response::PinsList(l) => {
                    Some(l.pins.iter().any(|p| p.name == name && p.problem.is_none()))
                }
                _ => None,
            }
        })
    })
    .join()
    .ok()
    .flatten()
    .unwrap_or(false)
}

/// The pinned pane of the tab shown, if it has one.
fn pin_pane(w: &Workspace) -> Option<u32> {
    let tab = w.active_window()?.id;
    w.topology()?
        .panes
        .iter()
        .find(|p| p.window == tab && p.pin.as_deref() == Some("pincount"))
        .map(|p| p.id)
}

pub(super) async fn run(any: AnyWindowHandle, ws: &WeakEntity<Workspace>, cx: &mut AsyncApp) {
    let Some(config) = workspace_config::config_dir() else {
        fail("no configuration directory for the pinned app");
    };
    let dir = config.join("apps").join("pincount");
    if let Err(e) = std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::write(dir.join("app.toml"), MANIFEST))
        .and_then(|()| std::fs::write(dir.join("app.js"), APP_JS))
    {
        fail(&format!("could not install the app: {e}"));
    }
    let socket = read(any, ws, cx, |w, _| w.socket.clone())
        .unwrap_or_else(|| fail("no workspace for the pinned pane"));

    // Pinned from the palette: written to dreamer.yaml, and in force.
    command(any, ws, cx, Command::PinApp, Some("pincount"));
    let deadline = std::time::Instant::now() + TEN;
    while !pinned_in_daemon(&socket, "pincount") {
        if std::time::Instant::now() > deadline {
            fail("the pin from the palette never came into force");
        }
        cx.background_executor()
            .timer(Duration::from_millis(100))
            .await;
    }
    let written = std::fs::read_to_string(config.join("dreamer.yaml")).unwrap_or_default();
    if !written.contains("app: \"pincount\"") {
        fail(&format!("dreamer.yaml has no pin: {written}"));
    }
    println!(
        "smoke: pinned panes: \"Pin an app…\" wrote the pin to dreamer.yaml and it came into force"
    );

    // A new tab has the pin in the first state the window sees of it.
    let Some(before) = read(any, ws, cx, |w, _| w.active_window().map(|t| t.id)).flatten() else {
        fail("no tab shown");
    };
    command(any, ws, cx, Command::NewWindow, None);
    let first = std::rc::Rc::new(std::cell::Cell::new(None::<bool>));
    let seen = first.clone();
    wait_long(any, ws, cx, "a new tab", TEN, move |w, _| {
        let new = w.active_window().is_some_and(|t| t.id != before);
        if new && seen.get().is_none() {
            seen.set(Some(pin_pane(w).is_some()));
        }
        new
    })
    .await;
    if first.get() != Some(true) {
        fail("the new tab was first seen without its pinned pane");
    }
    wait_long(
        any,
        ws,
        cx,
        "the pinned app drawn natively",
        TEN,
        |w, cx| {
            let Some(p) = pin_pane(w) else {
                return false;
            };
            matches!(w.panes.get(&p), Some(PaneView::App { view, shows: Some(_), .. })
            if view.read(cx).drawn_tree().is_some_and(|t| t.root.find("said").is_some()))
        },
    )
    .await;
    let Some(pin) = read(any, ws, cx, |w, _| pin_pane(w)).flatten() else {
        fail("the pinned pane went away");
    };
    println!(
        "smoke: pinned panes: a new tab had the pinned app in its first state, drawn natively in pane %{pin}"
    );

    // The next-pane command never lands on it.
    for _ in 0..4 {
        command(any, ws, cx, Command::NextPane, None);
        cx.background_executor()
            .timer(Duration::from_millis(100))
            .await;
        if read(any, ws, cx, |w, _| w.focused).flatten() == Some(pin) {
            fail("the next-pane command focused the pinned pane");
        }
    }
    println!("smoke: pinned panes: the next-pane command went round without landing on it");

    // Hidden, then shown again, in this tab.
    command(any, ws, cx, Command::HidePin, Some("pincount"));
    wait_long(any, ws, cx, "the pinned pane hidden", TEN, |w, _| {
        pin_pane(w).is_none()
    })
    .await;
    command(any, ws, cx, Command::ShowPin, Some("pincount"));
    wait_long(any, ws, cx, "the pinned pane shown again", TEN, |w, _| {
        pin_pane(w).is_some()
    })
    .await;
    println!(
        "smoke: pinned panes: \"Hide pinned pane\" and \"Show pinned pane\" closed and brought it back"
    );
}
