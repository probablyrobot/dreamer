//! The user's tmux prefix in Dreamer. Keys reach panes as bytes, so tmux's
//! own key tables never see them; this layer watches for the prefix the
//! tmux server has (`prefix`, `prefix2`) and handles the key after it:
//! `[` enters Dreamer's copy mode, `]` pastes tmux's newest buffer, `=`
//! chooses a buffer to paste, and any other key goes to tmux, which runs
//! the user's binding for it.
//!
//! While the next key is awaited the pane shows a small `prefix` label,
//! and half a second later what that key can do ([`label`]): the
//! everyday keys of the server's own prefix table, so a key the user
//! bound shows as the user's key. A fast typist never sees it.
//!
//! The options are read from tmux (never changed): when the window's tmux
//! buffers connection starts, when a window becomes active, and after each
//! prefix key. Each tmux server has its own: the local daemon's, and each
//! host's, so a host's window follows the host's prefix and bindings.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use replica::Via;

use replica::copy_mode::Table;
use replica::keys::Key;
use terminal_ghostty::core::{Colors, Rgb};

/// How often a tmux server whose key options could not be read is asked
/// again while keys are typed at it.
const RETRY: Duration = Duration::from_secs(2);

/// One tmux server's key options as last read, and when they were last
/// asked for.
#[derive(Default)]
struct Read {
    options: Option<api::KeyOptions>,
    asked: Option<Instant>,
}

/// Each tmux server's key options; none until read, and the layer is off
/// for that server until then.
static OPTIONS: LazyLock<Mutex<HashMap<Via, Read>>> = LazyLock::new(Mutex::default);

/// Read the key options of the tmux reached `via` again, off the UI
/// thread. A host that cannot be asked (not connected, or a daemon with
/// no such method) keeps what was read of it before.
pub(crate) fn refresh(cx: &gpui::App, via: &Via) {
    if crate::TMUX_BUFFERS.get().is_none() {
        return;
    }
    if let Ok(mut all) = OPTIONS.lock() {
        all.entry(via.clone()).or_default().asked = Some(Instant::now());
    }
    let via = via.clone();
    cx.background_executor()
        .spawn(async move {
            if let Some(b) = crate::TMUX_BUFFERS.get()
                && let Some(o) = b.key_options(&via).await
                && let Ok(mut all) = OPTIONS.lock()
            {
                all.entry(via).or_default().options = Some(o);
            }
        })
        .detach();
}

/// Read them if they were never read: a host's window opens before the
/// host is connected, and its prefix is known only after.
pub(crate) fn ensure(cx: &gpui::App, via: &Via) {
    let due = OPTIONS.lock().is_ok_and(|all| {
        all.get(via)
            .is_none_or(|r| r.options.is_none() && r.asked.is_none_or(|at| at.elapsed() >= RETRY))
    });
    if due {
        refresh(cx, via);
    }
}

fn with<T>(via: &Via, f: impl FnOnce(&api::KeyOptions) -> T) -> Option<T> {
    OPTIONS.lock().ok()?.get(via)?.options.as_ref().map(f)
}

/// Whether `key` is the `prefix` or `prefix2` of the tmux reached `via`.
pub(crate) fn is_prefix(via: &Via, key: &Key) -> bool {
    with(via, |o| {
        [&o.prefix, &o.prefix2]
            .into_iter()
            .filter_map(|name| replica::keys::parse(name))
            .any(|p| p == *key)
    })
    .unwrap_or(false)
}

/// Whether the binding of `key` after the prefix asks a question first,
/// as last read from tmux.
pub(crate) fn asks(via: &Via, key: &Key) -> bool {
    with(via, |o| {
        o.asking
            .iter()
            .filter_map(|name| replica::keys::parse(name))
            .any(|k| k == *key)
    })
    .unwrap_or(false)
}

/// How long the next key is awaited before the label says what it can
/// do.
pub(crate) const HINT_AFTER: Duration = Duration::from_millis(500);

/// When the prefix was last pressed. One pane at a time awaits its next
/// key (the pane with the keys), so one time serves every pane.
static PRESSED: Mutex<Option<Instant>> = Mutex::new(None);

/// The prefix was pressed in this view: its label is plain until the
/// pause has passed, and the view is drawn again then.
pub(crate) fn pressed<V: 'static>(cx: &mut gpui::Context<V>) {
    if let Ok(mut at) = PRESSED.lock() {
        *at = Some(Instant::now());
    }
    cx.spawn(async move |this, cx| {
        cx.background_executor().timer(HINT_AFTER).await;
        let _ = this.update(cx, |_, cx| cx.notify());
    })
    .detach();
}

/// What a pane that awaits the key after the prefix shows: `prefix`, and
/// once the pause has passed what the next key can do on the tmux reached
/// `via` (see [`hint`]), unless `window.prefix_hint` is off.
pub(crate) fn label(via: &Via) -> String {
    let waited = PRESSED
        .lock()
        .ok()
        .and_then(|at| *at)
        .is_some_and(|at| at.elapsed() >= HINT_AFTER);
    let on = crate::live::with(|l| l.prefix_hint).unwrap_or(true);
    let keys = (waited && on)
        .then(|| with(via, hint))
        .flatten()
        .unwrap_or_default();
    if keys.is_empty() {
        "prefix".to_owned()
    } else {
        format!("prefix  {}", keys.join("  \u{b7}  "))
    }
}

/// What the key after the prefix can do, in plain words, the everyday
/// keys first: `← → ↑ ↓ move`, `z zoom`, `c new tab`, `% " split`,
/// `x close`, `, rename`, `[ copy mode`. Each key is the one the server's
/// prefix table has for it, so a key the user bound shows as the user's
/// (the first, of several), and what the user unbound is left out.
pub(crate) fn hint(o: &api::KeyOptions) -> Vec<String> {
    // The key bound to an action, as a person reads it.
    let key = |action: &str| {
        o.everyday
            .iter()
            .filter(|k| k.action == action)
            // A key the layer cannot be given never reaches the binding.
            .find(|k| replica::keys::parse(&k.key).is_some())
            .map(|k| match k.key.as_str() {
                "Left" => "\u{2190}".to_owned(),
                "Right" => "\u{2192}".to_owned(),
                "Up" => "\u{2191}".to_owned(),
                "Down" => "\u{2193}".to_owned(),
                name => name.to_owned(),
            })
    };
    [
        (
            &["pane-left", "pane-right", "pane-up", "pane-down"][..],
            "move",
        ),
        (&["zoom"], "zoom"),
        (&["new-window"], "new tab"),
        (&["split-right", "split-down"], "split"),
        (&["close-pane"], "close"),
        (&["rename-window"], "rename"),
        (&["copy-mode"], "copy mode"),
    ]
    .into_iter()
    .filter_map(|(actions, words)| {
        let keys: Vec<String> = actions.iter().filter_map(|a| key(a)).collect();
        (!keys.is_empty()).then(|| format!("{} {words}", keys.join(" ")))
    })
    .collect()
}

/// The copy-mode key table tmux's `mode-keys` names.
pub(crate) fn table(via: &Via) -> Table {
    with(via, |o| Table::for_mode_keys(&o.mode_keys)).unwrap_or(Table::Emacs)
}

/// tmux's `mode-style` foreground and background, resolved against the
/// pane's colors; `None` where the style leaves the color to the
/// terminal.
pub(crate) fn mode_colors(via: &Via, colors: &Colors) -> (Option<Rgb>, Option<Rgb>) {
    with(via, |o| style_colors(&o.mode_style, colors)).unwrap_or((None, None))
}

/// The `fg=` and `bg=` of a tmux style.
pub(crate) fn style_colors(style: &str, colors: &Colors) -> (Option<Rgb>, Option<Rgb>) {
    let mut fg = None;
    let mut bg = None;
    for part in style.split([',', ' ']) {
        if let Some(v) = part.strip_prefix("fg=") {
            fg = color(v, colors);
        } else if let Some(v) = part.strip_prefix("bg=") {
            bg = color(v, colors);
        }
    }
    (fg, bg)
}

/// A tmux color: `#rrggbb`, `colourN`, a name (`red`, `brightred`, or
/// tmux 3.8's `themered`, which follows the terminal's palette).
fn color(v: &str, colors: &Colors) -> Option<Rgb> {
    if let Some(hex) = v.strip_prefix('#')
        && hex.len() == 6
        && let Ok(n) = u32::from_str_radix(hex, 16)
    {
        return Some(Rgb {
            r: (n >> 16) as u8,
            g: (n >> 8) as u8,
            b: n as u8,
        });
    }
    if let Some(n) = v
        .strip_prefix("colour")
        .or_else(|| v.strip_prefix("color"))
        .and_then(|n| n.parse::<u8>().ok())
    {
        return Some(colors.palette[usize::from(n)]);
    }
    let name = v.strip_prefix("theme").unwrap_or(v);
    let (bright, name) = match name.strip_prefix("bright") {
        Some(n) => (8, n),
        None => (0, name),
    };
    let base = [
        "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white",
    ]
    .iter()
    .position(|n| *n == name)?;
    Some(colors.palette[base + bright])
}

/// The buffer chooser (prefix `=`): tmux's buffers, newest first.
#[derive(Debug, Clone, Default)]
pub(crate) struct Chooser {
    pub buffers: Vec<api::TmuxBufferInfo>,
    pub at: usize,
}

/// What a key does in the chooser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Choice {
    Stay,
    Close,
    /// Paste the buffer with this name.
    Paste(String),
}

impl Chooser {
    pub(crate) fn key(&mut self, k: &Key) -> Choice {
        use replica::keys::Code;
        let n = self.buffers.len();
        match (k.code, k.ctrl, k.alt) {
            (Code::Up | Code::Char('k'), false, false) | (Code::Char('p'), true, false) => {
                self.at = self.at.saturating_sub(1);
            }
            (Code::Down | Code::Char('j'), false, false) | (Code::Char('n'), true, false) => {
                self.at = (self.at + 1).min(n.saturating_sub(1));
            }
            (Code::Enter, false, false) => {
                return self
                    .buffers
                    .get(self.at)
                    .map_or(Choice::Close, |b| Choice::Paste(b.name.clone()));
            }
            (Code::Escape | Code::Char('q'), false, false)
            | (Code::Char('c' | 'g'), true, false) => {
                return Choice::Close;
            }
            _ => {}
        }
        Choice::Stay
    }
}

/// tmux's question for a prefix binding (`command-prompt`,
/// `confirm-before`), asked in the pane in tmux's place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ask {
    /// The key after the prefix, as tmux names it.
    pub key: String,
    pub kind: AskKind,
    pub label: String,
    pub text: String,
    /// The question is on its way from the daemon: keys pressed
    /// meanwhile, answered in order once it is here.
    pub waiting: Option<Vec<Key>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AskKind {
    /// A line of text.
    Text,
    /// One key press.
    Key,
    /// `y` runs the binding; any other key does not.
    Confirm,
}

/// What a key does in a question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Answer {
    Stay,
    Close,
    /// Answer with this: the text, a tmux key name, or `y`.
    Send(String),
}

impl Ask {
    pub(crate) fn new(key: String, q: &api::PrefixPrompt) -> Ask {
        Ask {
            key,
            kind: match q.kind.as_str() {
                "key" => AskKind::Key,
                "confirm" => AskKind::Confirm,
                _ => AskKind::Text,
            },
            label: q.label.clone(),
            text: q.initial.clone(),
            waiting: None,
        }
    }

    /// A question known to be coming for `key` (see [`asks`]): keys
    /// pressed before it arrives are kept for it.
    pub(crate) fn coming(key: String) -> Ask {
        Ask {
            key,
            kind: AskKind::Text,
            label: String::new(),
            text: String::new(),
            waiting: Some(Vec::new()),
        }
    }

    /// The question arrived: take it, and answer it with the keys pressed
    /// meanwhile. `Send` when they already finished it.
    pub(crate) fn arrived(&mut self, q: &api::PrefixPrompt) -> Answer {
        let kept = self.waiting.take().unwrap_or_default();
        *self = Ask::new(std::mem::take(&mut self.key), q);
        for k in kept {
            match self.key(&k) {
                Answer::Stay => {}
                done => return done,
            }
        }
        Answer::Stay
    }

    /// The line drawn: the label, and what was typed so far.
    pub(crate) fn shown(&self) -> String {
        if self.waiting.is_some() {
            return "\u{2026}".into();
        }
        match self.kind {
            AskKind::Text => format!("{}{}\u{2588}", self.label, self.text),
            AskKind::Key | AskKind::Confirm => self.label.clone(),
        }
    }

    pub(crate) fn key(&mut self, k: &Key) -> Answer {
        use replica::keys::Code;
        let cancel = matches!(
            (k.code, k.ctrl, k.alt),
            (Code::Escape, false, false) | (Code::Char('c' | 'g'), true, false)
        );
        if let Some(kept) = self.waiting.as_mut() {
            if cancel {
                return Answer::Close;
            }
            kept.push(*k);
            return Answer::Stay;
        }
        match self.kind {
            _ if cancel => Answer::Close,
            AskKind::Confirm => match k.text() {
                Some('y' | 'Y') => Answer::Send("y".into()),
                _ => Answer::Close,
            },
            AskKind::Key => Answer::Send(k.tmux_name()),
            AskKind::Text => match (k.code, k.ctrl, k.alt) {
                (Code::Enter, false, false) => Answer::Send(self.text.clone()),
                (Code::Backspace, false, false) => {
                    self.text.pop();
                    Answer::Stay
                }
                (Code::Char('u'), true, false) => {
                    self.text.clear();
                    Answer::Stay
                }
                (Code::Char('w'), true, false) => {
                    let kept = self.text.trim_end();
                    let cut = kept.rfind(' ').map_or(0, |i| i + 1);
                    self.text.truncate(cut);
                    Answer::Stay
                }
                _ => {
                    if let Some(c) = k.text() {
                        self.text.push(c);
                    }
                    Answer::Stay
                }
            },
        }
    }
}

/// tmux's words about a binding, as one line for a notice.
pub(crate) fn said(message: &str) -> String {
    let line = message
        .lines()
        .filter(|l| !l.trim().is_empty())
        .collect::<Vec<_>>()
        .join("  \u{b7}  ");
    match line.char_indices().nth(240) {
        Some((i, _)) => format!("{}\u{2026}", &line[..i]),
        None => line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use replica::keys::parse;

    #[test]
    fn a_question_takes_text_one_key_or_yes() {
        let key = |n: &str| parse(n).expect("key");
        let ask = |kind: &str, initial: &str| {
            Ask::new(
                ",".into(),
                &api::PrefixPrompt {
                    kind: kind.into(),
                    label: "(rename-window) ".into(),
                    initial: initial.into(),
                },
            )
        };
        // Text: starts from the binding's own, edited, sent with Enter.
        let mut a = ask("text", "old name");
        assert_eq!(a.shown(), "(rename-window) old name\u{2588}");
        assert_eq!(a.key(&key("C-w")), Answer::Stay);
        assert_eq!(a.text, "old ");
        a.key(&key("C-u"));
        for k in ["l", "o", "g", "x", "BSpace", "Space", "2"] {
            assert_eq!(a.key(&key(k)), Answer::Stay);
        }
        assert_eq!(a.key(&key("Enter")), Answer::Send("log 2".into()));
        assert_eq!(a.key(&key("Escape")), Answer::Close);
        assert_eq!(a.key(&key("C-c")), Answer::Close);
        // One key: its tmux name.
        assert_eq!(ask("key", "").key(&key("C-o")), Answer::Send("C-o".into()));
        assert_eq!(ask("key", "").key(&key("Escape")), Answer::Close);
        // Confirm: only y.
        assert_eq!(ask("confirm", "").key(&key("y")), Answer::Send("y".into()));
        assert_eq!(ask("confirm", "").key(&key("n")), Answer::Close);
        assert_eq!(ask("confirm", "").key(&key("Enter")), Answer::Close);
        assert_eq!(ask("confirm", "").shown(), "(rename-window) ");
        // Keys pressed before the question arrived answer it, in order.
        let q = api::PrefixPrompt {
            kind: "text".into(),
            label: "(rename-window) ".into(),
            initial: "old".into(),
        };
        let mut early = Ask::coming(",".into());
        assert_eq!(early.shown(), "\u{2026}");
        for k in ["C-u", "n", "e", "w"] {
            assert_eq!(early.key(&key(k)), Answer::Stay);
        }
        assert_eq!(early.arrived(&q), Answer::Stay);
        assert_eq!((early.key.as_str(), early.text.as_str()), (",", "new"));
        let mut done = Ask::coming(",".into());
        for k in ["!", "Enter", "x"] {
            done.key(&key(k));
        }
        assert_eq!(done.arrived(&q), Answer::Send("old!".into()));
        assert_eq!(Ask::coming(",".into()).key(&key("Escape")), Answer::Close);
        // tmux's words fit a notice.
        assert_eq!(said("0: sh\n\n1: logs\n"), "0: sh  \u{b7}  1: logs");
        assert_eq!(said(&"x".repeat(400)).chars().count(), 241);
    }

    #[test]
    fn the_hint_lists_the_servers_own_keys_for_the_everyday_commands() {
        let options = |keys: &[(&str, &str)]| api::KeyOptions {
            everyday: keys
                .iter()
                .map(|(key, action)| api::EverydayKey {
                    key: (*key).into(),
                    action: (*action).into(),
                })
                .collect(),
            ..api::KeyOptions::default()
        };
        // tmux's default table, in the order tmux lists it.
        let defaults = [
            ("\"", "split-down"),
            ("%", "split-right"),
            (",", "rename-window"),
            ("[", "copy-mode"),
            ("c", "new-window"),
            ("x", "close-pane"),
            ("z", "zoom"),
            ("Up", "pane-up"),
            ("Down", "pane-down"),
            ("Left", "pane-left"),
            ("Right", "pane-right"),
        ];
        assert_eq!(
            hint(&options(&defaults)),
            [
                "\u{2190} \u{2192} \u{2191} \u{2193} move",
                "z zoom",
                "c new tab",
                "% \" split",
                "x close",
                ", rename",
                "[ copy mode",
            ]
        );
        // A user's table: `|` and `-` split, `h j k l` move beside the
        // arrows, `C-o` makes a tab, and zoom and rename are unbound.
        let users = [
            ("-", "split-down"),
            ("[", "copy-mode"),
            ("h", "pane-left"),
            ("j", "pane-down"),
            ("k", "pane-up"),
            ("l", "pane-right"),
            ("x", "close-pane"),
            ("|", "split-right"),
            ("C-o", "new-window"),
            ("Up", "pane-up"),
            ("Down", "pane-down"),
            ("Left", "pane-left"),
            ("Right", "pane-right"),
        ];
        assert_eq!(
            hint(&options(&users)),
            [
                "h l k j move",
                "C-o new tab",
                "| - split",
                "x close",
                "[ copy mode",
            ]
        );
        // One direction left bound still shows; a key this layer cannot
        // be given is passed over for the next one tmux has.
        assert_eq!(
            hint(&options(&[
                ("MouseDown1Pane", "zoom"),
                ("Z", "zoom"),
                ("Left", "pane-left")
            ])),
            ["\u{2190} move", "Z zoom"]
        );
        // A server with none of them, or a daemon that does not list
        // them: nothing to add to the label.
        assert!(hint(&api::KeyOptions::default()).is_empty());
    }

    #[test]
    fn mode_style_colors_resolve_against_the_pane_palette() {
        let mut colors = Colors::default();
        colors.palette[3] = Rgb { r: 1, g: 2, b: 3 };
        colors.palette[9] = Rgb { r: 9, g: 9, b: 9 };
        colors.palette[200] = Rgb { r: 200, g: 0, b: 0 };
        assert_eq!(
            style_colors("noattr,bg=themeyellow,fg=themeblack", &colors),
            (Some(colors.palette[0]), Some(colors.palette[3]))
        );
        assert_eq!(
            style_colors("fg=brightred bg=#102030", &colors),
            (
                Some(colors.palette[9]),
                Some(Rgb {
                    r: 0x10,
                    g: 0x20,
                    b: 0x30
                })
            )
        );
        assert_eq!(
            style_colors("bg=colour200,fg=default", &colors),
            (None, Some(colors.palette[200]))
        );
    }

    #[test]
    fn the_chooser_moves_and_picks_a_buffer_by_name() {
        let b = |name: &str| api::TmuxBufferInfo {
            name: name.into(),
            ..api::TmuxBufferInfo::default()
        };
        let mut c = Chooser {
            buffers: vec![b("buffer2"), b("buffer1")],
            at: 0,
        };
        let key = |n: &str| parse(n).expect("key");
        assert_eq!(c.key(&key("k")), Choice::Stay);
        assert_eq!(c.at, 0);
        c.key(&key("Down"));
        c.key(&key("j"));
        assert_eq!(c.at, 1);
        assert_eq!(c.key(&key("Enter")), Choice::Paste("buffer1".into()));
        assert_eq!(c.key(&key("Escape")), Choice::Close);
        assert_eq!(Chooser::default().key(&key("Enter")), Choice::Close);
    }
}
