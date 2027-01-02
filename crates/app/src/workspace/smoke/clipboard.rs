//! `dreamer --smoke-clipboard`: copy and paste in every kind of pane, with
//! an in-memory clipboard (the user's is never read or replaced). Against
//! an isolated tmux whose session `main` has one shell pane that printed
//! `READY-%0`, and a private configuration whose harness is a shell.
//!
//! Every gesture is dispatched to the window as a person's would be
//! (keystrokes, mouse events, the platform text input), so the window's
//! own input policy decides what each one does.

use std::time::{Duration, Instant};

use gpui::{
    AnyWindowHandle, AppContext as _, AsyncApp, EntityInputHandler as _, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, WeakEntity, point, px,
};

use super::super::{PaneView, Workspace};
use super::{fail, read, tmux, tmux_output, type_line, wait_for, wait_long, wait_prompt};

/// The clipboard shortcuts on this platform.
const COPY: &str = if cfg!(target_os = "macos") {
    "cmd-c"
} else {
    "ctrl-shift-c"
};
const PASTE: &str = if cfg!(target_os = "macos") {
    "cmd-v"
} else {
    "ctrl-shift-v"
};
const PALETTE: &str = if cfg!(target_os = "macos") {
    "cmd-shift-p"
} else {
    "ctrl-shift-p"
};

/// The line the terminal checks select in: a word at each end and one in
/// the middle (columns 0-4, 6-10, 12-18).
const WORDS: &str = "ALPHA BRAVO CHARLIE";

pub(super) fn press(any: AnyWindowHandle, cx: &mut AsyncApp, keys: &[&'static str]) {
    for k in keys {
        let _ = cx.update_window(any, |_, window, cx| {
            if let Ok(ks) = gpui::Keystroke::parse(k) {
                window.dispatch_keystroke(ks, cx);
            }
        });
    }
}

pub(super) fn dispatch(any: AnyWindowHandle, cx: &mut AsyncApp, events: Vec<PlatformInput>) {
    for ev in events {
        let _ = cx.update_window(any, move |_, window, cx| {
            window.dispatch_event(ev, cx);
        });
    }
}

pub(super) fn down(at: gpui::Point<gpui::Pixels>, button: MouseButton, n: usize) -> PlatformInput {
    PlatformInput::MouseDown(MouseDownEvent {
        button,
        position: at,
        modifiers: Modifiers::default(),
        click_count: n,
        first_mouse: false,
    })
}

pub(super) fn up(at: gpui::Point<gpui::Pixels>, button: MouseButton, n: usize) -> PlatformInput {
    PlatformInput::MouseUp(MouseUpEvent {
        button,
        position: at,
        modifiers: Modifiers::default(),
        click_count: n,
    })
}

fn drag_to(at: gpui::Point<gpui::Pixels>) -> PlatformInput {
    PlatformInput::MouseMove(MouseMoveEvent {
        position: at,
        pressed_button: Some(MouseButton::Left),
        modifiers: Modifiers::default(),
    })
}

pub(super) async fn pause(cx: &mut AsyncApp, ms: u64) {
    cx.background_executor()
        .timer(Duration::from_millis(ms))
        .await;
}

/// What the in-memory clipboard holds now.
fn clipboard() -> Option<String> {
    crate::clip::memory().and_then(|m| m.clipboard)
}

/// How many times `text` was written to the in-memory clipboard.
fn writes_of(text: &str) -> usize {
    crate::clip::memory().map_or(0, |m| m.writes.iter().filter(|w| *w == text).count())
}

fn pane_has_line(w: &Workspace, cx: &gpui::App, pane: u32, line: &str) -> bool {
    w.pane_shell(pane).is_some_and(|s| {
        s.read(cx)
            .frame
            .text_dump()
            .lines()
            .any(|l| l.trim_end() == line)
    })
}

/// Text into a terminal pane through its feed (setup, not the check).
/// Where cell (`col`, the middle of `row`) of a terminal pane is drawn, for
/// the row that shows `line` last. A pane that was never drawn cannot be
/// pointed at: not run if the window stopped painting, else a failure.
async fn cell_of(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
    line: &str,
) -> impl Fn(f32) -> gpui::Point<gpui::Pixels> + use<> {
    let found = read(any, ws, cx, |w, cx| {
        let s = w.pane_shell(pane)?;
        let s = s.read(cx);
        let row = s
            .frame
            .rows
            .iter()
            .rposition(|r| r.text().trim_end() == line)?;
        Some((s.grid?, row))
    })
    .flatten();
    let Some((grid, row)) = found else {
        crate::stalled(any, cx, &format!("no row showing {line:?} in pane %{pane}")).await;
    };
    move |col: f32| {
        point(
            grid.origin.x + grid.cell.width * col,
            grid.origin.y + grid.cell.height * (row as f32 + 0.5),
        )
    }
}

/// tmux's newest paste buffer.
fn newest_buffer(daemon: &[String]) -> String {
    tmux_output(daemon, &["show-buffer"])
}

/// Run a program in `pane` that asks for bracketed paste, then wait for
/// it to be ready to read `n` bytes and print them with ESC shown as `E`.
async fn paste_probe(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
    ready: &str,
    n: usize,
) {
    let (a, b) = ready.split_at(ready.len() / 2);
    type_line(
        any,
        ws,
        cx,
        pane,
        &format!(
            "clear; printf '\\033[?2004h'; stty raw -echo; printf '{a}''{b}\\r\\n'; head -c {n} | tr '\\033' E; printf '\\r\\n'; stty sane; printf '\\033[?2004l'"
        ),
    )
    .await;
    let ready = ready.to_owned();
    wait_for(any, ws, cx, "the paste probe ready", move |w, cx| {
        pane_has_line(w, cx, pane, &ready)
    })
    .await;
}

/// A text pasted bracketed, as the probe prints it.
fn bracketed(text: &str) -> String {
    format!("E[200~{text}E[201~")
}

pub(in crate::workspace) async fn run(
    any: AnyWindowHandle,
    ws: WeakEntity<Workspace>,
    daemon: Vec<String>,
    cx: &mut AsyncApp,
) {
    let ws = &ws;
    if crate::clip::memory().is_none() {
        fail("the clipboard smoke needs the in-memory clipboard");
    }
    wait_for(any, ws, cx, "the shell pane ready", |w, cx| {
        w.focused == Some(0) && pane_has_line(w, cx, 0, "READY-%0")
    })
    .await;
    // Selection and clicks land where panes were drawn: a window that is
    // not being drawn (screen locked, display asleep, behind another app)
    // cannot be checked, which is "not run", never a failure.
    let before = terminal_render::paint_count();
    let _ = cx.update_window(any, |_, window, _| window.refresh());
    pause(cx, 500).await;
    let painted = read(any, ws, cx, |w, cx| {
        w.pane_shell(0).is_some_and(|s| s.read(cx).grid.is_some())
    });
    if terminal_render::paint_count() == before || painted != Some(true) {
        println!(
            "smoke: the display did not refresh (screen locked or asleep?); clipboard checks not run"
        );
        std::process::exit(5);
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while !crate::prefix::is_prefix(
        &replica::Via::Local,
        &replica::keys::Key {
            code: replica::keys::Code::Char('b'),
            ctrl: true,
            alt: false,
            shift: false,
        },
    ) {
        if Instant::now() > deadline {
            fail("tmux's prefix (C-b) was never read");
        }
        pause(cx, 50).await;
    }

    terminal(any, ws, &daemon, cx).await;
    tmux_sync(any, ws, &daemon, cx).await;
    prefix_prompt(any, ws, &daemon, cx).await;
    key_tables(any, ws, &daemon, cx).await;
    harness_pane(any, ws, cx).await;
    app_pane(any, ws, &daemon, cx).await;
    super::view_panes::run(any, ws, cx).await;
    super::pinned::run(any, ws, cx).await;
    super::approvals::run(any, ws, cx).await;
    super::envview::run(any, ws, cx).await;
    println!("smoke: web pane: not applicable (Dreamer has no web panes yet)");
    std::process::exit(0);
}

/// A terminal pane: drag, double-click, and triple-click select and Copy
/// copies; copy on select when enabled; Paste is a bracketed paste; the
/// middle button pastes tmux's newest buffer; a program's OSC 52 write.
async fn terminal(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    daemon: &[String],
    cx: &mut AsyncApp,
) {
    type_line(any, ws, cx, 0, &format!("clear; echo '{WORDS}'")).await;
    wait_for(any, ws, cx, "the words to select", |w, cx| {
        pane_has_line(w, cx, 0, WORDS)
    })
    .await;
    pause(cx, 200).await;
    let at = cell_of(any, ws, cx, 0, WORDS).await;

    // A drag over ALPHA: tmux's newest buffer at once (as marking text in
    // tmux does), the clipboard only on Copy (copy on select is off).
    let before = crate::clip::memory().map_or(0, |m| m.writes.len());
    dispatch(
        any,
        cx,
        vec![
            down(at(0.1), MouseButton::Left, 1),
            drag_to(at(2.5)),
            drag_to(at(4.9)),
            up(at(4.9), MouseButton::Left, 1),
        ],
    );
    let d = daemon.to_vec();
    wait_for(
        any,
        ws,
        cx,
        "the dragged word as tmux's newest buffer",
        move |_, _| newest_buffer(&d) == "ALPHA",
    )
    .await;
    pause(cx, 300).await;
    if crate::clip::memory().map_or(0, |m| m.writes.len()) != before {
        fail("a selection reached the clipboard with copy on select off");
    }
    if cfg!(any(target_os = "linux", target_os = "freebsd")) {
        if crate::clip::memory().and_then(|m| m.primary).as_deref() != Some("ALPHA") {
            fail("a finished selection did not become the primary selection");
        }
        println!("smoke: a finished selection became the primary selection (\"ALPHA\")");
    }
    press(any, cx, &[COPY]);
    wait_for(any, ws, cx, "the dragged word copied", |_, _| {
        clipboard().as_deref() == Some("ALPHA")
    })
    .await;
    println!("smoke: terminal pane: a drag selected \"ALPHA\"; {COPY} copied it");

    // A double click selects BRAVO; Copy also makes it tmux's newest
    // buffer, and tmux does not echo it back to the clipboard.
    let d = daemon.to_vec();
    pause(cx, 600).await;
    dispatch(
        any,
        cx,
        vec![
            down(at(7.5), MouseButton::Left, 1),
            up(at(7.5), MouseButton::Left, 1),
            down(at(7.5), MouseButton::Left, 2),
            up(at(7.5), MouseButton::Left, 2),
        ],
    );
    wait_for(
        any,
        ws,
        cx,
        "the double-clicked word in tmux",
        move |_, _| newest_buffer(&d) == "BRAVO",
    )
    .await;
    press(any, cx, &[COPY]);
    wait_for(any, ws, cx, "the double-clicked word copied", |_, _| {
        clipboard().as_deref() == Some("BRAVO")
    })
    .await;
    pause(cx, 800).await;
    if writes_of("BRAVO") != 1 || newest_buffer(daemon) != "BRAVO" {
        fail(&format!(
            "a Dreamer copy reached the clipboard {} times (tmux's newest buffer {:?})",
            writes_of("BRAVO"),
            newest_buffer(daemon)
        ));
    }
    println!(
        "smoke: terminal pane: a double click selected \"BRAVO\"; the copy became tmux's newest buffer, with no echo to the clipboard"
    );

    // A triple click selects the line.
    pause(cx, 600).await;
    dispatch(
        any,
        cx,
        vec![
            down(at(14.5), MouseButton::Left, 1),
            up(at(14.5), MouseButton::Left, 1),
            down(at(14.5), MouseButton::Left, 2),
            up(at(14.5), MouseButton::Left, 2),
            down(at(14.5), MouseButton::Left, 3),
            up(at(14.5), MouseButton::Left, 3),
        ],
    );
    pause(cx, 300).await;
    press(any, cx, &[COPY]);
    wait_for(any, ws, cx, "the triple-clicked line copied", |_, _| {
        clipboard().as_deref() == Some(WORDS)
    })
    .await;
    println!("smoke: terminal pane: a triple click selected the line; {COPY} copied {WORDS:?}");

    // Copy on select, when enabled: the drag alone reaches the clipboard.
    crate::live::adjust(|l| l.copy_on_select = true);
    pause(cx, 600).await;
    dispatch(
        any,
        cx,
        vec![
            down(at(12.1), MouseButton::Left, 1),
            drag_to(at(15.5)),
            drag_to(at(18.9)),
            up(at(18.9), MouseButton::Left, 1),
        ],
    );
    wait_for(any, ws, cx, "the selection copied on select", |_, _| {
        clipboard().as_deref() == Some("CHARLIE")
    })
    .await;
    crate::live::adjust(|l| l.copy_on_select = false);
    println!("smoke: terminal pane: with copy_on_select, a drag copied \"CHARLIE\" with no key");

    // Paste: the program asked for bracketed paste, and gets it.
    crate::clip::set_memory("PASTE-ME");
    paste_probe(any, ws, cx, 0, "PASTE-READY", 20).await;
    press(any, cx, &[PASTE]);
    let want = bracketed("PASTE-ME");
    wait_for(any, ws, cx, "the bracketed paste", move |w, cx| {
        pane_has_line(w, cx, 0, &want)
    })
    .await;
    println!(
        "smoke: terminal pane: {PASTE} pasted as a bracketed paste ({})",
        bracketed("PASTE-ME")
    );

    // The middle button pastes tmux's newest buffer.
    tmux(daemon, &["set-buffer", "MIDDLE-TEXT"]);
    paste_probe(any, ws, cx, 0, "MIDDLE-READY", 23).await;
    let at = cell_of(any, ws, cx, 0, "MIDDLE-READY").await;
    dispatch(
        any,
        cx,
        vec![
            down(at(2.5), MouseButton::Middle, 1),
            up(at(2.5), MouseButton::Middle, 1),
        ],
    );
    let want = bracketed("MIDDLE-TEXT");
    wait_for(any, ws, cx, "the middle-click paste", move |w, cx| {
        pane_has_line(w, cx, 0, &want)
    })
    .await;
    println!("smoke: terminal pane: a middle click pasted tmux's newest buffer (\"MIDDLE-TEXT\")");

    // A program writes the clipboard (OSC 52).
    let b64 = crate::base64(b"OSC52-TEXT");
    type_line(
        any,
        ws,
        cx,
        0,
        &format!("clear; printf '\\033]52;c;{b64}\\007'; echo OSC''-DONE"),
    )
    .await;
    wait_for(any, ws, cx, "the OSC 52 program to finish", |w, cx| {
        pane_has_line(w, cx, 0, "OSC-DONE")
    })
    .await;
    let deadline = Instant::now() + Duration::from_secs(5);
    while clipboard().as_deref() != Some("OSC52-TEXT") {
        if Instant::now() > deadline {
            // The smoke's own clipboard holds only the smoke's strings.
            let writes = crate::clip::memory().map(|m| m.writes).unwrap_or_default();
            crate::stalled(
                any,
                cx,
                &format!(
                    "never saw: the program's clipboard write (the program finished; the clipboard's writes so far: {writes:?})"
                ),
            )
            .await;
        }
        pause(cx, 50).await;
    }
    println!(
        "smoke: terminal pane: a program's OSC 52 write reached the clipboard (\"OSC52-TEXT\")"
    );
}

/// A buffer set in tmux by another client reaches the clipboard.
async fn tmux_sync(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    daemon: &[String],
    cx: &mut AsyncApp,
) {
    tmux(daemon, &["set-buffer", "FROM-TMUX"]);
    wait_for(any, ws, cx, "tmux's buffer on the clipboard", |_, _| {
        clipboard().as_deref() == Some("FROM-TMUX")
    })
    .await;
    pause(cx, 500).await;
    if writes_of("FROM-TMUX") != 1 {
        fail(&format!(
            "tmux's buffer reached the clipboard {} times",
            writes_of("FROM-TMUX")
        ));
    }
    println!("smoke: tmux: a buffer set by another client reached the clipboard once");
}

/// A prefix key whose binding asks first (tmux's `command-prompt` and
/// `confirm-before`) asks in the pane, and tmux runs it with the answer.
async fn prefix_prompt(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    daemon: &[String],
    cx: &mut AsyncApp,
) {
    let name = |daemon: &[String]| {
        tmux_output(
            daemon,
            &["display-message", "-p", "-t", "%0", "#{window_name}"],
        )
        .trim()
        .to_owned()
    };
    // The question is the window's: at the bottom, where tmux has its
    // status line, while the pane that had the keys answers it.
    let asking = |w: &Workspace, cx: &gpui::App| {
        let held = w.pane_shell(0).is_some_and(|s| s.read(cx).ask.is_some());
        w.question(cx)
            .filter(|(_, top)| held && !top)
            .map(|(text, _)| text)
    };
    let before = name(daemon);
    // prefix , asks for the window's name, starting from the one it has.
    press(any, cx, &["ctrl-b", ","]);
    let want = format!("(rename-window) {before}\u{2588}");
    wait_for(
        any,
        ws,
        cx,
        "the rename prompt in the pane",
        move |w, cx| asking(w, cx).as_deref() == Some(want.as_str()),
    )
    .await;
    // Nothing reached tmux or the program yet. Escape leaves it so.
    press(any, cx, &["escape"]);
    wait_for(any, ws, cx, "the prompt closed by Escape", move |w, cx| {
        asking(w, cx).is_none()
    })
    .await;
    if name(daemon) != before {
        fail("Escape in the rename prompt renamed the window");
    }
    // With tmux's status line at the top, the question is at the top.
    tmux(daemon, &["set-option", "-g", "status-position", "top"]);
    let _ = read(any, ws, cx, |w, cx| crate::prefix::refresh(cx, &w.via));
    wait_for(any, ws, cx, "tmux's status-position read as top", |w, _| {
        crate::prefix::asks_at_top(&w.via)
    })
    .await;
    press(any, cx, &["ctrl-b", ","]);
    wait_for(
        any,
        ws,
        cx,
        "the rename prompt at the window's top",
        move |w, cx| {
            w.question(cx)
                .is_some_and(|(text, top)| top && text.starts_with("(rename-window) "))
        },
    )
    .await;
    press(any, cx, &["escape"]);
    tmux(daemon, &["set-option", "-g", "status-position", "bottom"]);
    let _ = read(any, ws, cx, |w, cx| crate::prefix::refresh(cx, &w.via));
    wait_for(
        any,
        ws,
        cx,
        "the prompt closed and tmux's status-position read as bottom",
        |w, cx| w.question(cx).is_none() && !crate::prefix::asks_at_top(&w.via),
    )
    .await;
    press(
        any,
        cx,
        &["ctrl-b", ",", "ctrl-u", "l", "o", "g", "s", "enter"],
    );
    let d = daemon.to_vec();
    wait_for(any, ws, cx, "the window renamed by tmux", move |_, _| {
        name(&d) == "logs"
    })
    .await;
    // prefix : runs a tmux command, and what tmux says shows as a notice.
    press(any, cx, &["ctrl-b", ":"]);
    wait_for(
        any,
        ws,
        cx,
        "tmux's command prompt in the pane",
        move |w, cx| asking(w, cx).as_deref() == Some(":\u{2588}"),
    )
    .await;
    let mut keys: Vec<&'static str> = "display-message"
        .chars()
        .map(|c| match c {
            '-' => "-",
            c => &*Box::leak(c.to_string().into_boxed_str()),
        })
        .collect();
    keys.extend(["space", "h", "i", "enter"]);
    press(any, cx, &keys);
    // tmux says it in its status line; the window does, in the same
    // place as the question.
    wait_for(
        any,
        ws,
        cx,
        "tmux's message in the window's line",
        move |w, cx| w.tmux_line(cx) == Some(("hi".into(), false, false)),
    )
    .await;
    // A menu is tmux's own drawing: the pane says so and nothing waits.
    press(any, cx, &["ctrl-b", "<"]);
    wait_for(any, ws, cx, "a notice for a menu binding", move |w, cx| {
        w.said(cx).is_some_and(|n| n.contains("a tmux menu"))
    })
    .await;
    tmux(daemon, &["rename-window", "-t", "%0", &before]);
    println!(
        "smoke: tmux: prefix , asked in the pane and renamed the window; prefix : ran a command and showed tmux's answer; a menu binding said why it does nothing"
    );
}

/// tmux's key tables in a window: a key the server binds without a
/// prefix runs its binding and the program is not sent it, while the keys
/// typed around it reach the program in order; and a key that enters a
/// mode starts one that shows its name where the `prefix` label goes,
/// runs its keys, and ends by its exit key and by a key it does not bind.
async fn key_tables(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    daemon: &[String],
    cx: &mut AsyncApp,
) {
    let name = |daemon: &[String]| {
        tmux_output(
            daemon,
            &["display-message", "-p", "-t", "%0", "#{window_name}"],
        )
        .trim()
        .to_owned()
    };
    let before = name(daemon);
    for bind in [
        &["bind-key", "-n", "F8", "rename-window", "-t", "%0", "alone"][..],
        &["bind-key", "-n", "F7", "switch-client", "-T", "smoke"],
        // Acts, and stays in the mode.
        &[
            "bind-key",
            "-T",
            "smoke",
            "w",
            "rename-window",
            "-t",
            "%0",
            "moded",
            "\\;",
            "switch-client",
            "-T",
            "smoke",
        ],
        &[
            "bind-key",
            "-T",
            "smoke",
            "Escape",
            "switch-client",
            "-T",
            "root",
        ],
    ] {
        tmux(daemon, bind);
    }
    let via = read(any, ws, cx, |w, _| w.via.clone()).unwrap_or_else(|| fail("the window closed"));
    let f = |n: u8| replica::keys::Key {
        code: replica::keys::Code::F(n),
        ctrl: false,
        alt: false,
        shift: false,
    };
    // The server's keys are read again while keys are typed.
    wait_for(any, ws, cx, "the keys bound without a prefix read", {
        let via = via.clone();
        move |_, cx| {
            crate::prefix::ensure(cx, &via);
            crate::prefix::bound(&via, &f(7)) && crate::prefix::bound(&via, &f(8))
        }
    })
    .await;

    // A burst around a bound key: the program gets its keys in order,
    // and not the bound one.
    wait_prompt(any, ws, cx, 0).await;
    press(
        any,
        cx,
        &[
            "e", "c", "h", "o", "space", "k", "t", "1", "f8", "o", "k", "enter",
        ],
    );
    let d = daemon.to_vec();
    wait_for(
        any,
        ws,
        cx,
        "the burst typed in order and the bound key run by tmux",
        move |w, cx| pane_has_line(w, cx, 0, "kt1ok") && name(&d) == "alone",
    )
    .await;

    // A key enters a mode: its name shows in the pane that has the keys.
    let shown =
        |w: &Workspace, cx: &gpui::App| w.pane_shell(0).and_then(|s| s.read(cx).mode_shown.clone());
    press(any, cx, &["f7"]);
    wait_for(any, ws, cx, "the mode's name in the pane", move |w, cx| {
        shown(w, cx).as_deref() == Some("smoke")
    })
    .await;
    // Its key runs, and the mode holds.
    press(any, cx, &["w"]);
    let d = daemon.to_vec();
    wait_for(any, ws, cx, "the mode's key run by tmux", move |w, cx| {
        name(&d) == "moded" && shown(w, cx).as_deref() == Some("smoke")
    })
    .await;
    // Its exit key ends it.
    press(any, cx, &["escape"]);
    wait_for(
        any,
        ws,
        cx,
        "the mode left by its exit key",
        move |w, cx| shown(w, cx).is_none(),
    )
    .await;
    // So does a key it does not bind, which the program is not sent;
    // the keys after it are the program's again.
    wait_prompt(any, ws, cx, 0).await;
    press(
        any,
        cx,
        &[
            "f7", "x", "e", "c", "h", "o", "space", "k", "t", "2", "enter",
        ],
    );
    wait_for(
        any,
        ws,
        cx,
        "the mode left by an unbound key, and the keys after it typed",
        move |w, cx| shown(w, cx).is_none() && pane_has_line(w, cx, 0, "kt2"),
    )
    .await;
    if read(any, ws, cx, |w, cx| pane_has_line(w, cx, 0, "xecho kt2")) == Some(true) {
        fail("a key typed in a mode reached the program");
    }
    for key in [&["-n", "F7"][..], &["-n", "F8"], &["-T", "smoke", "w"]] {
        tmux(daemon, &[&["unbind-key"][..], key].concat());
    }
    tmux(daemon, &["unbind-key", "-T", "smoke", "Escape"]);
    tmux(daemon, &["rename-window", "-t", "%0", &before]);
    println!(
        "smoke: tmux: a key bound without a prefix ran its binding and the keys around it reached the program in order (\"kt1ok\"); a key entered a mode, the pane showed its name (\"smoke\"), its key ran, and Escape and an unbound key left it"
    );
}

/// A harness opened beside the pane from the palette (a shell here)
/// takes focus, and copies and pastes as a terminal pane does.
async fn harness_pane(any: AnyWindowHandle, ws: &WeakEntity<Workspace>, cx: &mut AsyncApp) {
    let panes_now = |w: &Workspace| -> Vec<u32> {
        w.current
            .as_ref()
            .map(|t| t.panes.iter().map(|p| p.id).collect())
            .unwrap_or_default()
    };
    let before = read(any, ws, cx, |w, _| panes_now(w)).unwrap_or_default();
    let _ = cx.update_window(any, |_, window, cx| {
        if let Some(ws) = ws.upgrade() {
            ws.update(cx, |w, cx| {
                w.run_command(crate::palette::Command::OpenHarness, None, window, cx)
            });
        }
    });
    let opened = move |w: &Workspace| panes_now(w).into_iter().find(|p| !before.contains(p));
    let shown = opened.clone();
    wait_long(
        any,
        ws,
        cx,
        "the harness opened beside the pane and focused",
        Duration::from_secs(20),
        move |w, cx| {
            shown(w).is_some_and(|d| {
                w.focused == Some(d)
                    && w.pane_shell(d)
                        .is_some_and(|s| s.read(cx).frame.text_dump().contains('$'))
            })
        },
    )
    .await;
    let pane = read(any, ws, cx, |w, _| opened(w))
        .flatten()
        .unwrap_or_else(|| fail("no harness pane"));
    type_line(any, ws, cx, pane, "clear; echo HARNESS-''OK").await;
    wait_for(any, ws, cx, "the harness pane's line", move |w, cx| {
        pane_has_line(w, cx, pane, "HARNESS-OK")
    })
    .await;
    pause(cx, 200).await;
    let at = cell_of(any, ws, cx, pane, "HARNESS-OK").await;
    dispatch(
        any,
        cx,
        vec![
            down(at(0.1), MouseButton::Left, 1),
            drag_to(at(5.0)),
            drag_to(at(9.9)),
            up(at(9.9), MouseButton::Left, 1),
        ],
    );
    pause(cx, 200).await;
    press(any, cx, &[COPY]);
    wait_for(
        any,
        ws,
        cx,
        "the harness pane's selection copied",
        |_, _| clipboard().as_deref() == Some("HARNESS-OK"),
    )
    .await;
    crate::clip::set_memory("echo HARNESS-''PASTED");
    wait_prompt(any, ws, cx, pane).await;
    press(any, cx, &[PASTE, "enter"]);
    wait_for(
        any,
        ws,
        cx,
        "the paste run in the harness pane",
        move |w, cx| pane_has_line(w, cx, pane, "HARNESS-PASTED"),
    )
    .await;
    // Its program ends: the pane closes as any pane does, and the pane
    // beside it has the keys again.
    wait_prompt(any, ws, cx, pane).await;
    type_line(any, ws, cx, pane, "exit").await;
    wait_long(
        any,
        ws,
        cx,
        "the harness pane closed",
        Duration::from_secs(10),
        move |w, _| !w.panes.contains_key(&pane) && w.focused == Some(0),
    )
    .await;
    println!(
        "smoke: harness pane: the palette's command opened it beside the pane; a drag and {COPY} copied \"HARNESS-OK\"; {PASTE} pasted into its shell, as in a terminal pane"
    );
}

const FORM: &str = r#"schema_version = 1
id = "smoke.form"
version = "0.1.0"
title = "Smoke form"
capabilities = ["messages.publish"]

[view]
type = "form"
source = "none"
submit = "send"
fields = [
  { name = "name", kind = "text" },
  { name = "note", kind = "text" },
  { name = "loud", kind = "toggle" },
]

[commands.send]
key = "Enter"
method = "messages.publish"
params = { topic = "smoke.form", payload = "${form.name}" }
"#;

/// Capture the screen as `NAME.png` in `gate/clipboard` beside the
/// build's own directory, for whoever looks: where the window draws
/// tmux's question is not something its state says. On macOS only, and a
/// capture that cannot be taken fails nothing.
async fn shot(cx: &mut AsyncApp, name: &'static str) {
    let Some(dir) = std::env::current_exe().ok().and_then(|exe| {
        let target = exe.parent()?.parent()?;
        Some(target.join("gate").join("clipboard"))
    }) else {
        return;
    };
    // Drawn first.
    cx.background_executor()
        .timer(Duration::from_millis(300))
        .await;
    let taken = cx
        .background_executor()
        .spawn(async move {
            let path = dir.join(format!("{name}.png"));
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::remove_file(&path);
            if cfg!(target_os = "macos") {
                let _ = std::process::Command::new("screencapture")
                    .arg("-x")
                    .arg(&path)
                    .output();
            }
            path.is_file().then_some(path)
        })
        .await;
    match taken {
        Some(path) => println!("smoke: screen captured to {}", path.display()),
        None => println!("smoke: screen not captured ({name})"),
    }
}

/// A table whose own command is bound to tmux's default prefix key.
const KEYS: &str = r#"schema_version = 1
id = "smoke.keys"
version = "0.1.0"
title = "Smoke keys"
capabilities = ["tmux.topology", "messages.publish"]

[data.windows]
method = "tmux.topology"
path = "windows"

[view]
type = "table"
source = "windows"
row_key = "id"
columns = ["id", "name"]

[commands.mark]
key = "Ctrl-b"
method = "messages.publish"
params = { topic = "smoke.keys", payload = "mark" }
"#;

/// Launch the app package written as `manifest` in a new directory, as
/// the registered app `id` in `session`, holding `grant`: its pane and
/// the directory.
fn launch_app(
    socket: std::path::PathBuf,
    session: u32,
    id: &'static str,
    manifest: &str,
    grant: api::Grant,
) -> (u32, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("dreamer-{id}-{}", std::process::id()));
    let file = dir.join("app.toml");
    if let Err(e) = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&file, manifest)) {
        fail(&format!("could not write the app package: {e}"));
    }
    let termapp = std::env::current_exe()
        .ok()
        .and_then(|e| Some(e.parent()?.join("dreamer-termapp")))
        .filter(|p| p.exists())
        .unwrap_or_else(|| fail("no dreamer-termapp beside dreamer (build it first)"));
    let argv = vec![termapp.display().to_string(), file.display().to_string()];
    let launched = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        rt.block_on(async {
            let c = client::Client::connect(&socket, "smoke")
                .await
                .map_err(|e| e.to_string())?;
            match c
                .call(api::Request::AppsLaunch(api::LaunchApp {
                    app_id: id.into(),
                    grant: Some(grant),
                    argv,
                    session,
                    ..api::LaunchApp::default()
                }))
                .await
            {
                Ok(api::Response::AppsLaunch(l)) => Ok(l.pane),
                Ok(_) => Err("unexpected answer".to_owned()),
                Err(e) => Err(e.to_string()),
            }
        })
    })
    .join()
    .unwrap_or_else(|_| Err("the launch thread panicked".into()));
    let pane = launched.unwrap_or_else(|e| fail(&format!("could not launch the app {id}: {e}")));
    (pane, dir)
}

/// A native app pane: click focuses it, typing and an IME commit go into
/// the focused field, Dreamer's shortcuts still work, Paste and a middle
/// click type into the focused field, Copy takes the field, and the
/// prefix and an arrow move focus to the terminal and back. With the
/// field focused, tmux's prefix is tmux's as in a terminal pane
/// ([`app_prefix`]).
async fn app_pane(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    daemon: &[String],
    cx: &mut AsyncApp,
) {
    let (socket, session) = read(any, ws, cx, |w, _| Some((w.socket.clone(), w.session?)))
        .flatten()
        .unwrap_or_else(|| fail("no session for the app pane"));
    let (pane, dir) = launch_app(
        socket.clone(),
        session,
        "smoke.form",
        FORM,
        api::Grant::default(),
    );
    // Beside the terminal pane, in the window shown.
    tmux(
        daemon,
        &[
            "join-pane",
            "-d",
            "-h",
            "-s",
            &format!("%{pane}"),
            "-t",
            "%0",
        ],
    );
    let form = move |w: &Workspace, cx: &gpui::App| -> Option<(Vec<String>, usize)> {
        match w.panes.get(&pane)? {
            PaneView::App { view, .. } => {
                let shown = view.read(cx).shown.clone()?;
                (shown.link == app_model::Link::Live).then_some((shown.form, shown.focus))
            }
            PaneView::Terminal(_) | PaneView::Web { .. } => None,
        }
    };
    wait_long(
        any,
        ws,
        cx,
        "the form drawn natively in its pane",
        Duration::from_secs(20),
        move |w, cx| form(w, cx).is_some(),
    )
    .await;

    // A click on the pane (its title) focuses it.
    let title = read(any, ws, cx, |w, _| {
        let at = *w.placed().get(&pane)?;
        let origin = w.origin?;
        Some(point(
            origin.x + px(at.left + 8.0),
            origin.y + px(at.top + 6.0),
        ))
    })
    .flatten()
    .unwrap_or_else(|| fail("the app pane has no place on screen"));
    dispatch(
        any,
        cx,
        vec![
            down(title, MouseButton::Left, 1),
            up(title, MouseButton::Left, 1),
        ],
    );
    wait_for(
        any,
        ws,
        cx,
        "the app pane focused by a click",
        move |w, _| w.focused == Some(pane),
    )
    .await;

    // Typing, and an IME composition committed, go into the focused field
    // (once a frame has registered its text input).
    pause(cx, 300).await;
    press(any, cx, &["h", "i"]);
    let _ = cx.update_window(any, |_, window, cx| {
        let view = ws
            .upgrade()
            .and_then(|w| match w.read(cx).panes.get(&pane) {
                Some(PaneView::App { view, .. }) => Some(view.clone()),
                _ => None,
            });
        if let Some(view) = view {
            view.update(cx, |p, cx| {
                p.replace_and_mark_text_in_range(None, "日", None, window, cx);
                p.replace_text_in_range(None, "日本", window, cx);
            });
        }
    });
    wait_for(
        any,
        ws,
        cx,
        "typed text in the form's field",
        move |w, cx| form(w, cx).is_some_and(|(f, _)| f[0] == "hi日本"),
    )
    .await;
    println!(
        "smoke: app pane: a click focused it; typed and IME-committed text reached its field (\"hi日本\")"
    );

    // Dreamer's shortcuts work in an app pane, and focus comes back to it.
    press(any, cx, &[PALETTE]);
    wait_for(any, ws, cx, "the palette over the app pane", |w, _| {
        w.palette.is_some()
    })
    .await;
    press(any, cx, &["escape"]);
    wait_for(
        any,
        ws,
        cx,
        "the palette closed, the app pane focused",
        move |w, _| w.palette.is_none() && w.focused == Some(pane),
    )
    .await;

    // Tab to the next field; Paste and a middle click type into it.
    press(any, cx, &["tab"]);
    wait_for(any, ws, cx, "the second field focused", move |w, cx| {
        form(w, cx).is_some_and(|(_, focus)| focus == 1)
    })
    .await;
    crate::clip::set_memory("pasted\nwords");
    press(any, cx, &[PASTE]);
    wait_for(any, ws, cx, "the paste in the field", move |w, cx| {
        form(w, cx).is_some_and(|(f, _)| f[1] == "pasted words")
    })
    .await;
    tmux(daemon, &["set-buffer", "+MID"]);
    pause(cx, 300).await;
    dispatch(
        any,
        cx,
        vec![
            down(title, MouseButton::Middle, 1),
            up(title, MouseButton::Middle, 1),
        ],
    );
    wait_for(
        any,
        ws,
        cx,
        "the middle-click paste in the field",
        move |w, cx| form(w, cx).is_some_and(|(f, _)| f[1] == "pasted words+MID"),
    )
    .await;
    println!(
        "smoke: app pane: {PALETTE} opened the palette; {PASTE} and a middle click typed into the focused field (\"pasted words+MID\")"
    );

    // Copy takes the focused field, to the clipboard and tmux.
    press(any, cx, &[COPY]);
    let d = daemon.to_vec();
    wait_for(any, ws, cx, "the field copied", move |_, _| {
        clipboard().as_deref() == Some("pasted words+MID")
            && newest_buffer(&d) == "pasted words+MID"
    })
    .await;
    println!(
        "smoke: app pane: {COPY} copied the focused field to the clipboard and tmux's newest buffer"
    );

    // The prefix and an arrow: tmux selects the terminal pane, and focus
    // follows; and back again from the terminal.
    press(any, cx, &["ctrl-b", "left"]);
    wait_for(
        any,
        ws,
        cx,
        "focus on the terminal pane by the keyboard",
        |w, _| w.focused == Some(0),
    )
    .await;
    press(any, cx, &["ctrl-b", "right"]);
    wait_for(
        any,
        ws,
        cx,
        "focus back on the app pane by the keyboard",
        move |w, _| w.focused == Some(pane),
    )
    .await;
    println!("smoke: app pane: the prefix and an arrow moved focus to the terminal pane and back");
    app_prefix(any, ws, daemon, cx, pane).await;
    tmux(daemon, &["kill-pane", "-t", &format!("%{pane}")]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// tmux's prefix in the app pane `pane`, whose second field has the keys
/// and holds `pasted words+MID`: the key after the prefix runs tmux's
/// binding and is never typed into the field; a binding that asks is
/// asked in the pane and answered there; what tmux says about a key shows
/// in the pane; and the prefix twice gives the app one Ctrl-b, which runs
/// the form's `mark` command.
async fn app_prefix(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    daemon: &[String],
    cx: &mut AsyncApp,
    pane: u32,
) {
    const FIELD: &str = "pasted words+MID";
    fn panel<'a>(
        w: &'a Workspace,
        cx: &'a gpui::App,
        pane: u32,
    ) -> Option<&'a crate::panel::AppPanel> {
        match w.panes.get(&pane)? {
            PaneView::App { view, .. } => Some(view.read(cx)),
            PaneView::Terminal(_) | PaneView::Web { .. } => None,
        }
    }
    // The app as the desktop shows it: its fields, and its status line.
    let field = move |w: &Workspace, cx: &gpui::App| {
        panel(w, cx, pane)?
            .shown
            .as_ref()
            .map(|a| a.form[1].clone())
    };
    // The question is the window's, at the bottom as from a terminal
    // pane, while the app pane that had the keys answers it.
    let asking = move |w: &Workspace, cx: &gpui::App| {
        panel(w, cx, pane)?.ask.as_ref()?;
        w.question(cx).filter(|(_, top)| !top).map(|(text, _)| text)
    };
    // What tmux said about a key typed in the app pane, as the window
    // shows it.
    let notice = move |w: &Workspace, cx: &gpui::App| {
        panel(w, cx, pane)?.notice.as_ref()?;
        w.said(cx)
    };
    let name = |daemon: &[String]| {
        let target = format!("%{pane}");
        tmux_output(
            daemon,
            &["display-message", "-p", "-t", &target, "#{window_name}"],
        )
        .trim()
        .to_owned()
    };

    // A key after the prefix: tmux zooms the pane and unzooms it, and the
    // field does not get the `z`.
    press(any, cx, &["ctrl-b", "z"]);
    wait_for(
        any,
        ws,
        cx,
        "the app pane zoomed by the prefix and z",
        move |w, _| w.zoomed() && w.focused == Some(pane),
    )
    .await;
    press(any, cx, &["ctrl-b", "z"]);
    wait_for(
        any,
        ws,
        cx,
        "the app pane unzoomed by the prefix and z",
        move |w, cx| {
            !w.zoomed() && w.focused == Some(pane) && field(w, cx).as_deref() == Some(FIELD)
        },
    )
    .await;

    // A binding that asks: the question shows in the app pane, starting
    // from the window's name, and the keys answer it.
    let before = name(daemon);
    press(any, cx, &["ctrl-b", ","]);
    let want = format!("(rename-window) {before}\u{2588}");
    wait_for(
        any,
        ws,
        cx,
        "the rename prompt in the app pane",
        move |w, cx| asking(w, cx).as_deref() == Some(want.as_str()),
    )
    .await;
    press(any, cx, &["escape"]);
    wait_for(
        any,
        ws,
        cx,
        "the app pane's prompt closed by Escape",
        move |w, cx| asking(w, cx).is_none(),
    )
    .await;
    if name(daemon) != before {
        fail("Escape in the app pane's rename prompt renamed the window");
    }
    // The keys leaving the pane end its question, as Escape does.
    press(any, cx, &["ctrl-b", ","]);
    let want = format!("(rename-window) {before}\u{2588}");
    wait_for(
        any,
        ws,
        cx,
        "the rename prompt again, before the keys leave the pane",
        move |w, cx| asking(w, cx).as_deref() == Some(want.as_str()),
    )
    .await;
    // As it is drawn, asked from the app pane, for whoever looks.
    shot(cx, "question-app-pane").await;
    tmux(daemon, &["select-pane", "-t", "%0"]);
    wait_for(
        any,
        ws,
        cx,
        "the question over once another pane has the keys",
        move |w, cx| w.focused == Some(0) && w.question(cx).is_none(),
    )
    .await;
    // The same question from the terminal pane beside it, in the same
    // place.
    press(any, cx, &["ctrl-b", ","]);
    let want = format!("(rename-window) {before}\u{2588}");
    wait_for(
        any,
        ws,
        cx,
        "the rename prompt asked from the terminal pane beside the app",
        move |w, cx| {
            w.pane_shell(0).is_some_and(|s| s.read(cx).ask.is_some())
                && w.question(cx) == Some((want.clone(), false))
        },
    )
    .await;
    shot(cx, "question-terminal-pane").await;
    press(any, cx, &["escape"]);
    wait_for(
        any,
        ws,
        cx,
        "the terminal pane's question closed",
        |w, cx| w.question(cx).is_none(),
    )
    .await;
    tmux(daemon, &["select-pane", "-t", &format!("%{pane}")]);
    wait_for(any, ws, cx, "the app pane focused again", move |w, cx| {
        w.focused == Some(pane) && w.question(cx).is_none()
    })
    .await;
    if name(daemon) != before {
        fail("a question left unanswered renamed the window");
    }
    // Typed without a pause, before the question is back from tmux.
    press(
        any,
        cx,
        &["ctrl-b", ",", "ctrl-u", "f", "o", "r", "m", "s", "enter"],
    );
    let d = daemon.to_vec();
    wait_for(
        any,
        ws,
        cx,
        "the window renamed from the app pane",
        move |w, cx| name(&d) == "forms" && asking(w, cx).is_none(),
    )
    .await;
    if read(any, ws, cx, field).flatten().as_deref() != Some(FIELD) {
        fail("the answer to tmux's question was typed into the app's field");
    }
    tmux(
        daemon,
        &["rename-window", "-t", &format!("%{pane}"), &before],
    );
    println!(
        "smoke: app pane: the prefix and z zoomed and unzoomed it, and the prefix and , asked in the pane and renamed the window; the focused field got none of those keys"
    );

    // What tmux says about a key shows in the pane: its answer to a
    // command, why a menu does nothing, and that there is no copy mode.
    press(any, cx, &["ctrl-b", ":"]);
    wait_for(
        any,
        ws,
        cx,
        "tmux's command prompt in the app pane",
        move |w, cx| asking(w, cx).as_deref() == Some(":\u{2588}"),
    )
    .await;
    let mut keys: Vec<&'static str> = "display-message"
        .chars()
        .map(|c| match c {
            '-' => "-",
            c => &*Box::leak(c.to_string().into_boxed_str()),
        })
        .collect();
    keys.extend(["space", "h", "i", "enter"]);
    press(any, cx, &keys);
    wait_for(
        any,
        ws,
        cx,
        "tmux's message as a notice in the app pane",
        move |w, cx| notice(w, cx).as_deref() == Some("hi"),
    )
    .await;
    shot(cx, "said-app-pane").await;
    press(any, cx, &["ctrl-b", "<"]);
    wait_for(
        any,
        ws,
        cx,
        "a notice for a menu binding in the app pane",
        move |w, cx| notice(w, cx).is_some_and(|n| n.contains("a tmux menu")),
    )
    .await;
    press(any, cx, &["ctrl-b", "["]);
    wait_for(
        any,
        ws,
        cx,
        "a notice that an app pane has no copy mode",
        move |w, cx| notice(w, cx).is_some_and(|n| n.contains("no copy mode")),
    )
    .await;
    if read(any, ws, cx, field).flatten().as_deref() != Some(FIELD) {
        fail("a key typed at tmux reached the app's field");
    }
    println!(
        "smoke: app pane: the prefix and : ran a command and showed tmux's answer; a menu binding and copy mode said why they do nothing"
    );

    // The prefix twice: tmux's own binding for it (`send-prefix`) types
    // one prefix key into the pane, and the app gets it as its Ctrl-b. A
    // form takes no such key, so this is a table beside it whose own
    // command is bound to Ctrl-b.
    let (socket, session) = read(any, ws, cx, |w, _| Some((w.socket.clone(), w.session?)))
        .flatten()
        .unwrap_or_else(|| fail("no session for the second app pane"));
    // Its rows are tmux's windows, which its grant lets it read.
    let grant = api::Grant {
        methods: vec!["tmux.topology".into(), "messages.publish".into()],
        all_panes: true,
        ..api::Grant::default()
    };
    let (keys, dir) = launch_app(socket, session, "smoke.keys", KEYS, grant);
    tmux(
        daemon,
        &[
            "join-pane",
            "-d",
            "-v",
            "-s",
            &format!("%{keys}"),
            "-t",
            &format!("%{pane}"),
        ],
    );
    let status = move |w: &Workspace, cx: &gpui::App| {
        let shown = panel(w, cx, keys)?.shown.as_ref()?;
        (shown.link == app_model::Link::Live).then(|| shown.status.clone().unwrap_or_default())
    };
    wait_long(
        any,
        ws,
        cx,
        "the table drawn natively in its pane",
        Duration::from_secs(20),
        move |w, cx| status(w, cx).is_some(),
    )
    .await;
    tmux(daemon, &["select-pane", "-t", &format!("%{keys}")]);
    wait_for(any, ws, cx, "the table's pane focused", move |w, _| {
        w.focused == Some(keys)
    })
    .await;
    if read(any, ws, cx, status)
        .flatten()
        .is_some_and(|s| s.starts_with("mark"))
    {
        fail("the app ran its Ctrl-b command before the prefix was pressed twice");
    }
    press(any, cx, &["ctrl-b", "ctrl-b"]);
    wait_for(
        any,
        ws,
        cx,
        "the app's Ctrl-b command run by the prefix pressed twice",
        move |w, cx| status(w, cx).is_some_and(|s| s.starts_with("mark")),
    )
    .await;
    println!(
        "smoke: app pane: the prefix twice gave an app one Ctrl-b, which ran the command it binds to that key"
    );
    tmux(daemon, &["select-pane", "-t", &format!("%{pane}")]);
    tmux(daemon, &["kill-pane", "-t", &format!("%{keys}")]);
    let _ = std::fs::remove_dir_all(&dir);
    wait_for(
        any,
        ws,
        cx,
        "the form's pane focused again, the table's closed",
        move |w, _| w.focused == Some(pane) && !w.panes.contains_key(&keys),
    )
    .await;
    if read(any, ws, cx, field).flatten().as_deref() != Some(FIELD) {
        fail("the form's field changed while another app had the keys");
    }

    // The same with no input focused: on the form's toggle, which a key
    // would flip or leave.
    let toggle = move |w: &Workspace, cx: &gpui::App| {
        panel(w, cx, pane)?
            .shown
            .as_ref()
            .map(|a| (a.focus, a.form[2].clone()))
    };
    press(any, cx, &["tab"]);
    wait_for(any, ws, cx, "the form's toggle focused", move |w, cx| {
        toggle(w, cx).is_some_and(|(focus, _)| focus == 2)
    })
    .await;
    let unflipped = read(any, ws, cx, toggle).flatten();
    press(any, cx, &["ctrl-b", "z"]);
    wait_for(
        any,
        ws,
        cx,
        "the app pane zoomed by the prefix and z, its toggle focused",
        move |w, _| w.zoomed() && w.focused == Some(pane),
    )
    .await;
    press(any, cx, &["ctrl-b", "z"]);
    wait_for(
        any,
        ws,
        cx,
        "the app pane unzoomed by the prefix and z, its toggle focused",
        move |w, _| !w.zoomed() && w.focused == Some(pane),
    )
    .await;
    if read(any, ws, cx, toggle).flatten() != unflipped {
        fail("a key after the prefix reached the app's toggle");
    }
    println!(
        "smoke: app pane: with a toggle focused in place of an input, the prefix and z zoomed and unzoomed the pane"
    );
}
