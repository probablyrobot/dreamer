//! The user's tmux prefix in Dreamer. Keys reach panes as bytes, so tmux's
//! own key tables never see them; this layer watches for the prefix the
//! tmux server has (`prefix`, `prefix2`) and handles the key after it:
//! `[` enters Dreamer's copy mode, `]` pastes tmux's newest buffer, `=`
//! chooses a buffer to paste, and any other key goes to tmux, which runs
//! the user's binding for it.
//!
//! The server's other key tables are followed too (`tmux.key_tables`),
//! as a tmux client follows them: a key bound without a prefix
//! (`bind-key -n`, the root table) goes to tmux and not to the program; a
//! repeating binding (`bind-key -r`) keeps its table for tmux's
//! `repeat-time`; and a binding that switches the key table
//! (`switch-client -T`) starts a mode that holds until a key leaves it.
//! tmux keeps a client's key table on the client, and the daemon's client
//! lives for one key, so the table is kept here ([`Follow`]) and given
//! back with the next key; tmux itself looks every key up and runs it.
//! While a key is at tmux the keys typed after it wait for its answer, so
//! each is looked up where the one before left the person, and a key that
//! turns out to be the program's reaches it in the order typed.
//!
//! While the next key is awaited the pane shows a small `prefix` label,
//! and half a second later what that key can do ([`label`]): the
//! everyday keys of the server's own prefix table, so a key the user
//! bound shows as the user's key. A fast typist never sees it. In a mode
//! the label is the mode's name.
//!
//! The options are read from tmux (never changed): when the window's tmux
//! buffers connection starts, when a window becomes active, after each
//! key that went to tmux, and once a second for a while after a key is
//! typed. Each tmux server has its own: the local daemon's, and each
//! host's, so a host's window follows the host's prefix and bindings.

use std::collections::{HashMap, VecDeque};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use gpui::AppContext as _;
use replica::Via;

use replica::copy_mode::Table;
use replica::keys::Key;
use terminal_ghostty::core::{Colors, Rgb};

/// How often a tmux server whose key options could not be read is asked
/// again while keys are typed at it.
const RETRY: Duration = Duration::from_secs(2);

/// How often a tmux server's key options are read again after a key was
/// typed at it, and for how long after the last key: a binding made by a
/// command typed in a pane (`dream keys use`, `tmux bind-key`) is then
/// known a moment later, and an idle window asks nothing.
const FOLLOW_EVERY: Duration = Duration::from_secs(1);
const FOLLOW_FOR: Duration = Duration::from_secs(10);

/// How long the keys typed after a key that went to tmux wait for its
/// answer before they go on without it.
const ANSWER_WAIT: Duration = Duration::from_secs(6);

/// One tmux server's key options as last read, and when they were last
/// asked for.
#[derive(Default)]
struct Read {
    options: Option<api::KeyOptions>,
    asked: Option<Instant>,
    /// The keys bound without a prefix (`options.root`), parsed.
    root: Vec<Key>,
    /// When a key was last typed at this server, and whether its options
    /// are being read again meanwhile.
    typed: Option<Instant>,
    following: bool,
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
                let read = all.entry(via).or_default();
                read.root = o
                    .root
                    .iter()
                    .filter_map(|name| replica::keys::parse(name))
                    .collect();
                read.options = Some(o);
            }
        })
        .detach();
}

/// A key is being typed at the tmux reached `via`. Read its options if
/// they were never read: a host's window opens before the host is
/// connected, and its prefix is known only after. And, where key tables
/// are followed, read them again every second for a while, so bindings
/// that change while a person works are followed.
pub(crate) fn ensure(cx: &gpui::App, via: &Via) {
    let follows = follows();
    let Ok(mut all) = OPTIONS.lock() else {
        return;
    };
    let read = all.entry(via.clone()).or_default();
    let due = read.options.is_none() && read.asked.is_none_or(|at| at.elapsed() >= RETRY);
    read.typed = Some(Instant::now());
    let start = follows && read.options.is_some() && !read.following;
    if start {
        read.following = true;
    }
    drop(all);
    if due {
        refresh(cx, via);
    }
    if start {
        let via = via.clone();
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(FOLLOW_EVERY).await;
                let typing = OPTIONS.lock().is_ok_and(|mut all| {
                    let read = all.entry(via.clone()).or_default();
                    let typing = read.typed.is_some_and(|at| at.elapsed() < FOLLOW_FOR);
                    read.following = typing;
                    typing
                });
                if !typing {
                    break;
                }
                cx.update(|cx| refresh(cx, &via));
            }
        })
        .detach();
    }
}

/// `tmux.key_tables`: whether the server's root table and key tables are
/// followed, or only the prefix and one key.
fn follows() -> bool {
    crate::live::with(|l| l.key_tables).unwrap_or(true)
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
/// Whether tmux has its status line at the top (`status-position top`):
/// a binding's question is asked there, at the top of the window, and at
/// the bottom otherwise. False until the server's options are read, and
/// for a host whose daemon does not say.
pub(crate) fn asks_at_top(via: &Via) -> bool {
    with(via, |o| o.status_position == "top").unwrap_or(false)
}

pub(crate) fn asks(via: &Via, key: &Key) -> bool {
    with(via, |o| {
        o.asking
            .iter()
            .filter_map(|name| replica::keys::parse(name))
            .any(|k| k == *key)
    })
    .unwrap_or(false)
}

/// The window a key after the prefix selects, when that is all its
/// binding does (see [`tab_key`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TabKey {
    /// The window with this number: tmux's `0` to `9`.
    Number(u32),
    /// tmux's `n`.
    Next,
    /// tmux's `p`.
    Previous,
}

/// Which window `key` selects after the prefix of the tmux reached
/// `via`, as last read: the server's own binding for it is
/// `select-window -t :=N`, `next-window`, or `previous-window` and
/// nothing more. tmux counts the windows of one session; a window strip
/// that shows several sessions answers these keys itself
/// (`Workspace::prefix_tab`), so the number beside a tab is the digit
/// that selects it. A key the user bound to anything else is not one.
pub(crate) fn tab_key(via: &Via, key: &Key) -> Option<TabKey> {
    with(via, |o| window_key(o, key)).flatten()
}

fn window_key(o: &api::KeyOptions, key: &Key) -> Option<TabKey> {
    let bound = o
        .windows
        .iter()
        .find(|w| replica::keys::parse(&w.key) == Some(*key))?;
    match bound.to.as_str() {
        "next" => Some(TabKey::Next),
        "previous" => Some(TabKey::Previous),
        n => n.parse().ok().map(TabKey::Number),
    }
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

/// Where the next key typed at one tmux server is looked up, and the
/// keys waiting for the answer of one that went to tmux. `K` is a key
/// press as the window gave it.
struct Follow<K> {
    /// The key table a binding left the person in; `None` in the default
    /// table.
    table: Option<String>,
    /// The table is a repeating binding's, and holds until then.
    until: Option<Instant>,
    /// A key is at tmux and its answer awaited: which call, and the key
    /// press it was.
    busy: Option<(u64, Option<(K, Key)>)>,
    calls: u64,
    /// The key presses since, in order.
    held: VecDeque<K>,
    /// tmux found this key unbound: when it comes round again it is the
    /// program's.
    pass: Option<Key>,
    /// The pane a key was typed on, and the pane its binding made active:
    /// a key typed on the first before the window has followed belongs to
    /// the second.
    moved: Option<(u32, u32)>,
}

impl<K> Default for Follow<K> {
    fn default() -> Self {
        Follow {
            table: None,
            until: None,
            busy: None,
            calls: 0,
            held: VecDeque::new(),
            pass: None,
            moved: None,
        }
    }
}

/// What a key typed in a pane is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Turn {
    /// The program's, or the view's own.
    Pass,
    /// tmux's prefix: the next key is the layer's.
    Prefix,
    /// The key after the prefix, where a binding left the person in the
    /// prefix table.
    AfterPrefix,
    /// tmux's, looked up in this key table (`root` for a key bound
    /// without a prefix); and whether it follows a repeating binding.
    Table(String, bool),
}

impl<K> Follow<K> {
    /// The table the next key is looked up in, and whether a repeating
    /// binding left it; `None` in the default table.
    fn mode(&mut self, now: Instant) -> Option<(String, bool)> {
        if self.until.is_some_and(|until| now >= until) {
            self.leave();
        }
        self.table.clone().map(|t| (t, self.until.is_some()))
    }

    fn leave(&mut self) {
        self.table = None;
        self.until = None;
    }

    /// What `key` is: `prefix` says whether it is the server's prefix,
    /// `root` whether the server binds it without a prefix.
    fn turn(&mut self, key: &Key, prefix: bool, root: bool, now: Instant) -> Turn {
        let passed = self.pass.take() == Some(*key);
        match self.mode(now) {
            Some((table, false)) if table == "prefix" => {
                self.leave();
                Turn::AfterPrefix
            }
            // The prefix comes before any table but its own.
            Some(_) if prefix => {
                self.leave();
                Turn::Prefix
            }
            Some((table, repeating)) => Turn::Table(table, repeating),
            None if prefix => Turn::Prefix,
            None if root && !passed => Turn::Table("root".into(), false),
            None => Turn::Pass,
        }
    }

    /// A key goes to tmux: the keys after it wait for its answer.
    fn begin(&mut self, press: Option<(K, Key)>) -> u64 {
        self.calls += 1;
        self.busy = Some((self.calls, press));
        self.calls
    }

    /// Keep a key press typed while a key is at tmux. False when none is.
    fn hold(&mut self, press: K) -> bool {
        if self.busy.is_some() {
            self.held.push_back(press);
        }
        self.busy.is_some()
    }

    /// tmux's answer to call `id`, for a key typed on `pane` (`None`: it
    /// failed or never came). False when the call is no longer awaited.
    fn answered(
        &mut self,
        id: u64,
        pane: u32,
        answer: Option<&api::PrefixKeyResult>,
        now: Instant,
    ) -> bool {
        if self.busy.as_ref().is_none_or(|(call, _)| *call != id) {
            return false;
        }
        let press = self.busy.take().and_then(|(_, press)| press);
        self.leave();
        self.moved = None;
        let Some(r) = answer else {
            return true;
        };
        self.table = r.table.clone();
        self.until = r
            .repeat_ms
            .filter(|_| self.table.is_some())
            .map(|ms| now + Duration::from_millis(u64::from(ms)));
        self.moved = r.active_pane.filter(|to| *to != pane).map(|to| (pane, to));
        if r.unbound == Some(true)
            && let Some((press, key)) = press
        {
            // Not tmux's after all: it goes first, before the keys typed
            // after it.
            self.pass = Some(key);
            self.held.push_front(press);
        }
        true
    }

    /// The next key press that waited, once no key is at tmux.
    fn next_held(&mut self) -> Option<K> {
        match self.busy {
            Some(_) => None,
            None => self.held.pop_front(),
        }
    }

    /// The pane a key typed on `pane` belongs to.
    fn target(&self, pane: u32) -> u32 {
        match self.moved {
            Some((from, to)) if from == pane => to,
            _ => pane,
        }
    }
}

/// A key press as a window gave it, to be given to that window again.
type Press = (gpui::AnyWindowHandle, gpui::Keystroke);

/// Each tmux server's key table as the person at this desktop left it.
/// One keyboard types at one pane at a time, so one per server serves
/// every window on it.
static FOLLOW: LazyLock<Mutex<HashMap<Via, Follow<Press>>>> = LazyLock::new(Mutex::default);

fn following<T>(via: &Via, f: impl FnOnce(&mut Follow<Press>) -> T) -> Option<T> {
    Some(f(FOLLOW.lock().ok()?.entry(via.clone()).or_default()))
}

/// What `key`, typed in a pane of the tmux reached `via`, is.
pub(crate) fn turn(via: &Via, key: &Key) -> Turn {
    let prefix = is_prefix(via, key);
    if !follows() {
        return if prefix { Turn::Prefix } else { Turn::Pass };
    }
    let root = bound(via, key);
    following(via, |f| f.turn(key, prefix, root, Instant::now())).unwrap_or(Turn::Pass)
}

/// Whether the tmux reached `via` binds `key` without a prefix, as last
/// read, and such keys are followed.
pub(crate) fn bound(via: &Via, key: &Key) -> bool {
    follows()
        && OPTIONS
            .lock()
            .is_ok_and(|all| all.get(via).is_some_and(|r| r.root.contains(key)))
}

/// Keep a key press for later while a key typed before it is at tmux:
/// what that one does decides where this one is looked up. True when it
/// was kept; it is given to the window again once the answer is here.
pub(crate) fn hold(via: &Via, window: &gpui::Window, keystroke: &gpui::Keystroke) -> bool {
    following(via, |f| f.hold((window.window_handle(), keystroke.clone()))).unwrap_or(false)
}

/// Text the platform's text input delivers in place of a key press (a
/// composed character): kept while a key is at tmux, as [`hold`] keeps a
/// key press, and dropped in a mode, whose keys are never the program's.
/// True when the text is not to be typed now.
pub(crate) fn takes_text(via: &Via, window: &gpui::Window, text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    let press = gpui::Keystroke {
        modifiers: gpui::Modifiers::default(),
        key: text.to_owned(),
        key_char: Some(text.to_owned()),
    };
    hold(via, window, &press) || mode(via).is_some()
}

/// The name of the mode the person is in on the tmux reached `via`: the
/// key table a binding switched to, or `prefix` while a repeating binding
/// holds the prefix table.
pub(crate) fn mode(via: &Via) -> Option<String> {
    if !follows() {
        return None;
    }
    following(via, |f| f.mode(Instant::now()))
        .flatten()
        .map(|(table, _)| table)
}

/// A mode ends: the keys are no longer a pane's that follows tmux's
/// tables (a web page has them).
pub(crate) fn leave(via: &Via) {
    following(via, Follow::leave);
}

/// The window's focus moved to another pane: keys belong to the pane
/// they are typed on again.
pub(crate) fn focus_moved(via: &Via) {
    following(via, |f| f.moved = None);
}

/// Type the key `name` on `pane` of the tmux reached `via`, so tmux runs
/// its binding: after the prefix, or looked up in `table` (a table name,
/// and whether the key follows a repeating binding). `press` is the key
/// press it was, when it was one: tmux may find it unbound, and it is
/// then given to the window again as the program's. `done` gets tmux's
/// answer; the table the binding left the person in is kept here.
#[allow(clippy::too_many_arguments)]
pub(crate) fn type_key<V: 'static>(
    cx: &mut gpui::Context<V>,
    via: &Via,
    pane: u32,
    name: String,
    table: Option<(String, bool)>,
    answer: Option<String>,
    press: Option<(Press, Key)>,
    done: impl FnOnce(&mut V, Result<api::PrefixKeyResult, String>, &mut gpui::Context<V>) + 'static,
) {
    let Some(b) = crate::TMUX_BUFFERS.get() else {
        return;
    };
    let follows = follows();
    let target = following(via, |f| f.target(pane)).unwrap_or(pane);
    let call = follows
        .then(|| following(via, |f| f.begin(press)))
        .flatten();
    if let Some(call) = call {
        // An answer that never comes must not keep the keyboard.
        let via = via.clone();
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(ANSWER_WAIT).await;
            if answered(&via, call, pane, None, cx) {
                release(&via, cx);
            }
        })
        .detach();
    }
    let via = via.clone();
    cx.spawn(async move |this, cx| {
        let r = b.typed_key(&via, target, name, table, answer).await;
        let awaited = call.is_some_and(|call| answered(&via, call, pane, r.as_ref().ok(), cx));
        let _ = this.update(cx, |view, cx| done(view, r, cx));
        if awaited {
            release(&via, cx);
        }
    })
    .detach();
}

/// tmux answered a key: keep where it left the person, show it, and read
/// the server's keys again (the binding may have changed them).
fn answered(
    via: &Via,
    call: u64,
    pane: u32,
    answer: Option<&api::PrefixKeyResult>,
    cx: &mut gpui::AsyncApp,
) -> bool {
    let now = Instant::now();
    if !following(via, |f| f.answered(call, pane, answer, now)).unwrap_or(false) {
        return false;
    }
    cx.update(|cx| {
        refresh(cx, via);
        cx.refresh_windows();
    });
    // A repeating binding's table ends by itself: its label with it.
    if let Some(ms) = answer.and_then(|r| r.repeat_ms.filter(|_| r.table.is_some())) {
        let wait = Duration::from_millis(u64::from(ms) + 10);
        cx.spawn(async move |cx| {
            cx.background_executor().timer(wait).await;
            cx.update(|cx| cx.refresh_windows());
        })
        .detach();
    }
    true
}

/// Give the key presses that waited to their windows again, in order,
/// until one of them goes to tmux in its turn.
fn release(via: &Via, cx: &mut gpui::AsyncApp) {
    while let Some((window, keystroke)) = following(via, Follow::next_held).flatten() {
        let _ = cx.update_window(window, |_, window, cx| {
            window.dispatch_keystroke(keystroke, cx);
        });
    }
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
/// `confirm-before`), asked in tmux's place. The pane that had the keys
/// holds it and answers it with the keys that follow; the window shows
/// it, where tmux has its status line (`Workspace::question`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ask {
    /// The key after the prefix, as tmux names it.
    pub key: String,
    /// The key table the key was typed in, when not after the prefix
    /// (see [`Turn::Table`]): the answer goes with it.
    pub table: Option<(String, bool)>,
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
            table: None,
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
            table: None,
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
        let table = self.table.take();
        *self = Ask::new(std::mem::take(&mut self.key), q);
        self.table = table;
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

    /// A key table, and whether a key follows a repeating binding in it.
    type Lookup = (String, bool);

    /// A pane as the key tables see it: keys typed at it, a tmux that
    /// answers each key that reaches it, and what went where.
    struct Typist {
        follow: Follow<&'static str>,
        /// The keys the server binds without a prefix.
        root: Vec<&'static str>,
        /// The view awaits the key after the prefix.
        prefixed: bool,
        /// The key at tmux: its call, name, and table.
        at_tmux: Option<(u64, &'static str, Option<Lookup>)>,
        now: Instant,
        log: Vec<String>,
    }

    impl Typist {
        fn new(root: &[&'static str]) -> Typist {
            Typist {
                follow: Follow::default(),
                root: root.to_vec(),
                prefixed: false,
                at_tmux: None,
                now: Instant::now(),
                log: Vec::new(),
            }
        }

        fn press(&mut self, name: &'static str) {
            if self.follow.hold(name) {
                return;
            }
            let key = parse(name).expect("key");
            let table = if self.prefixed {
                self.prefixed = false;
                None
            } else {
                let root = self.root.contains(&name);
                match self.follow.turn(&key, name == "C-b", root, self.now) {
                    Turn::Pass => return self.log.push(format!("program {name}")),
                    Turn::Prefix => return self.prefixed = true,
                    Turn::AfterPrefix => None,
                    Turn::Table(table, repeating) => Some((table, repeating)),
                }
            };
            let call = self.follow.begin(Some((name, key)));
            self.at_tmux = Some((call, name, table));
        }

        /// tmux answers the key that is with it, and the keys that
        /// waited have their turn. False when no key is at tmux.
        fn answer(&mut self, tmux: &dyn Fn(&str, &str, bool) -> api::PrefixKeyResult) -> bool {
            let Some((call, name, table)) = self.at_tmux.take() else {
                return false;
            };
            let (table, repeating) = table.unwrap_or(("after the prefix".into(), false));
            let r = tmux(name, &table, repeating);
            if r.unbound != Some(true) {
                let again = if repeating { ", repeating" } else { "" };
                self.log.push(format!("tmux {name} ({table}{again})"));
            }
            assert!(self.follow.answered(call, 1, Some(&r), self.now));
            while let Some(name) = self.follow.next_held() {
                self.press(name);
            }
            true
        }

        fn typed(mut self, tmux: &dyn Fn(&str, &str, bool) -> api::PrefixKeyResult) -> Vec<String> {
            while self.answer(tmux) {}
            self.log
        }
    }

    fn left_in(table: Option<&str>, repeat_ms: Option<u32>) -> api::PrefixKeyResult {
        api::PrefixKeyResult {
            table: table.map(str::to_owned),
            repeat_ms,
            ..api::PrefixKeyResult::default()
        }
    }

    #[test]
    fn keys_typed_around_a_bound_key_reach_the_program_in_order() {
        // `C-p` enters a mode; in it `h` acts and stays, `x` acts and
        // leaves. Every key is typed before tmux has answered the first.
        let tmux = |key: &str, table: &str, _: bool| match (table, key) {
            ("root", "C-p") | ("panes", "h") => left_in(Some("panes"), None),
            _ => left_in(None, None),
        };
        let mut t = Typist::new(&["C-p"]);
        for key in ["a", "b", "C-p", "h", "h", "x", "c", "C-p", "q", "d"] {
            t.press(key);
        }
        // What came before the bound key went at once.
        assert_eq!(t.log, ["program a", "program b"]);
        assert_eq!(
            t.typed(&tmux),
            [
                "program a",
                "program b",
                "tmux C-p (root)",
                "tmux h (panes)",
                "tmux h (panes)",
                "tmux x (panes)",
                "program c",
                "tmux C-p (root)",
                // Not a key of the mode: tmux drops it and leaves the
                // mode, and the next key is the program's again.
                "tmux q (panes)",
                "program d",
            ]
        );
    }

    #[test]
    fn a_key_tmux_finds_unbound_is_the_programs_before_the_keys_after_it() {
        // The server's keys as last read say `M-n` is bound; it no
        // longer is.
        let tmux = |_: &str, _: &str, _: bool| api::PrefixKeyResult {
            unbound: Some(true),
            ..api::PrefixKeyResult::default()
        };
        let mut t = Typist::new(&["M-n"]);
        for key in ["a", "M-n", "b", "c"] {
            t.press(key);
        }
        assert_eq!(
            t.typed(&tmux),
            ["program a", "program M-n", "program b", "program c"]
        );
    }

    #[test]
    fn with_no_key_bound_without_a_prefix_every_key_is_the_programs_at_once() {
        // tmux's own defaults.
        let mut t = Typist::new(&[]);
        for key in ["a", "C-p", "M-n", "Escape", "Up", "F5", "C-c"] {
            t.press(key);
        }
        assert!(t.at_tmux.is_none() && t.follow.held.is_empty());
        assert_eq!(t.log.len(), 7);
        assert!(
            t.log.iter().all(|l| l.starts_with("program ")),
            "{:?}",
            t.log
        );
    }

    #[test]
    fn a_repeating_key_repeats_without_the_prefix_until_its_time_is_over() {
        // Prefix Up repeats (`bind-key -r`), for half a second.
        let tmux = |key: &str, table: &str, _: bool| match (table, key) {
            ("after the prefix" | "prefix", "Up") => left_in(Some("prefix"), Some(500)),
            _ => left_in(None, None),
        };
        let mut t = Typist::new(&[]);
        for key in ["C-b", "Up", "Up", "Up"] {
            t.press(key);
        }
        while t.answer(&tmux) {}
        assert_eq!(
            t.log,
            [
                "tmux Up (after the prefix)",
                "tmux Up (prefix, repeating)",
                "tmux Up (prefix, repeating)",
            ]
        );
        assert_eq!(t.follow.mode(t.now), Some(("prefix".into(), true)));
        // Its time over, the key is the program's again.
        t.now += Duration::from_millis(500);
        assert_eq!(t.follow.mode(t.now), None);
        t.press("Up");
        assert_eq!(t.log.last().map(String::as_str), Some("program Up"));
        // Within the time, the prefix starts over.
        for key in ["C-b", "Up", "C-b"] {
            t.press(key);
        }
        while t.answer(&tmux) {}
        assert!(t.prefixed && t.follow.mode(t.now).is_none());
    }

    #[test]
    fn the_prefix_comes_before_a_mode_and_an_answer_that_never_came_frees_the_keys() {
        let key = |n: &str| parse(n).expect("key");
        let mut f: Follow<&str> = Follow::default();
        let now = Instant::now();
        let call = f.begin(None);
        assert!(f.answered(call, 1, Some(&left_in(Some("panes"), None)), now));
        assert_eq!(
            f.turn(&key("h"), false, false, now),
            Turn::Table("panes".into(), false)
        );
        // The mode holds, however long.
        assert_eq!(
            f.mode(now + Duration::from_secs(3600)),
            Some(("panes".into(), false))
        );
        assert_eq!(f.turn(&key("C-b"), true, false, now), Turn::Prefix);
        assert_eq!(f.mode(now), None);
        // A binding that leaves the person in the prefix table.
        let call = f.begin(None);
        assert!(f.answered(call, 1, Some(&left_in(Some("prefix"), None)), now));
        assert_eq!(f.turn(&key("c"), false, false, now), Turn::AfterPrefix);
        assert_eq!(f.turn(&key("c"), false, false, now), Turn::Pass);
        // A key at tmux whose answer never comes: the keys held go on,
        // and the answer, should it come late, changes nothing.
        let call = f.begin(None);
        assert!(f.hold("a") && f.next_held().is_none());
        assert!(f.answered(call, 1, None, now));
        assert_eq!(f.next_held(), Some("a"));
        assert!(!f.hold("b"));
        assert!(!f.answered(call, 1, Some(&left_in(Some("panes"), None)), now));
        assert_eq!(f.mode(now), None);
        // A binding moved tmux's focus: a key typed on the pane it left,
        // before the window has followed, belongs to the pane it chose.
        let call = f.begin(None);
        let moved = api::PrefixKeyResult {
            active_pane: Some(7),
            ..api::PrefixKeyResult::default()
        };
        assert!(f.answered(call, 1, Some(&moved), now));
        assert_eq!((f.target(1), f.target(2)), (7, 2));
    }

    #[test]
    fn the_keys_of_the_zellij_scheme_are_ones_a_window_can_be_given() {
        // Every key the scheme binds without a prefix.
        for name in [
            "C-p", "C-t", "C-n", "C-h", "C-o", "C-s", "C-q", "C-g", "M-n", "M-h", "M-Left", "M-l",
            "M-Right", "M-j", "M-Down", "M-k", "M-Up", "M-=", "M-+", "M--", "M-[", "M-]", "M-i",
            "M-o",
        ] {
            let key = parse(name).unwrap_or_else(|| panic!("{name} is not parsed"));
            assert_eq!(key.tmux_name(), name);
        }
    }

    #[test]
    fn a_key_selects_a_window_only_when_the_server_binds_it_to_that() {
        let o = api::KeyOptions {
            windows: [("0", "0"), ("9", "9"), ("n", "next"), ("M-p", "previous")]
                .into_iter()
                .map(|(key, to)| api::WindowKey {
                    key: key.into(),
                    to: to.into(),
                })
                .collect(),
            ..api::KeyOptions::default()
        };
        let key = |name: &str| window_key(&o, &parse(name).expect("a key"));
        assert_eq!(key("0"), Some(TabKey::Number(0)));
        assert_eq!(key("9"), Some(TabKey::Number(9)));
        assert_eq!(key("n"), Some(TabKey::Next));
        assert_eq!(key("M-p"), Some(TabKey::Previous));
        // A digit the user bound to something else, or unbound, is not
        // listed by the daemon: it goes to tmux as any key does. So does
        // every key of a daemon that lists none (older than API 1.100).
        assert_eq!(key("1"), None);
        assert_eq!(key("p"), None);
        assert_eq!(key("C-n"), None);
        let old = api::KeyOptions::default();
        assert_eq!(window_key(&old, &parse("0").expect("a key")), None);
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
