//! An agent's action waiting for the user: shown in every window's tab
//! strip with its answers, and answered from there or the palette. The
//! daemon keeps the list and the time limit; this only shows and answers.
//!
//! One feed for the process, started by the first window on the local
//! daemon. A host's approvals are answered on that host.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use api::ApprovalDecision;
use gpui::{App, ParentElement, Styled, div};

use crate::theme::{Theme, c};
use crate::webcomp::strip_button;

static FEED: OnceLock<Option<Arc<replica::approvals::ApprovalsFeed>>> = OnceLock::new();

/// Follow the daemon's waiting approvals, once.
pub(crate) fn start(socket: PathBuf, cx: &mut App) {
    let mut started = false;
    let feed = FEED.get_or_init(|| {
        started = true;
        replica::approvals::ApprovalsFeed::start(socket)
            .ok()
            .map(Arc::new)
    });
    let (true, Some(feed)) = (started, feed.clone()) else {
        return;
    };
    cx.spawn(async move |cx| {
        while feed.wake.recv().await.is_ok() {
            cx.update(|cx| cx.refresh_windows());
        }
    })
    .detach();
}

/// What waits now, oldest first.
pub(crate) fn waiting() -> Vec<api::Approval> {
    FEED.get()
        .and_then(Option::as_ref)
        .map(|f| f.waiting())
        .unwrap_or_default()
}

/// Answer the oldest waiting approval. "Always here" for one that closes
/// something is a plain allow: closing always asks.
pub(crate) fn answer_first(decision: ApprovalDecision, cx: &mut App) {
    let Some(feed) = FEED.get().and_then(Option::as_ref) else {
        return;
    };
    if let Some(a) = feed.waiting().first() {
        let decision = match decision {
            ApprovalDecision::Pane if a.closing => ApprovalDecision::Once,
            d => d,
        };
        feed.answer(&a.id, decision);
        cx.refresh_windows();
    }
}

/// The question as the strip and the palette put it.
pub(crate) fn question(a: &api::Approval) -> String {
    let who = if a.requester.is_empty() {
        "An agent"
    } else {
        a.requester.as_str()
    };
    format!("{who} asks to {}", a.action)
}

/// The oldest waiting approval, for the tab strip, while one waits.
pub(crate) fn strip(t: &Theme) -> Option<gpui::Div> {
    let waiting = waiting();
    let first = waiting.first()?;
    let more = match waiting.len() - 1 {
        0 => String::new(),
        n => format!(" (+{n} more)"),
    };
    let row = div()
        .flex()
        .items_center()
        .gap_1()
        .px_2()
        .child(
            div()
                .text_color(c(t.warning))
                .child(format!("{}{more}", question(first))),
        )
        .child(strip_button("approval-allow", "Allow", t.accent, |cx| {
            answer_first(ApprovalDecision::Once, cx);
        }));
    // Closing always asks, so there is nothing to remember for it.
    let row = if first.closing {
        row
    } else {
        row.child(strip_button(
            "approval-always",
            "Always here",
            t.accent,
            |cx| answer_first(ApprovalDecision::Pane, cx),
        ))
    };
    Some(
        row.child(strip_button("approval-deny", "Deny", t.muted, |cx| {
            answer_first(ApprovalDecision::Deny, cx);
        })),
    )
}
