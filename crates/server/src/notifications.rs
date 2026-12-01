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
}
