//! Harness notifications: what an agent tells the user (`docs/agents.md`,
//! "Notifications"). A harness's hook reports and the agent sessions feed
//! them; the newest are kept for whoever asks later, and each one is an
//! `agents.notification` event.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use crate::events::Events;

/// Notifications kept.
pub const KEPT: usize = 100;
/// The longest text kept, in bytes.
const MAX_TEXT: usize = 400;

/// What a notification is about.
pub mod kind {
    /// The harness said something to the user (a hook's notification).
    pub const NOTIFICATION: &str = "notification";
    /// The harness waits for permission.
    pub const PERMISSION: &str = "permission";
    /// A turn finished.
    pub const TURN_END: &str = "turn_end";
    /// The run ended.
    pub const ENDED: &str = "ended";
    /// The run stopped reporting before it ended.
    pub const STALE: &str = "stale";
}

/// The kind of notification a hook report is, if it tells the user
/// anything: a notification, a request for permission, a finished turn,
/// or the end of the session.
pub fn of_hook(event: &str, detail: Option<&str>) -> Option<&'static str> {
    Some(match event {
        "PermissionRequest" => kind::PERMISSION,
        "Notification" if detail == Some("permission_prompt") => kind::PERMISSION,
        "Notification" => kind::NOTIFICATION,
        "Stop" => kind::TURN_END,
        "SessionEnd" => kind::ENDED,
        _ => return None,
    })
}

/// Two reports of one thing arrive close together (a permission request
/// and its notification): within this long, the second joins the first.
const SAME_MS: u64 = 3000;
/// A turn ends once: a second report of it for the same session within
/// this long is the same end.
const SAME_TURN_MS: u64 = 30_000;

/// How a session ended, in words, from the reason its harness gave.
pub fn ended_text(reason: Option<&str>) -> &'static str {
    match reason {
        Some("clear") => "session cleared",
        Some("logout") => "logged out",
        Some("prompt_input_exit") => "closed by the user",
        _ => "ended",
    }
}

/// Kinds that wait for the user: gone once the session works again.
fn waits(kind: &str) -> bool {
    matches!(
        kind,
        kind::NOTIFICATION | kind::PERMISSION | kind::TURN_END | kind::STALE
    )
}

#[derive(Debug, Default)]
struct Inner {
    kept: VecDeque<api::AgentNotification>,
    next: u64,
}

/// The kept notifications, and where new ones are announced.
#[derive(Debug)]
pub struct Notifications {
    inner: Mutex<Inner>,
    events: Arc<Events>,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// What a notification says when its source gave no text.
fn default_text(kind: &str) -> &'static str {
    match kind {
        kind::PERMISSION => "waiting for permission",
        kind::TURN_END => "finished its turn",
        kind::ENDED => "ended",
        kind::STALE => "stopped reporting",
        _ => "has something to say",
    }
}

/// The harness, its pane, and what it said, on one line.
fn summary(harness: &str, pane: Option<u32>, text: &str) -> String {
    match pane {
        Some(p) => format!("{harness} %{p}: {text}"),
        None => format!("{harness}: {text}"),
    }
}

/// One line of at most [`MAX_TEXT`] bytes, with no control characters.
fn clean(text: &str) -> String {
    let mut out: String = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    while out.len() > MAX_TEXT {
        out.pop();
    }
    out
}

impl Notifications {
    pub fn new(events: Arc<Events>) -> Notifications {
        Notifications {
            inner: Mutex::new(Inner::default()),
            events,
        }
    }

    /// Record one, and announce it. Returns its id.
    pub fn push(
        &self,
        harness: &str,
        session: &str,
        pane: Option<u32>,
        kind: &str,
        text: Option<&str>,
    ) -> u64 {
        let text = text.map(clean).filter(|t| !t.is_empty());
        let Ok(mut i) = self.inner.lock() else {
            return 0;
        };
        // A turn's end reported again (a hook that fires twice): the one
        // kept already is it.
        if kind == kind::TURN_END
            && let Some(last) = i
                .kept
                .iter_mut()
                .rev()
                .find(|n| n.harness == harness && n.session == session)
            && last.kind == kind::TURN_END
            && now_ms().saturating_sub(last.time_unix_ms) < SAME_TURN_MS
        {
            last.pane = last.pane.or(pane);
            return last.id;
        }
        // The same thing said twice (one of the two without words of its
        // own, or both with the same): keep one, with the text.
        if let Some(last) = i.kept.back_mut()
            && last.harness == harness
            && last.session == session
            && last.kind == kind
            && now_ms().saturating_sub(last.time_unix_ms) < SAME_MS
            && (text.is_none()
                || last.text == default_text(kind)
                || text.as_deref() == Some(last.text.as_str()))
        {
            if let Some(t) = text {
                last.text = t;
            }
            last.pane = last.pane.or(pane);
            last.summary = summary(harness, last.pane, &last.text);
            return last.id;
        }
        i.next += 1;
        let text = text.unwrap_or_else(|| default_text(kind).to_owned());
        let n = api::AgentNotification {
            id: i.next,
            time_unix_ms: now_ms(),
            summary: summary(harness, pane, &text),
            harness: harness.to_owned(),
            session: session.to_owned(),
            pane,
            kind: kind.to_owned(),
            text,
        };
        if i.kept.len() == KEPT {
            i.kept.pop_front();
        }
        let id = n.id;
        i.kept.push_back(n);
        drop(i);
        self.events.notification(id, kind, pane);
        id
    }

    /// The harness says it waits for the user's input. After a finished
    /// turn that is the turn's own notification, with these words; with no
    /// turn's end kept for the session, it is a notification of its own.
    pub fn waiting(&self, harness: &str, session: &str, pane: Option<u32>, text: Option<&str>) {
        let said = text.map(clean).filter(|t| !t.is_empty());
        if let Ok(mut i) = self.inner.lock()
            && let Some(last) = i
                .kept
                .iter_mut()
                .rev()
                .find(|n| n.harness == harness && n.session == session)
            && last.kind == kind::TURN_END
        {
            if let Some(t) = said {
                last.text = t;
            }
            last.pane = last.pane.or(pane);
            last.summary = summary(harness, last.pane, &last.text);
            let (id, pane) = (last.id, last.pane);
            drop(i);
            // The same item, drawn again with its words.
            self.events.notification(id, kind::TURN_END, pane);
            return;
        }
        self.push(harness, session, pane, kind::NOTIFICATION, text);
    }

    /// The session is at work again: what it had waiting for the user is
    /// forgotten, so the list holds what still needs them.
    pub fn answered(&self, harness: &str, session: &str) {
        let Ok(mut i) = self.inner.lock() else {
            return;
        };
        let before = i.kept.len();
        i.kept
            .retain(|n| !(n.harness == harness && n.session == session && waits(&n.kind)));
        let gone = i.kept.len() != before;
        drop(i);
        if gone {
            self.events.notification(0, "cleared", None);
        }
    }

    /// `agents.notifications`: those kept after `after`, newest first.
    pub fn list(&self, after: Option<u64>) -> api::AgentNotificationList {
        let i = self.inner.lock();
        let (notifications, latest) = match &i {
            Ok(i) => (
                i.kept
                    .iter()
                    .rev()
                    .filter(|n| after.is_none_or(|a| n.id > a))
                    .cloned()
                    .collect(),
                i.next,
            ),
            Err(_) => (Vec::new(), 0),
        };
        api::AgentNotificationList {
            notifications,
            latest,
        }
    }

    /// `agents.clear_notifications`: forget those kept (up to `through`,
    /// or all). Announced, so lists drawn from them are drawn again.
    pub fn clear(&self, through: Option<u64>) {
        if let Ok(mut i) = self.inner.lock() {
            match through {
                Some(t) => i.kept.retain(|n| n.id > t),
                None => i.kept.clear(),
            }
        }
        self.events.notification(0, "cleared", None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_are_kept_and_listed_first() {
        let n = Notifications::new(Arc::new(Events::default()));
        for i in 0..KEPT + 5 {
            n.push(
                "claude",
                "s",
                Some(3),
                kind::NOTIFICATION,
                Some(&format!("n{i}")),
            );
        }
        let all = n.list(None);
        assert_eq!(all.notifications.len(), KEPT);
        assert_eq!(all.notifications[0].text, format!("n{}", KEPT + 4));
        assert_eq!(all.latest, (KEPT + 5) as u64);
        assert_eq!(n.list(Some(all.latest - 2)).notifications.len(), 2);
        // No text: the kind's own; long or multi-line text is one short line.
        n.push("pi", "s", None, kind::PERMISSION, None);
        n.push(
            "pi",
            "s",
            None,
            kind::NOTIFICATION,
            Some(&"a\nb ".repeat(400)),
        );
        let two = n.list(Some(all.latest));
        assert_eq!(two.notifications[1].text, "waiting for permission");
        assert!(two.notifications[0].text.len() <= MAX_TEXT);
        assert!(!two.notifications[0].text.contains('\n'));
        // A request for permission and its notification are one.
        let before = n.list(None).latest;
        n.push("claude", "p", Some(1), kind::PERMISSION, None);
        n.push("claude", "p", None, kind::PERMISSION, Some("May I run ls?"));
        let one = n.list(Some(before));
        assert_eq!(one.notifications.len(), 1);
        assert_eq!(one.notifications[0].text, "May I run ls?");
        assert_eq!(one.notifications[0].pane, Some(1));
        assert_eq!(one.notifications[0].summary, "claude %1: May I run ls?");
        n.clear(None);
        assert!(n.list(None).notifications.is_empty());
    }

    #[test]
    fn a_finished_turn_is_one_item_until_the_session_works_again() {
        let n = Notifications::new(Arc::new(Events::default()));
        // The hook fires twice, then the harness says it waits: one item.
        n.push("claude", "s", Some(0), kind::TURN_END, None);
        n.push("claude", "s", None, kind::TURN_END, None);
        n.waiting(
            "claude",
            "s",
            Some(0),
            Some("Claude is waiting for your input"),
        );
        let all = n.list(None);
        assert_eq!(all.notifications.len(), 1, "{all:?}");
        assert_eq!(all.notifications[0].kind, kind::TURN_END);
        assert_eq!(
            all.notifications[0].text,
            "Claude is waiting for your input"
        );
        assert_eq!(all.notifications[0].pane, Some(0));
        // Another session's is its own; waiting with no turn's end kept is
        // a notification.
        n.push("claude", "t", Some(1), kind::PERMISSION, Some("May I?"));
        n.waiting("claude", "u", Some(2), None);
        assert_eq!(n.list(None).notifications.len(), 3);
        // At work again: what waited for the user is gone, for that
        // session only; an ended run stays told.
        n.push(
            "claude",
            "s",
            Some(0),
            kind::ENDED,
            Some(ended_text(Some("other"))),
        );
        n.answered("claude", "s");
        let left = n.list(None);
        let kinds: Vec<(&str, &str)> = left
            .notifications
            .iter()
            .map(|x| (x.session.as_str(), x.kind.as_str()))
            .collect();
        assert_eq!(
            kinds,
            [
                ("s", kind::ENDED),
                ("u", kind::NOTIFICATION),
                ("t", kind::PERMISSION)
            ]
        );
        assert_eq!(left.notifications[0].text, "ended");
        assert_eq!(ended_text(Some("prompt_input_exit")), "closed by the user");
        assert_eq!(ended_text(None), "ended");
    }
}
