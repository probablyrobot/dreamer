//! What a pane does when its page's process ends or stops responding:
//! reload it, or leave it ended and say so. Chromium runs each page in a
//! process of its own, so a page that crashes takes nothing else with it,
//! and a reload starts a new process.
//!
//! The rules are made so that nothing can loop:
//!
//! - A page is reloaded without being asked at most [`RELOADS`] times in
//!   [`WINDOW`], after a delay that grows. A page that ends more often
//!   stays ended until the user reloads it.
//! - A page that ran out of memory gets one such reload: a second end of
//!   any kind in the window leaves it ended.
//! - A page nobody sees is never reloaded: it is when its pane is next
//!   shown, so a page that keeps ending costs nothing in the background.
//! - A page whose process could not start, or that the pane itself stopped,
//!   is not reloaded: the first would fail the same way, and the second was
//!   meant.
//!
//! A page that stopped responding is the user's to decide when they can
//! see it ([`Hung::Ask`]). One they cannot see is given one more wait and
//! is then stopped ([`Hung::Stop`]), since nobody is there to be asked and
//! a page spinning in the background costs a core.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// How far back ends count.
pub const WINDOW: Duration = Duration::from_secs(300);

/// Reloads without being asked, at most, within [`WINDOW`].
pub const RELOADS: usize = 2;

/// How long after its end a page is reloaded: the first time, then the
/// second.
pub const DELAYS: [Duration; RELOADS] = [Duration::from_secs(1), Duration::from_secs(5)];

/// Why a page's process ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// It crashed, or exited when it should not have.
    Crashed,
    /// It ran out of memory.
    OutOfMemory,
    /// Something ended it: the system, or a person.
    Killed,
    /// The pane stopped it (a page that stopped responding).
    Stopped,
    /// It never started.
    NotStarted,
}

impl Ended {
    /// What the pane says, as a sentence.
    pub fn says(self) -> &'static str {
        match self {
            Ended::Crashed => "The page crashed.",
            Ended::OutOfMemory => "The page ran out of memory.",
            Ended::Killed => "The page's process was ended.",
            Ended::Stopped => "The page was stopped: it was not responding.",
            Ended::NotStarted => "The page's process could not start.",
        }
    }
}

/// What to do about a page whose process ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    /// Reload it after this long, if it is still on screen then.
    Reload(Duration),
    /// Reload it when its pane is next on screen.
    WhenShown,
    /// Leave it ended, and say so, until the user reloads it.
    Stay,
}

/// What to do about a page that stopped responding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hung {
    /// Ask the user: wait, or stop the page.
    Ask,
    /// Wait once more, unasked.
    Wait,
    /// Stop the page.
    Stop,
}

/// One page's ends and waits, for the rules above.
#[derive(Debug, Default)]
pub struct Recovery {
    /// When the page's process ended, oldest first, within [`WINDOW`].
    ends: VecDeque<Instant>,
    /// It ran out of memory within the window.
    out_of_memory: bool,
    /// It was given a wait, unasked, since it last responded.
    waited: bool,
}

impl Recovery {
    /// The page's process ended at `now`; `shown`: its pane is on screen.
    pub fn ended(&mut self, why: Ended, now: Instant, shown: bool) -> Next {
        while self
            .ends
            .front()
            .is_some_and(|t| now.duration_since(*t) > WINDOW)
        {
            self.ends.pop_front();
        }
        if self.ends.is_empty() {
            self.out_of_memory = false;
        }
        let before = self.ends.len();
        self.ends.push_back(now);
        self.waited = false;
        let again = match why {
            Ended::Stopped | Ended::NotStarted => false,
            Ended::OutOfMemory => {
                let first = before == 0;
                self.out_of_memory = true;
                first
            }
            Ended::Crashed | Ended::Killed => before < RELOADS && !self.out_of_memory,
        };
        match (again, shown) {
            (false, _) => Next::Stay,
            (true, false) => Next::WhenShown,
            (true, true) => Next::Reload(DELAYS[before.min(RELOADS - 1)]),
        }
    }

    /// The page stopped responding (or still does not, after a wait);
    /// `shown`: its pane is on screen.
    pub fn hung(&mut self, shown: bool) -> Hung {
        if shown {
            return Hung::Ask;
        }
        if std::mem::replace(&mut self.waited, true) {
            Hung::Stop
        } else {
            Hung::Wait
        }
    }

    /// The page responds again.
    pub fn responsive(&mut self) {
        self.waited = false;
    }
}

/// How long a page may leave a question unanswered before it counts as
/// not responding, and how much longer it gets when told to wait.
pub const ANSWER_WITHIN: Duration = Duration::from_secs(15);
pub const WAIT_MORE: Duration = Duration::from_secs(30);

/// What the pane does at a beat of a page's pulse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Beat {
    /// Ask the page something small; tell [`Pulse::answered`] when it
    /// answers.
    Ask,
    /// A question is out, and not for too long yet.
    Waiting,
    /// The page has not answered for too long: it does not respond.
    Silent,
}

/// A page's pulse: a small question asked of it now and then, which a
/// page that runs answers at once. Chromium itself reports a page as not
/// responding only when input to it goes unanswered, so a page nobody
/// types at or clicks in would never be noticed.
#[derive(Debug, Default)]
pub struct Pulse {
    /// A question is out, and when it counts as unanswered.
    until: Option<Instant>,
}

impl Pulse {
    pub fn beat(&mut self, now: Instant) -> Beat {
        match self.until {
            None => {
                self.until = Some(now + ANSWER_WITHIN);
                Beat::Ask
            }
            Some(t) if now < t => Beat::Waiting,
            Some(_) => Beat::Silent,
        }
    }

    /// The page answered.
    pub fn answered(&mut self) {
        self.until = None;
    }

    /// Whether a question is out.
    pub fn asked(&self) -> bool {
        self.until.is_some()
    }

    /// The page gets [`WAIT_MORE`] from `now` to answer the question that
    /// is out.
    pub fn wait_more(&mut self, now: Instant) {
        if self.until.is_some() {
            self.until = Some(now + WAIT_MORE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn a_page_that_keeps_crashing_is_reloaded_twice_then_left_ended() {
        let start = Instant::now();
        let mut r = Recovery::default();
        assert_eq!(
            r.ended(Ended::Crashed, start, true),
            Next::Reload(DELAYS[0])
        );
        assert_eq!(
            r.ended(Ended::Crashed, start + secs(3), true),
            Next::Reload(DELAYS[1])
        );
        // However often it ends from here, nothing reloads it.
        for i in 0..50 {
            assert_eq!(
                r.ended(Ended::Crashed, start + secs(10 + i), true),
                Next::Stay
            );
        }
        // Long after its last end, it is a page that crashed once again.
        let later = start + secs(60) + WINDOW + secs(1);
        assert_eq!(
            r.ended(Ended::Crashed, later, true),
            Next::Reload(DELAYS[0])
        );
    }

    #[test]
    fn ends_spread_wider_than_the_window_never_add_up() {
        let start = Instant::now();
        let mut r = Recovery::default();
        for i in 0..20u32 {
            let at = start + (WINDOW + secs(1)) * i;
            assert_eq!(r.ended(Ended::Crashed, at, true), Next::Reload(DELAYS[0]));
        }
    }

    #[test]
    fn a_page_out_of_memory_gets_one_reload() {
        let start = Instant::now();
        let mut r = Recovery::default();
        assert_eq!(
            r.ended(Ended::OutOfMemory, start, true),
            Next::Reload(DELAYS[0])
        );
        // Its next end, of any kind, leaves it ended.
        assert_eq!(r.ended(Ended::Crashed, start + secs(20), true), Next::Stay);
        let mut r = Recovery::default();
        assert_eq!(
            r.ended(Ended::Crashed, start, true),
            Next::Reload(DELAYS[0])
        );
        assert_eq!(
            r.ended(Ended::OutOfMemory, start + secs(20), true),
            Next::Stay
        );
    }

    #[test]
    fn a_hidden_page_waits_for_its_pane_and_a_meant_end_stays() {
        let start = Instant::now();
        let mut r = Recovery::default();
        assert_eq!(r.ended(Ended::Crashed, start, false), Next::WhenShown);
        assert_eq!(
            r.ended(Ended::Killed, start + secs(1), false),
            Next::WhenShown
        );
        assert_eq!(r.ended(Ended::Killed, start + secs(2), false), Next::Stay);
        for why in [Ended::Stopped, Ended::NotStarted] {
            assert_eq!(Recovery::default().ended(why, start, true), Next::Stay);
        }
    }

    #[test]
    fn a_page_that_leaves_a_question_unanswered_is_silent_until_it_answers() {
        let start = Instant::now();
        let mut p = Pulse::default();
        assert_eq!(p.beat(start), Beat::Ask);
        assert_eq!(p.beat(start + secs(5)), Beat::Waiting);
        p.answered();
        assert_eq!(p.beat(start + secs(10)), Beat::Ask);
        assert_eq!(p.beat(start + secs(10) + ANSWER_WITHIN), Beat::Silent);
        // Told to wait: silent again only after that much longer.
        let told = start + secs(40);
        p.wait_more(told);
        assert_eq!(p.beat(told + secs(29)), Beat::Waiting);
        assert_eq!(p.beat(told + WAIT_MORE), Beat::Silent);
        p.answered();
        assert_eq!(p.beat(told + secs(60)), Beat::Ask);
    }

    #[test]
    fn a_hung_page_is_asked_about_when_seen_and_stopped_after_one_wait_when_not() {
        let mut r = Recovery::default();
        assert_eq!(r.hung(true), Hung::Ask);
        assert_eq!(r.hung(true), Hung::Ask);
        assert_eq!(r.hung(false), Hung::Wait);
        assert_eq!(r.hung(false), Hung::Stop);
        // It responded in between: the wait is its to have again.
        let mut r = Recovery::default();
        assert_eq!(r.hung(false), Hung::Wait);
        r.responsive();
        assert_eq!(r.hung(false), Hung::Wait);
    }
}
