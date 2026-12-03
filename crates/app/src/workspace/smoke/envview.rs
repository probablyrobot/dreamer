//! The environment in the palette, part of `dreamer --smoke-clipboard`
//! (on a private configuration directory and an isolated server, with git
//! kept from the user's configuration): versioning is set up from the
//! palette's one entry; a change is listed and saved with a message; a
//! held script is approved from its list; and restoring the first save,
//! after seeing what it would change, puts the theme back live.

use std::time::Duration;

use gpui::{AnyWindowHandle, AppContext as _, AsyncApp, WeakEntity};

use super::super::Workspace;
use super::{fail, read, wait_long};
use crate::palette::{Command, ListEnter, Palette, Stage};

const TEN: Duration = Duration::from_secs(10);
const THEME: &str = "ayu-dark";

/// Open the palette, type `text`, and press Enter.
fn pick(any: AnyWindowHandle, ws: &WeakEntity<Workspace>, cx: &mut AsyncApp, text: &str) {
    let _ = cx.update_window(any, |_, window, cx| {
        let _ = ws.update(cx, |w, cx| {
            w.open_palette(window, cx);
            if let Some(p) = w.palette.as_mut() {
                text.chars().for_each(|c| p.type_char(c));
            }
            w.palette_enter(window, cx);
        });
    });
}

fn enter(any: AnyWindowHandle, ws: &WeakEntity<Workspace>, cx: &mut AsyncApp) {
    let _ = cx.update_window(any, |_, window, cx| {
        let _ = ws.update(cx, |w, cx| w.palette_enter(window, cx));
    });
}

/// The list the palette shows now, as drawn.
fn list(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
) -> Option<(String, Vec<String>, ListEnter)> {
    read(any, ws, cx, |w, _| {
        match w.palette.as_ref().map(|p| &p.stage) {
            Some(Stage::List(l)) => {
                let (title, rows) = l.drawn();
                Some((title, rows, l.enter.clone()))
            }
            _ => None,
        }
    })
    .flatten()
}

fn scheme() -> String {
    crate::live::with(|l| l.scheme.name.to_owned()).unwrap_or_default()
}

/// The daemon holds the script again, as after an arrival.
fn revoke(socket: std::path::PathBuf, name: &'static str) -> bool {
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok()?;
        rt.block_on(async {
            let c = client::Client::connect(&socket, "smoke").await.ok()?;
            c.call(api::Request::EnvRevoke(api::EnvRef {
                name: name.to_owned(),
            }))
            .await
            .ok()
        })
    })
    .join()
    .ok()
    .flatten()
    .is_some()
}

pub(super) async fn run(any: AnyWindowHandle, ws: &WeakEntity<Workspace>, cx: &mut AsyncApp) {
    let Some(config) = workspace_config::config_dir() else {
        fail("no configuration directory for the environment");
    };
    let socket = read(any, ws, cx, |w, _| w.socket.clone())
        .unwrap_or_else(|| fail("no workspace for the environment"));
    let shown = crate::envview::shown;
    let offered = |c: Command| Palette::new().shown().contains(&c);

    // Never set up: one entry, and nothing else of the environment.
    wait_long(any, ws, cx, "the environment's state", TEN, move |_, _| {
        shown().status.is_some_and(|s| !s.initialized)
    })
    .await;
    if !offered(Command::EnvSetup)
        || [
            Command::EnvSave,
            Command::EnvChanges,
            Command::EnvRestore,
            Command::EnvApprove,
        ]
        .into_iter()
        .any(offered)
    {
        fail("an environment never set up offers more than setting it up");
    }
    pick(any, ws, cx, "Set up environment versioning");
    wait_long(any, ws, cx, "the environment set up", TEN, move |_, _| {
        shown()
            .status
            .is_some_and(|s| s.initialized && s.head.is_some())
    })
    .await;
    if offered(Command::EnvSetup) || !offered(Command::EnvSave) || offered(Command::EnvApprove) {
        fail("a versioned environment with nothing held offers the wrong entries");
    }
    let before = scheme();
    if before == THEME {
        fail("the smoke's theme is in force before it was set");
    }

    // A theme and a declared script, written by hand: the theme applies
    // live, and the changes are listed by kind.
    let settings = std::fs::read_to_string(config.join("dreamer.yaml")).unwrap_or_default();
    let written = std::fs::create_dir_all(config.join("scripts"))
        .and_then(|()| std::fs::write(config.join("scripts/hello.luau"), "local a = 1\n"))
        .and_then(|()| {
            std::fs::write(
                config.join("startup.yaml"),
                "scripts:\n  - name: hello\n    file: scripts/hello.luau\n    methods: [daemon.version]\n",
            )
        })
        .and_then(|()| {
            std::fs::write(
                config.join("dreamer.yaml"),
                format!("{settings}terminal:\n  theme: {THEME}\n"),
            )
        });
    if let Err(e) = written {
        fail(&format!("could not write the change: {e}"));
    }
    wait_long(any, ws, cx, "the theme applied live", TEN, |_, _| {
        scheme() == THEME
    })
    .await;
    wait_long(any, ws, cx, "the changes known", TEN, move |_, _| {
        shown().status.is_some_and(|s| {
            ["dreamer.yaml", "startup.yaml"]
                .iter()
                .all(|p| s.changes.iter().any(|c| c.path == *p))
        })
    })
    .await;
    pick(any, ws, cx, "Environment changes");
    match list(any, ws, cx) {
        Some((_, rows, ListEnter::Close))
            if rows
                .iter()
                .any(|r| r.starts_with("settings") && r.ends_with("~ dreamer.yaml"))
                && rows
                    .iter()
                    .any(|r| r.starts_with("scripts") && r.ends_with("+ startup.yaml")) => {}
        other => fail(&format!("the change list is not the changes: {other:?}")),
    }
    enter(any, ws, cx);
    if read(any, ws, cx, |w, _| w.palette.is_some()) != Some(false) {
        fail("Enter on the change list did not close it");
    }

    // Saved from the palette, with a message.
    let _ = cx.update_window(any, |_, window, cx| {
        let _ = ws.update(cx, |w, cx| {
            w.run_command(
                Command::EnvSave,
                Some("A theme and a script".into()),
                window,
                cx,
            );
        });
    });
    wait_long(any, ws, cx, "the save", TEN, move |_, _| {
        let s = shown();
        s.saves
            .first()
            .is_some_and(|x| x.message == "A theme and a script")
            && s.status.is_some_and(|s| s.changes.is_empty())
            && matches!(&s.outcome, Some(Ok(said)) if said.starts_with("Saved "))
    })
    .await;
    println!(
        "smoke: environment: set up from the palette's one entry; a theme applied live; the changes listed by kind and saved with a message"
    );

    // A script held, as after an arrival: said quietly, listed with what
    // it asks for, and approved from the list.
    if !revoke(socket, "hello") {
        fail("the daemon did not hold the script");
    }
    wait_long(any, ws, cx, "the held script", TEN, move |_, _| {
        shown().held.len() == 1
    })
    .await;
    if !offered(Command::EnvApprove) {
        fail("the palette does not offer to approve what is held");
    }
    pick(any, ws, cx, "Approve what arrived");
    match list(any, ws, cx) {
        Some((_, rows, ListEnter::Approve))
            if rows.len() == 1
                && rows[0].starts_with("script hello:")
                && rows[0].contains("methods: daemon.version") => {}
        other => fail(&format!("the held list is not the held script: {other:?}")),
    }
    enter(any, ws, cx);
    wait_long(any, ws, cx, "the approval", TEN, move |_, _| {
        let s = shown();
        s.held.is_empty() && matches!(&s.outcome, Some(Ok(said)) if said == "Approved script hello")
    })
    .await;

    // Restoring the first save: what it would change is shown first, and
    // the theme goes back live.
    pick(any, ws, cx, "Restore environment");
    let Some((_, saves, ListEnter::Preview)) = list(any, ws, cx) else {
        fail("no list of saves to restore");
    };
    if saves.len() < 2 || !saves[0].contains("A theme and a script") {
        fail(&format!("the saves are not listed newest first: {saves:?}"));
    }
    let _ = cx.update_window(any, |_, _, cx| {
        let _ = ws.update(cx, |w, _| {
            if let Some(p) = w.palette.as_mut() {
                // Up from the first row wraps to the last: the oldest save.
                p.move_selection(false);
            }
        });
    });
    enter(any, ws, cx);
    // Enter before the daemon has said what would change does nothing.
    wait_long(any, ws, cx, "what the restore would change", TEN, |w, _| {
        matches!(
            w.palette.as_ref().map(|p| &p.stage),
            Some(Stage::List(l)) if matches!(l.enter, ListEnter::Restore(_))
                && l.drawn().1.iter().any(|r| r.ends_with("~ dreamer.yaml"))
        )
    })
    .await;
    if scheme() != THEME {
        fail("looking at what a restore would change changed the theme");
    }
    enter(any, ws, cx);
    wait_long(any, ws, cx, "the theme back after the restore", TEN, {
        let before = before.clone();
        move |_, _| scheme() == before
    })
    .await;
    wait_long(
        any,
        ws,
        cx,
        "the restore said",
        TEN,
        move |_, _| matches!(&shown().outcome, Some(Ok(said)) if said.starts_with("Restored ")),
    )
    .await;
    if config.join("startup.yaml").exists() {
        fail("the restore left a file the first save did not have");
    }
    println!(
        "smoke: environment: a held script approved from its list; a restore showed what it would change, then put the theme back live"
    );
}
