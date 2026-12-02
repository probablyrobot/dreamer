//! An agent's action waiting for the user, part of `dreamer
//! --smoke-clipboard` (on an isolated server): an agent connection at the
//! `elsewhere` level asks to close a tab it did not create; the window
//! shows the question; "Deny" refuses it and "Allow" closes the tab.

use std::time::Duration;

use gpui::{AnyWindowHandle, AppContext as _, AsyncApp, WeakEntity};

use super::super::Workspace;
use super::{fail, read, wait_long};
use crate::palette::Command;

const TEN: Duration = Duration::from_secs(10);

/// An agent's connection asks to close `window`, on its own thread: the
/// refusal's message, or `None` when it was closed.
fn ask_to_close(
    socket: std::path::PathBuf,
    window: u32,
) -> std::thread::JoinHandle<Result<Option<String>, String>> {
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        rt.block_on(async {
            let c = client::Client::connect(&socket, "smoke-agent")
                .await
                .map_err(|e| e.to_string())?;
            let level = api::ActLevel::Elsewhere as i32;
            c.call(api::Request::GrantsNarrow(api::Grant {
                methods: api::agent_methods(level),
                all_panes: true,
                level,
                ..api::Grant::default()
            }))
            .await
            .map_err(|e| format!("narrow: {e}"))?;
            match c
                .call(api::Request::ActionsSubmit(api::SubmitAction {
                    action: Some(api::Action {
                        kind: Some(api::action::Kind::KillWindow(api::KillWindow { window })),
                    }),
                    ..api::SubmitAction::default()
                }))
                .await
            {
                Ok(_) => Ok(None),
                Err(client::ClientError::Rpc(e)) => Ok(Some(e.message)),
                Err(e) => Err(e.to_string()),
            }
        })
    })
}

/// Wait until the window shows the question about `window`, and say
/// which answers the palette lists for it.
async fn asked(any: AnyWindowHandle, ws: &WeakEntity<Workspace>, cx: &mut AsyncApp, window: u32) {
    let want = format!("close window @{window}");
    wait_long(any, ws, cx, "the question in the tab strip", TEN, {
        let want = want.clone();
        move |_, _| {
            crate::approvals::waiting()
                .first()
                .is_some_and(|a| a.closing && crate::approvals::question(a).contains(&want))
        }
    })
    .await;
    let shown = crate::palette::Palette::new().shown();
    if !shown.contains(&Command::AllowApproval) || !shown.contains(&Command::DenyApproval) {
        fail("the palette does not list the answers while an approval waits");
    }
    if shown.contains(&Command::AlwaysApproval) {
        fail("the palette offers to remember an answer for closing, which always asks");
    }
}

fn answer(any: AnyWindowHandle, ws: &WeakEntity<Workspace>, cx: &mut AsyncApp, cmd: Command) {
    let _ = cx.update_window(any, |_, window, cx| {
        let _ = ws.update(cx, |w, cx| w.run_command(cmd, None, window, cx));
    });
}

async fn finished(
    cx: &mut AsyncApp,
    task: std::thread::JoinHandle<Result<Option<String>, String>>,
) -> Option<String> {
    let deadline = std::time::Instant::now() + TEN;
    while !task.is_finished() {
        if std::time::Instant::now() > deadline {
            fail("the agent's request never returned after the answer");
        }
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
    match task.join() {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => fail(&format!("the agent's connection failed: {e}")),
        Err(_) => fail("the agent's thread panicked"),
    }
}

pub(super) async fn run(any: AnyWindowHandle, ws: &WeakEntity<Workspace>, cx: &mut AsyncApp) {
    let socket = read(any, ws, cx, |w, _| w.socket.clone())
        .unwrap_or_else(|| fail("no workspace for the approvals"));
    // A tab of the user's, which the agent did not create.
    let Some(before) = read(any, ws, cx, |w, _| w.active_window().map(|t| t.id)).flatten() else {
        fail("no tab shown");
    };
    answer(any, ws, cx, Command::NewWindow);
    wait_long(any, ws, cx, "a new tab", TEN, move |w, _| {
        w.active_window().is_some_and(|t| t.id != before)
    })
    .await;
    let Some(tab) = read(any, ws, cx, |w, _| w.active_window().map(|t| t.id)).flatten() else {
        fail("no new tab");
    };
    let has_tab = move |w: &Workspace| {
        w.topology()
            .is_some_and(|t| t.windows.iter().any(|x| x.id == tab))
    };
    if !crate::palette::Palette::new()
        .shown()
        .iter()
        .all(|c| !matches!(c, Command::AllowApproval | Command::DenyApproval))
    {
        fail("the palette lists answers with nothing waiting");
    }

    // Denied: refused, and the tab stays.
    let task = ask_to_close(socket.clone(), tab);
    asked(any, ws, cx, tab).await;
    answer(any, ws, cx, Command::DenyApproval);
    match finished(cx, task).await {
        Some(why) if why.contains("did not approve") => {}
        other => fail(&format!("a denied close was not refused: {other:?}")),
    }
    if read(any, ws, cx, move |w, _| has_tab(w)) != Some(true) {
        fail("the tab closed although the close was denied");
    }
    wait_long(any, ws, cx, "the question gone", TEN, |_, _| {
        crate::approvals::waiting().is_empty()
    })
    .await;

    // Allowed: the tab closes.
    let task = ask_to_close(socket, tab);
    asked(any, ws, cx, tab).await;
    answer(any, ws, cx, Command::AllowApproval);
    if let Some(why) = finished(cx, task).await {
        fail(&format!("an allowed close was refused: {why}"));
    }
    wait_long(any, ws, cx, "the tab closed", TEN, move |w, _| !has_tab(w)).await;
    println!(
        "smoke: approvals: an agent's close of the user's tab was asked in the window, refused on Deny and done on Allow"
    );
}
