//! Renaming in place: the name of a session or a window, edited where it
//! is shown.
//!
//! It behaves as a name does in the Finder or a tab's title in Terminal:
//! the field opens on the name with all of it selected, so typing
//! replaces it and an arrow keeps it; Return (or a click elsewhere) keeps
//! the new name, and Escape the old one.

/// What is being named.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum What {
    Session(u32),
    Window(u32),
}

/// A name being edited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Rename {
    pub what: What,
    text: Vec<char>,
    /// Where typing goes: before the character at this index.
    cursor: usize,
    /// The whole name is selected: typing replaces it.
    all: bool,
    was: String,
}

/// The longest name kept.
const MAX: usize = 64;

impl Rename {
    /// Open on `name`, all of it selected.
    pub(crate) fn new(what: What, name: &str) -> Rename {
        let text: Vec<char> = name.chars().collect();
        Rename {
            what,
            cursor: text.len(),
            all: !text.is_empty(),
            text,
            was: name.to_owned(),
        }
    }

    /// The text before and after the cursor, and whether all of it is
    /// selected.
    pub(crate) fn shown(&self) -> (String, String, bool) {
        (
            self.text[..self.cursor].iter().collect(),
            self.text[self.cursor..].iter().collect(),
            self.all,
        )
    }

    /// A character tmux keeps in this kind of name: no control
    /// characters, and for a session neither `.` nor `:` (they address
    /// windows and panes).
    fn takes(&self, c: char) -> bool {
        !c.is_control() && !(matches!(self.what, What::Session(_)) && matches!(c, '.' | ':'))
    }

    /// Type text (a key, or a paste): it replaces a selection.
    pub(crate) fn insert(&mut self, text: &str) {
        if self.all && text.chars().any(|c| self.takes(c)) {
            self.text.clear();
            self.cursor = 0;
            self.all = false;
        }
        for c in text.chars() {
            if self.takes(c) && self.text.len() < MAX {
                self.text.insert(self.cursor, c);
                self.cursor += 1;
            }
        }
    }

    pub(crate) fn backspace(&mut self) {
        if std::mem::take(&mut self.all) {
            self.text.clear();
            self.cursor = 0;
        } else if self.cursor > 0 {
            self.cursor -= 1;
            self.text.remove(self.cursor);
        }
    }

    /// Delete forward.
    pub(crate) fn delete(&mut self) {
        if std::mem::take(&mut self.all) {
            self.text.clear();
            self.cursor = 0;
        } else if self.cursor < self.text.len() {
            self.text.remove(self.cursor);
        }
    }

    /// Left: one character back, or to the start of a selection.
    pub(crate) fn left(&mut self, to_start: bool) {
        self.cursor = if std::mem::take(&mut self.all) || to_start {
            0
        } else {
            self.cursor.saturating_sub(1)
        };
    }

    /// Right: one character on, or to the end of a selection.
    pub(crate) fn right(&mut self, to_end: bool) {
        self.cursor = if std::mem::take(&mut self.all) || to_end {
            self.text.len()
        } else {
            (self.cursor + 1).min(self.text.len())
        };
    }

    pub(crate) fn select_all(&mut self) {
        self.all = !self.text.is_empty();
        self.cursor = self.text.len();
    }

    /// The name to keep: `None` when it is empty or the one it had, so
    /// nothing is asked of tmux.
    pub(crate) fn name(&self) -> Option<String> {
        let name: String = self.text.iter().collect();
        let name = name.trim();
        (!name.is_empty() && name != self.was).then(|| name.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_replaces_the_selected_name_and_an_arrow_keeps_it() {
        let mut r = Rename::new(What::Window(1), "logs");
        assert_eq!(r.shown(), ("logs".into(), String::new(), true));
        r.insert("b");
        r.insert("uild");
        assert_eq!(r.shown(), ("build".into(), String::new(), false));
        assert_eq!(r.name().as_deref(), Some("build"));

        let mut r = Rename::new(What::Window(1), "logs");
        r.left(false);
        assert_eq!(r.shown(), (String::new(), "logs".into(), false));
        r.insert("old ");
        assert_eq!(r.name().as_deref(), Some("old logs"));
        r.right(true);
        r.backspace();
        r.left(false);
        r.delete();
        assert_eq!(r.name().as_deref(), Some("old lo"));
        r.select_all();
        r.backspace();
        assert_eq!(r.name(), None);
    }

    #[test]
    fn a_name_unchanged_or_empty_asks_nothing_and_a_session_takes_no_dot_or_colon() {
        let mut r = Rename::new(What::Session(0), "quark");
        assert_eq!(r.name(), None);
        r.right(false);
        r.insert(".x:y\n");
        assert_eq!(r.name().as_deref(), Some("quarkxy"));
        // Only what a session cannot hold: the selection stays.
        let mut r = Rename::new(What::Session(0), "quark");
        r.insert(":");
        assert_eq!(r.shown(), ("quark".into(), String::new(), true));
        // A window's name may hold both.
        let mut r = Rename::new(What::Window(0), "a");
        r.insert("v1.2: x");
        assert_eq!(r.name().as_deref(), Some("v1.2: x"));
        let mut r = Rename::new(What::Window(0), "a");
        r.insert(&"x".repeat(200));
        assert_eq!(r.name().map(|n| n.len()), Some(MAX));
    }
}
