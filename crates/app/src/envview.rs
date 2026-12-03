//! The environment in the desktop: what the palette's environment
//! entries list and do, and a quiet word in the tab strip when something
//! waits for approval or a choice was just carried out. The daemon runs
//! git and keeps the record; this shows what it says and sends what the
//! user chose.
//!
//! One feed for the process, started by the first window on the local
//! daemon.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use gpui::{App, ParentElement, Styled, div};
use replica::env::{EnvFeed, Shown};

use crate::theme::{Theme, c};

static FEED: OnceLock<Option<Arc<EnvFeed>>> = OnceLock::new();

fn feed() -> Option<&'static Arc<EnvFeed>> {
    FEED.get().and_then(Option::as_ref)
}

/// Follow the daemon's environment, once.
pub(crate) fn start(socket: PathBuf, cx: &mut App) {
    let mut started = false;
    let feed = FEED.get_or_init(|| {
        started = true;
        EnvFeed::start(socket).ok().map(Arc::new)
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

/// What the daemon last said.
pub(crate) fn shown() -> Shown {
    feed().map(|f| f.shown()).unwrap_or_default()
}

/// The palette opened: ask again (a save made in a shell changes no
/// file), and a new choice starts.
pub(crate) fn opened() {
    if let Some(f) = feed() {
        f.forget();
        f.refresh();
    }
}

pub(crate) fn init() {
    if let Some(f) = feed() {
        f.init();
    }
}

pub(crate) fn save(message: &str) {
    if let Some(f) = feed() {
        f.save(message);
    }
}

pub(crate) fn preview(revision: &str) {
    if let Some(f) = feed() {
        f.preview(revision);
    }
}

pub(crate) fn restore(revision: &str) {
    if let Some(f) = feed() {
        f.restore(revision);
    }
}

/// Approve `name`, or with `None` everything held.
pub(crate) fn approve(name: Option<&str>) {
    if let Some(f) = feed() {
        f.approve(name.map(str::to_owned).into_iter().collect());
    }
}

/// A changed file as a row: "settings  ~ dreamer.yaml".
pub(crate) fn change_row(c: &api::EnvChange) -> String {
    let sign = match c.what.as_str() {
        "added" => '+',
        "removed" => '-',
        _ => '~',
    };
    format!("{:<12} {sign} {}", c.kind, c.path)
}

/// A held thing as a row, with what it asks for.
pub(crate) fn held_row(i: &api::EnvHeldItem) -> String {
    format!("{} {}: {}", i.kind, i.name, i.asks.join("; "))
}

/// A save as a row: "425d659  2026-12-03  Bigger text".
pub(crate) fn save_row(s: &api::EnvSaveInfo) -> String {
    format!(
        "{}  {}  {}{}",
        s.short,
        s.date.get(..10).unwrap_or(&s.date),
        s.message,
        if s.automatic { "  (automatic)" } else { "" }
    )
}

/// For the tab strip: how the last choice went, else how many things
/// wait for approval. Nothing for ordinary unsaved changes.
pub(crate) fn strip(t: &Theme) -> Option<gpui::Div> {
    let s = shown();
    let (text, color) = match (&s.outcome, s.held.len()) {
        (Some(Ok(said)), _) => (said.clone(), t.muted),
        (Some(Err(why)), _) => (shorten(why, 90), t.warning),
        (None, 0) => return None,
        (None, 1) => ("1 arrival waits for approval".to_owned(), t.muted),
        (None, n) => (format!("{n} arrivals wait for approval"), t.muted),
    };
    Some(
        div()
            .flex()
            .items_center()
            .px_2()
            .text_color(c(color))
            .child(text),
    )
}

/// The first line, cut to `max` characters.
fn shorten(s: &str, max: usize) -> String {
    let line = s.lines().next().unwrap_or_default();
    match line.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", &line[..at]),
        None => line.to_owned(),
    }
}
