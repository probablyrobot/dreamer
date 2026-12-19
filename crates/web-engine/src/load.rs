//! What a pane does about a page that uses a lot of processor time or
//! memory. A page somebody is looking at is never touched: its pane only
//! says so. A page nobody sees is frozen when it keeps a processor busy,
//! and unloaded when it holds a lot of memory or stays busy though frozen;
//! it runs, or loads, again when its pane is next shown.
//!
//! Nothing happens at once: a page must be over a limit for [`SUSTAINED`],
//! and hidden for a while, so a page finishing its work, or a tab left for
//! a moment, is left alone. A page that is `exempt` (an app's page, one
//! with a download running, one an agent is using) is only ever noted.

use std::time::{Duration, Instant};

/// Processor use, in percent of one core, from which a page is busy.
pub const BUSY: f64 = 80.0;
/// JavaScript memory, in bytes, from which a page is large.
pub const LARGE: u64 = 1 << 30;
/// How long a page must stay over a limit before anything is done.
pub const SUSTAINED: Duration = Duration::from_secs(30);
/// How long a page must be hidden before it is frozen.
pub const HIDDEN_BEFORE_FREEZE: Duration = Duration::from_secs(60);
/// How long a page must be hidden before it is unloaded for its memory.
pub const HIDDEN_BEFORE_UNLOAD: Duration = Duration::from_secs(300);

/// What a page uses now.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Usage {
    /// Its main thread's time on tasks, in percent of one core.
    pub cpu: f64,
    /// Its JavaScript memory in bytes, if the page said.
    pub memory: Option<u64>,
}

/// A page's use between two answers of `WebView::metrics`.
#[derive(Debug, Default)]
pub struct Meter {
    last: Option<(Instant, f64)>,
}

impl Meter {
    /// The page said at `now` that its main thread has spent `seconds` on
    /// tasks so far, and holds `memory`. `None` for the first answer, and
    /// when the page started over (a reload).
    pub fn read(&mut self, now: Instant, seconds: f64, memory: u64) -> Option<Usage> {
        let before = self.last.replace((now, seconds));
        let (then, spent) = before?;
        let passed = now.duration_since(then).as_secs_f64();
        if passed <= 0.0 || seconds < spent {
            return None;
        }
        Some(Usage {
            cpu: (seconds - spent) / passed * 100.0,
            memory: Some(memory),
        })
    }
}

/// Why a page was unloaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// It held a lot of memory.
    Memory,
    /// It kept a processor busy though it was frozen.
    Busy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Nothing,
    /// Say in the pane that the page is busy (true) or large (false).
    Note {
        busy: bool,
    },
    /// Freeze the page: its timers and animations stop.
    Freeze,
    /// Close the page; its pane loads it again when it is next shown.
    Unload(Why),
}

/// One page's use over time, for the rules above.
#[derive(Debug, Default)]
pub struct Load {
    busy_since: Option<Instant>,
    large_since: Option<Instant>,
    hidden_since: Option<Instant>,
    /// Said so already, for this stretch of being busy, or large.
    noted: (bool, bool),
    frozen: bool,
}

impl Load {
    /// The page uses `usage` at `now`; `shown`: its pane is on screen.
    pub fn sample(&mut self, usage: Usage, now: Instant, shown: bool, exempt: bool) -> Act {
        let busy = usage.cpu >= BUSY;
        let large = usage.memory.is_some_and(|m| m >= LARGE);
        if !busy {
            self.busy_since = None;
            self.noted.0 = false;
        } else if self.busy_since.is_none() {
            self.busy_since = Some(now);
        }
        if !large {
            self.large_since = None;
            self.noted.1 = false;
        } else if self.large_since.is_none() {
            self.large_since = Some(now);
        }
        let lasted =
            |since: Option<Instant>, d: Duration| since.is_some_and(|t| now.duration_since(t) >= d);
        let busy = lasted(self.busy_since, SUSTAINED);
        let large = lasted(self.large_since, SUSTAINED);
        if shown || exempt {
            if shown {
                self.hidden_since = None;
            }
            if busy && !std::mem::replace(&mut self.noted.0, true) {
                return Act::Note { busy: true };
            }
            if large && !std::mem::replace(&mut self.noted.1, true) {
                return Act::Note { busy: false };
            }
            return Act::Nothing;
        }
        let hidden = *self.hidden_since.get_or_insert(now);
        let hidden_for = now.duration_since(hidden);
        if large && hidden_for >= HIDDEN_BEFORE_UNLOAD {
            return Act::Unload(Why::Memory);
        }
        if busy && self.frozen {
            return Act::Unload(Why::Busy);
        }
        if busy && hidden_for >= HIDDEN_BEFORE_FREEZE {
            self.frozen = true;
            // Busy from here on means busy though frozen.
            self.busy_since = None;
            return Act::Freeze;
        }
        Act::Nothing
    }

    /// The page is frozen.
    pub fn frozen(&self) -> bool {
        self.frozen
    }

    /// The pane is shown again: true when the page was frozen and is to
    /// run again.
    pub fn shown(&mut self) -> bool {
        self.hidden_since = None;
        std::mem::take(&mut self.frozen)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(start: Instant, s: u64) -> Instant {
        start + Duration::from_secs(s)
    }
    const BUSY_NOW: Usage = Usage {
        cpu: 140.0,
        memory: Some(200 << 20),
    };
    const CALM: Usage = Usage {
        cpu: 2.0,
        memory: Some(200 << 20),
    };
    const LARGE_NOW: Usage = Usage {
        cpu: 1.0,
        memory: Some(3 << 30),
    };

    #[test]
    fn use_is_the_main_threads_time_between_two_answers() {
        let start = Instant::now();
        let mut m = Meter::default();
        assert_eq!(m.read(start, 10.0, 5), None, "nothing to compare with");
        let u = m.read(at(start, 5), 14.5, 7).expect("a second answer");
        assert!((u.cpu - 90.0).abs() < 1e-9, "{u:?}");
        assert_eq!(u.memory, Some(7));
        // The page was reloaded: its count started over.
        assert_eq!(m.read(at(start, 10), 0.2, 7), None);
        let u = m.read(at(start, 20), 0.2, 7).expect("answer");
        assert!(u.cpu.abs() < 1e-9);
    }

    #[test]
    fn a_page_on_screen_is_only_noted_and_once_for_each_stretch() {
        let start = Instant::now();
        let mut l = Load::default();
        let mut acts = Vec::new();
        for s in (0..600).step_by(5) {
            acts.push(l.sample(BUSY_NOW, at(start, s), true, false));
        }
        assert_eq!(acts.iter().filter(|a| **a != Act::Nothing).count(), 1);
        assert_eq!(acts[6], Act::Note { busy: true }, "after {SUSTAINED:?}");
        // Calm, then busy again: said again.
        assert_eq!(l.sample(CALM, at(start, 600), true, false), Act::Nothing);
        assert_eq!(
            l.sample(BUSY_NOW, at(start, 605), true, false),
            Act::Nothing
        );
        assert_eq!(
            l.sample(BUSY_NOW, at(start, 640), true, false),
            Act::Note { busy: true }
        );
        assert_eq!(
            l.sample(LARGE_NOW, at(start, 700), true, false),
            Act::Nothing
        );
        assert_eq!(
            l.sample(LARGE_NOW, at(start, 730), true, false),
            Act::Note { busy: false }
        );
    }

    #[test]
    fn a_hidden_busy_page_is_frozen_then_unloaded_if_it_stays_busy() {
        let start = Instant::now();
        let mut l = Load::default();
        // A short burst while hidden, and a tab left for a moment: nothing.
        for s in (0..25).step_by(5) {
            assert_eq!(l.sample(BUSY_NOW, at(start, s), false, false), Act::Nothing);
        }
        assert_eq!(l.sample(CALM, at(start, 25), false, false), Act::Nothing);
        let mut acts = Vec::new();
        for s in (30..200).step_by(5) {
            acts.push((s, l.sample(BUSY_NOW, at(start, s), false, false)));
        }
        let did: Vec<_> = acts.iter().filter(|(_, a)| *a != Act::Nothing).collect();
        assert_eq!(did[0], &(60, Act::Freeze), "{did:?}");
        assert!(l.frozen());
        assert_eq!(did[1], &(95, Act::Unload(Why::Busy)), "{did:?}");
        // Shown again: it runs again, and its time hidden starts over.
        assert!(l.shown());
        assert!(!l.frozen() && !l.shown());
    }

    #[test]
    fn a_frozen_page_that_calms_down_stays_frozen_and_loaded() {
        let start = Instant::now();
        let mut l = Load::default();
        for s in (0..65).step_by(5) {
            l.sample(BUSY_NOW, at(start, s), false, false);
        }
        assert!(l.frozen());
        for s in (65..2000).step_by(5) {
            assert_eq!(l.sample(CALM, at(start, s), false, false), Act::Nothing);
        }
    }

    #[test]
    fn a_hidden_large_page_is_unloaded_after_five_minutes_and_an_exempt_one_never() {
        let start = Instant::now();
        let mut l = Load::default();
        let mut first = None;
        for s in (0..400).step_by(5) {
            if l.sample(LARGE_NOW, at(start, s), false, false) == Act::Unload(Why::Memory) {
                first.get_or_insert(s);
            }
        }
        assert_eq!(first, Some(300));
        let mut l = Load::default();
        let mut acts = Vec::new();
        for s in (0..4000).step_by(5) {
            let usage = if s % 2 == 0 { LARGE_NOW } else { BUSY_NOW };
            acts.push(l.sample(usage, at(start, s), false, true));
        }
        assert!(
            acts.iter()
                .all(|a| matches!(a, Act::Nothing | Act::Note { .. })),
            "an exempt page is only noted"
        );
    }
}
