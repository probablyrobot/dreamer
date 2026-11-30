//! View panes in the desktop, part of `dreamer --smoke-clipboard` (which
//! builds the app host and runs on a private configuration): an app
//! instance with two views, each shown in a view pane beside the terminal
//! pane. Both are drawn natively; a key typed into one reaches the
//! instance, and the other view changes.

use std::path::Path;
use std::time::Duration;

use gpui::{AnyWindowHandle, AsyncApp, MouseButton, WeakEntity, point, px};
use view_tree::Kind;

use super::super::{PaneView, Workspace};
use super::clipboard::{dispatch, down, pause, press, up};
use super::{fail, read, tmux, wait_for, wait_long};

const MANIFEST: &str = r#"schema_version = 2
id = "smoke.counter"
version = "0.1.0"
title = "Counter"

[script]
source = "app.js"
"#;

/// A count in two views: the main one says it, `pad` has the button that
/// counts. Plain JavaScript, which runs as written (TypeScript would need
/// `dream app check` to build it first).
const APP_JS: &str = r#"import { app, ui } from "dreamer";

app({
  state: { n: 0 },
  view: (s) => ui.text({ key: "said", text: "main sees " + s.n }),
  views: {
    pad: (s) =>
      ui.button({ key: "add", label: "count " + s.n, onPress: (ctx) => ({ n: ctx.state.n + 1 }) }),
  },
});
"#;

/// A call to the daemon, on a thread of its own (the UI thread never
/// waits on I/O for long, and the smoke's is short).
fn call(socket: &Path, r: api::Request) -> Result<api::Response, String> {
    let socket = socket.to_owned();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        rt.block_on(async {
            let c = client::Client::connect(&socket, "smoke")
                .await
                .map_err(|e| e.to_string())?;
            c.call(r).await.map_err(|e| e.to_string())
        })
    })
    .join()
    .unwrap_or_else(|_| Err("the call's thread panicked".into()))
}

/// The text a view pane draws, by node: a text's text, a button's label.
fn drawn(w: &Workspace, cx: &gpui::App, pane: u32, key: &str) -> Option<String> {
    let PaneView::App {
        view,
        shows: Some(_),
        ..
    } = w.panes.get(&pane)?
    else {
        return None;
    };
    let tree = view.read(cx).drawn_tree()?;
    match &tree.root.find(key)?.kind {
        Kind::Text { text } => Some(text.clone()),
        Kind::Button { label } => Some(label.clone()),
        _ => None,
    }
}

pub(super) async fn run(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    daemon: &[String],
    cx: &mut AsyncApp,
) {
    let socket = read(any, ws, cx, |w, _| w.socket.clone())
        .unwrap_or_else(|| fail("no workspace for the view panes"));
    let dir = std::env::temp_dir().join(format!("dreamer-smoke-views-{}", std::process::id()));
    let manifest = dir.join("app.toml");
    if let Err(e) = std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::write(&manifest, MANIFEST))
        .and_then(|()| std::fs::write(dir.join("app.js"), APP_JS))
    {
        fail(&format!("could not write the app package: {e}"));
    }
    let termapp = std::env::current_exe()
        .ok()
        .and_then(|e| Some(e.parent()?.join("dreamer-termapp")))
        .filter(|p| p.exists())
        .unwrap_or_else(|| fail("no dreamer-termapp beside dreamer (build it first)"));
    let started = call(
        &socket,
        api::Request::AppsStart(api::StartApp {
            app_id: "smoke.counter".into(),
            grant: Some(api::Grant::default()),
            argv: vec![
                termapp.display().to_string(),
                "--instance".into(),
                manifest.display().to_string(),
            ],
            cwd: None,
        }),
    );
    let instance = match started {
        Ok(api::Response::AppsStart(s)) => s.instance,
        other => fail(&format!("could not start the instance: {other:?}")),
    };
    // Each view in a pane beside the terminal pane, in the window shown;
    // a view is opened once the instance has published it.
    let mut opened = Vec::new();
    for (view, beside) in [("main", 0), ("pad", 0)] {
        let open = || {
            call(
                &socket,
                api::Request::AppsOpenView(api::AppViewOpen {
                    instance: instance.clone(),
                    view: view.into(),
                    beside: Some(beside),
                    session: None,
                }),
            )
        };
        let mut tries = 0;
        let pane = loop {
            match open() {
                Ok(api::Response::AppsOpenView(o)) => break o.pane,
                other if tries > 100 => fail(&format!("could not open the view {view}: {other:?}")),
                _ => {}
            }
            tries += 1;
            pause(cx, 200).await;
        };
        opened.push(pane);
    }
    let (main, pad) = (opened[0], opened[1]);
    wait_long(
        any,
        ws,
        cx,
        "both views drawn natively in their panes",
        Duration::from_secs(20),
        move |w, cx| {
            drawn(w, cx, main, "said").as_deref() == Some("main sees 0")
                && drawn(w, cx, pad, "add").as_deref() == Some("count 0")
        },
    )
    .await;
    println!(
        "smoke: view panes: an instance's two views drawn natively in panes %{main} and %{pad}"
    );

    // A click focuses the pad's pane, and Enter presses its button: the
    // instance counts, and both views show it.
    let title = read(any, ws, cx, move |w, _| {
        let p = w.current.as_ref()?.panes.iter().find(|p| p.id == pad)?;
        let (origin, (cw, ch)) = (w.origin?, w.cell?);
        Some(point(
            origin.x + cw * p.left as f32 + px(8.0),
            origin.y + ch * p.top as f32 + px(6.0),
        ))
    })
    .flatten()
    .unwrap_or_else(|| fail("the pad's pane has no place on screen"));
    dispatch(
        any,
        cx,
        vec![
            down(title, MouseButton::Left, 1),
            up(title, MouseButton::Left, 1),
        ],
    );
    wait_for(
        any,
        ws,
        cx,
        "the pad's pane focused by a click",
        move |w, _| w.focused == Some(pad),
    )
    .await;
    pause(cx, 300).await;
    press(any, cx, &["enter"]);
    wait_for(any, ws, cx, "the count in both views", move |w, cx| {
        drawn(w, cx, pad, "add").as_deref() == Some("count 1")
            && drawn(w, cx, main, "said").as_deref() == Some("main sees 1")
    })
    .await;
    println!(
        "smoke: view panes: Enter typed into the pad's pane reached the instance, and the main view's pane changed (\"main sees 1\")"
    );

    // Stopping the instance: its view panes are drawn as their program
    // draws them (which says the instance is gone), and are closed.
    let _ = call(
        &socket,
        api::Request::AppsStop(api::AppInstanceRef {
            instance: instance.clone(),
        }),
    );
    wait_long(
        any,
        ws,
        cx,
        "the view panes drawn as terminals once their instance stopped",
        Duration::from_secs(10),
        move |w, _| {
            [main, pad]
                .iter()
                .all(|p| matches!(w.panes.get(p), Some(PaneView::Terminal(_))))
        },
    )
    .await;
    for p in [main, pad] {
        tmux(daemon, &["kill-pane", "-t", &format!("%{p}")]);
    }
    println!(
        "smoke: view panes: stopping the instance left them to their program, and they closed"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
