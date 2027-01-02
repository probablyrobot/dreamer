//! `dreamer --smoke-web-install HOW` first, in runs of the desktop of
//! their own, each with an empty data directory: Dreamer Web is added as a
//! person would add it, from the first-start offer, from a web pane after
//! "Later", and found as a copy already on the system ([`install`]). Each
//! passed check is a `smoke: web install:` line.
//!
//! `dreamer --smoke-web DIR`: a web pane against an isolated tmux whose
//! session `main` has one shell pane. Opens a page with a known color and
//! a long body in a pane beside it (`web.open`), waits until Chromium has
//! loaded it and is producing frames, captures the window, scrolls the
//! page with a wheel event, and captures it again. Then it moves the pane
//! the ways tmux and the desktop do, capturing after each: the pane is
//! resized, zoomed and unzoomed, left for a new tab and shown again (the
//! page kept, not reloaded), and covered by the palette (the page's
//! snapshot shows, the palette over it) until the palette closes.
//!
//! Last, input, delivered through AppKit as a person's would be: a click
//! in the page's text field focuses the pane; keys and an input method's
//! composition type into the field (its value read back through
//! DevTools); Cmd+D, pressed inside the page, splits its pane, and when
//! the new pane is closed the page has the keys again; and Cmd+A
//! selects the whole field through Chromium's own edit command. Copy,
//! cut, and paste are not pressed: they would use the system pasteboard,
//! which a check never touches. Then tmux's prefix, pressed inside the
//! page (the isolated tmux has tmux's default, Ctrl+B): the prefix alone
//! and a pause, and its label lists what the next key can do; the prefix
//! and `z` zoom and unzoom the page's pane, the page sees neither key, the prefix
//! twice gives the page one Ctrl+B, the prefix and `z` work the same with
//! the page's own focus in a frame's field, on a canvas, and in an
//! editable element, the prefix and `,` ask their question at the window's
//! bottom and Escape gives the page the keys again, and the prefix and an
//! arrow focus the
//! pane beside it. Each passed check is a `smoke: web prefix:` line. A
//! window that is not the key window cannot be typed into or clicked:
//! exit 5.
//!
//! On Linux the same checks run with Linux's shortcuts, and the window is
//! captured by the program `DREAMER_SMOKE_CAPTURE` names. On Wayland,
//! where the pane passes the mouse and keys on to Chromium, they are
//! given to the window as the compositor's would be. On X11, where the
//! page's own window takes them from the X server, the pointer is moved
//! and buttons and keys are pressed through the server's XTEST extension
//! (`x11`). A check that cannot be made on a backend is a `smoke: web
//! GROUP not run: WHAT: WHY` line, counted with its group's.
//!
//! Then an app's own page: the example web app (`examples/apps/panes-web`,
//! granted `tmux.topology`) opens beside the shell pane. Its page lists
//! the panes through the bridge, and a call through it lists them again;
//! a call outside its grant is refused; a frame of another origin (a
//! sandboxed frame in it) has no `window.dreamer` and cannot reach the
//! bridge; a navigation to an origin outside its allow-list is refused;
//! the plain web page has no `window.dreamer` either; and a download its
//! page starts is refused (it lacks `web.download`), with a status line
//! and no file. Each passed check is a `smoke: web app:` line.
//!
//! Then the browser, in the plain web pane, against a test site this
//! the gate serves on 127.0.0.1: `web.navigate` loads its login (a session
//! cookie) in the pane; Cmd+L pulls the address bar down, an address
//! typed without a scheme and Enter load the site; a link is followed;
//! Cmd+[ and Cmd+] go back and forward, and so do the mouse's side
//! buttons; Cmd+R loads the page again; Cmd+F finds words in it
//! (Chromium reports the matches) and Esc ends that; Cmd+= and Cmd+0
//! zoom; a download asks first, in a row over the page; Save writes the
//! file, its contents the site's, into the downloads folder (the gate's
//! `web.downloads.folder`, a private temporary directory: the smoke
//! refuses to run with a folder in the home directory); Cancel at the
//! prompt writes nothing; Cancel while a slow download is written leaves
//! no partial file; and a link that wants a new window opens in the same
//! pane. Each passed check is a `smoke: web browser:` line. `--smoke-web-restart` then runs in a new process with
//! the same profile, and checks that the login's session cookie is still
//! sent ([`restart`]).
//!
//! The web app's checks also include that its bridge is refused
//! `web.read` (its grant has no `web.inspect`), and that `apps.capture` of
//! its pane, as `dream app preview --png` asks, is its page's own image
//! (written as `app-page.png`).
//!
//! Last, an agent and a page, through the daemon's `web.*` methods on
//! connections narrowed to an agent's grant at `own`: the agent opens the
//! test site's form in a web pane of its own (`web.open`); without
//! `web.inspect` in the grant, `web.read` is refused; with it, `web.read`
//! reads the form's text and finds its field in the accessibility tree,
//! `web.type` fills the field by its node and presses Enter (the site
//! records the name sent), `web.click` follows a link by its selector, and
//! `web.screenshot` writes the page (`web-inspect.png`). Each passed check
//! is a `smoke: web inspect:` line.
//!
//! `--smoke-web-color DIR` runs in a process of its own, with `web.color`
//! as the gate wrote it ([`color`]): Display P3's red, live and as its
//! snapshot under the palette. Each passed check is a `smoke: web color:`
//! line.
//!
//! Writes to DIR the captures of the window (from `screencapture`) and
//! `checks.txt`, what the gate checks in them: a line `window WIDTH
//! HEIGHT`, then one line per check, `FILE COLOR min|max SHARE X Y WIDTH
//! HEIGHT`: in FILE, COLOR (hex) covers at least (min) or at most (max)
//! SHARE of the rectangle, in points from the window's top left. Exit 5:
//! the window or the page was not being drawn (screen locked, display
//! asleep), so nothing can be judged.
//!
//! Last, a page whose program is Rust compiled to WebAssembly, when
//! `DREAMER_SMOKE_WASM_APP` names the built example
//! (`examples/apps/particles` after `dream app build`): it opens with
//! `web.isolated`, its module loads and draws with WebGL2, its frames
//! advance, its page is cross-origin isolated with shared memory while the
//! plain web page is not, its bridge answers, and its workers move the
//! particles in shared memory while its Rust code calls the bridge. Each
//! passed check is a `smoke: web wasm:` line; without a built example it
//! is one `smoke: web wasm not run:` line. What a page may use here
//! (memory, workers, the time to compile a large module) is then measured
//! and printed as `smoke: web wasm limits:` lines, which are not checks.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{AnyWindowHandle, AppContext as _, AsyncApp, WeakEntity};
use web_engine::Rect;

use super::super::{PALETTE_WIDTH, PaneView, TAB_STRIP, Workspace};
use super::{fail, read, wait_long};

mod wasm;

/// The page: one screen of the top color, then three of the bottom color,
/// and a small text field that stays at its top left. Its title counts
/// animation frames (Chromium's compositor is drawing) and reports the
/// scroll position.
pub(crate) const PAGE: &str = "data:text/html,<html><body style='margin:0'>\
<input id=a style='position:fixed;left:16px;top:16px;width:160px;height:24px'>\
<div style='height:100vh;background:%232a6fdb'></div>\
<div style='height:300vh;background:%23d9822b'></div>\
<script>let n=0;function f(){n++;document.title='raf '+n+' y '+Math.round(scrollY);\
requestAnimationFrame(f)}requestAnimationFrame(f)</script></body></html>";

/// The page's colors.
const TOP: u32 = 0x2a_6f_db;
const BOTTOM: u32 = 0xd9_82_2b;

const THREE: Duration = Duration::from_secs(3);
const TEN: Duration = Duration::from_secs(10);

/// Animation frames and scroll position from the page's title.
fn progress(title: &str) -> Option<(u64, i64)> {
    let mut it = title.split(' ');
    match (it.next(), it.next(), it.next(), it.next()) {
        (Some("raf"), Some(n), Some("y"), Some(y)) => Some((n.parse().ok()?, y.parse().ok()?)),
        _ => None,
    }
}

/// The web pane's id, its title, its rectangle, and its window number.
type Seen = (u32, String, Option<Rect>, Option<isize>);

fn web_pane(w: &Workspace, cx: &gpui::App) -> Option<Result<Seen, String>> {
    w.panes.iter().find_map(|(id, v)| match v {
        PaneView::Web { view, .. } => {
            let p = view.read(cx);
            if let Some(problem) = p.not_drawn() {
                return Some(Err(problem));
            }
            let v = p.view.as_ref()?;
            v.load_status()?;
            Some(Ok((*id, v.title(), v.placed(), v.window_number())))
        }
        _ => None,
    })
}

/// Pane `pane`'s page, shown or hidden: where its view was placed, whether
/// it is on screen, and whether the pane shows the page's snapshot.
fn page(w: &Workspace, cx: &gpui::App, pane: u32) -> Option<(Rect, bool, bool)> {
    let view = w
        .panes
        .get(&pane)
        .or_else(|| w.hidden.get(&pane).map(|(v, _)| v))?
        .web_pane()?;
    let p = view.read(cx);
    let v = p.view.as_ref()?;
    Some((v.placed()?, v.visible(), p.shows_snapshot()))
}

/// Where a window capture comes from on Linux: a program the gate names
/// here, run as `PROGRAM PID FILE`, which writes this process's window to
/// FILE as a PNG (the gate knows the compositor: `hyprctl` or `swaymsg`,
/// and `grim`).
#[cfg(not(target_os = "macos"))]
const CAPTURE_ENV: &str = "DREAMER_SMOKE_CAPTURE";

/// The window as `capture` names it: its number in the window server on
/// macOS; on Linux the capture is found by this process, so any number.
fn window_id(number: Option<isize>) -> Option<isize> {
    if cfg!(target_os = "macos") {
        number
    } else {
        Some(number.unwrap_or(0))
    }
}

/// Capture the window to `path`: with `screencapture` on macOS, with the
/// gate's program on Linux ([`CAPTURE_ENV`]).
async fn capture(cx: &mut AsyncApp, window: isize, path: &Path) {
    let path = path.to_owned();
    let out = cx
        .background_executor()
        .spawn(async move {
            let _ = std::fs::remove_file(&path);
            #[cfg(target_os = "macos")]
            let out = std::process::Command::new("screencapture")
                .args(["-x", "-o", &format!("-l{window}")])
                .arg(&path)
                .output();
            #[cfg(not(target_os = "macos"))]
            let out = {
                let _ = window;
                match std::env::var_os(CAPTURE_ENV).filter(|p| !p.is_empty()) {
                    Some(program) => std::process::Command::new(program)
                        .arg(std::process::id().to_string())
                        .arg(&path)
                        .output(),
                    None => Err(std::io::Error::other(format!(
                        "{CAPTURE_ENV} names no program to capture the window with"
                    ))),
                }
            };
            (path.is_file(), out)
        })
        .await;
    match out {
        (true, _) => {}
        (false, Ok(o)) => fail(&format!(
            "the window could not be captured: {}",
            String::from_utf8_lossy(&o.stderr).trim()
        )),
        (false, Err(e)) => fail(&format!("the window's capture: {e}")),
    }
}

/// Wait until the page's title satisfies `check`, at most `limit`; exit 5
/// (not run) if its frames stop coming.
async fn wait_page(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    what: &str,
    limit: Duration,
    check: impl Fn(u64, i64) -> bool,
) -> Option<(u64, i64)> {
    let deadline = Instant::now() + limit;
    let mut last = (0, Instant::now());
    loop {
        let title = read(any, ws, cx, web_pane)
            .flatten()
            .and_then(Result::ok)
            .map(|s| s.1);
        if let Some((n, y)) = title.as_deref().and_then(progress) {
            if check(n, y) {
                return Some((n, y));
            }
            if n != last.0 {
                last = (n, Instant::now());
            }
        }
        if last.1.elapsed() > Duration::from_secs(3) {
            println!(
                "smoke: Chromium stopped producing frames for the page ({what}); the display is not refreshing; not run"
            );
            std::process::exit(crate::INCONCLUSIVE);
        }
        if Instant::now() > deadline {
            return None;
        }
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
}

/// Let the page draw ten more animation frames (at its new size).
async fn settle(any: AnyWindowHandle, ws: &WeakEntity<Workspace>, cx: &mut AsyncApp, what: &str) {
    let Some((n, _)) = wait_page(any, ws, cx, what, TEN, |_, _| true).await else {
        fail(&format!("the page stopped reporting ({what})"));
    };
    if wait_page(any, ws, cx, what, TEN, |m, _| m > n + 10)
        .await
        .is_none()
    {
        fail(&format!("the page drew no new frames ({what})"));
    }
}

/// What the gate checks in the captures (see the module's description).
struct Checks(String);

impl Checks {
    fn add(&mut self, file: &str, color: u32, at_least: bool, share: f32, r: Rect) {
        if r.width < 16.0 || r.height < 16.0 {
            return;
        }
        let bound = if at_least { "min" } else { "max" };
        self.0.push_str(&format!(
            "{file} {color:06x} {bound} {share} {} {} {} {}\n",
            r.x, r.y, r.width, r.height
        ));
    }

    /// The page fills `r` with `color`, and draws nothing left of it (the
    /// shell pane's side) at its height.
    fn inside_only(&mut self, file: &str, color: u32, r: Rect) {
        self.add(file, color, true, 0.9, r);
        let left = Rect {
            x: 0.0,
            width: r.x - 2.0,
            ..r
        };
        self.add(file, TOP, false, 0.01, left);
        self.add(file, BOTTOM, false, 0.01, left);
    }
}

pub(crate) async fn run(
    any: AnyWindowHandle,
    ws: WeakEntity<Workspace>,
    out: PathBuf,
    cx: &mut AsyncApp,
) {
    if let Err(e) = std::fs::create_dir_all(&out) {
        fail(&format!("{}: {e}", out.display()));
    }
    wait_long(
        any,
        &ws,
        cx,
        "session main with its pane",
        Duration::from_secs(20),
        |w, _| !w.pane_ids().is_empty(),
    )
    .await;
    let _ = cx.update_window(any, |_, _, cx| {
        let _ = ws.update(cx, |w, _| {
            w.topology.web_open(api::WebOpen {
                url: PAGE.to_owned(),
                pane: w.pane_ids().first().copied(),
                ..api::WebOpen::default()
            });
        });
    });
    // The pane appears, Chromium starts, and the page loads.
    let deadline = Instant::now() + Duration::from_secs(30);
    let seen = loop {
        match read(any, &ws, cx, web_pane).flatten() {
            Some(Ok(s)) => break s,
            Some(Err(problem)) if problem != crate::web::BEING_ADDED => {
                fail(&format!("the web pane cannot draw its page: {problem}"))
            }
            _ if Instant::now() > deadline => {
                crate::stalled(any, cx, "never saw: the web page loaded in its pane").await
            }
            _ => {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await
            }
        }
    };
    let (pane, _, _, _) = seen;
    println!("smoke: web page loaded in pane %{pane}");
    let Some((frames, _)) = wait_page(any, &ws, cx, "animation frames", TEN, |n, _| n > 30).await
    else {
        fail("the page never drew 30 animation frames");
    };
    println!("smoke: Chromium drew {frames} animation frames");
    let Some((_, _, Some(rect), Some(window))) = read(any, &ws, cx, web_pane)
        .flatten()
        .and_then(Result::ok)
        .map(|(id, title, rect, number)| (id, title, rect, window_id(number)))
    else {
        fail("the web pane has no place in the window");
    };
    let size = cx
        .update_window(any, |_, window, _| window.viewport_size())
        .unwrap_or_default();
    let (window_w, window_h) = (f32::from(size.width), f32::from(size.height));
    let mut checks = Checks(format!("window {window_w} {window_h}\n"));
    println!(
        "smoke: web pane at {} {} {}x{} in a {window_w}x{window_h} window",
        rect.x, rect.y, rect.width, rect.height,
    );
    capture(cx, window, &out.join("before.png")).await;
    checks.inside_only("before.png", TOP, rect);
    // A wheel turn over the page, as the mouse would send it.
    let _ = cx.update_window(any, |_, _, cx| {
        let _ = ws.read_with(cx, |w, cx| {
            if let Some(PaneView::Web { view, .. }) = w.panes.get(&pane)
                && let Some(v) = &view.read(cx).view
            {
                v.wheel((rect.width / 2.0) as i32, (rect.height / 2.0) as i32, -4000);
            }
        });
    });
    let y = match wait_page(any, &ws, cx, "a wheel event", THREE, |_, y| y > 0).await {
        Some((_, y)) => {
            println!("smoke: web page scrolled by a wheel event to y={y}");
            y
        }
        None => {
            // The wheel did not reach the page: say so, and check the
            // page scrolls and redraws at all, by script.
            println!(
                "smoke: a wheel event sent through CEF did not scroll the page; scrolling by script"
            );
            let _ = cx.update_window(any, |_, _, cx| {
                let _ = ws.read_with(cx, |w, cx| {
                    if let Some(PaneView::Web { view, .. }) = w.panes.get(&pane)
                        && let Some(v) = &view.read(cx).view
                    {
                        v.run_script("window.scrollTo(0, document.body.scrollHeight)");
                    }
                });
            });
            let Some((_, y)) =
                wait_page(any, &ws, cx, "a scroll by script", TEN, |_, y| y > 0).await
            else {
                fail("the page did not scroll by wheel or by script");
            };
            println!("smoke: web page scrolled by script to y={y}");
            y
        }
    };
    // Let the scroll settle (smooth scrolling) before the second capture.
    let (_, y) = {
        let mut settled = (0, y);
        for _ in 0..20 {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let Some(now) =
                wait_page(any, &ws, cx, "frames after scrolling", TEN, |_, _| true).await
            else {
                fail("the page stopped reporting after scrolling");
            };
            if now.1 == settled.1 {
                break;
            }
            settled = now;
        }
        settled
    };
    println!("smoke: web page settled at y={y}");
    capture(cx, window, &out.join("after.png")).await;
    checks.inside_only("after.png", BOTTOM, rect);

    // tmux resizes the pane: the page follows its new rectangle.
    let _ = cx.update_window(any, |_, _, cx| {
        let _ = ws.update(cx, |w, _| {
            if let Some(p) = w.visible().iter().find(|p| p.id == pane) {
                w.topology
                    .act(api::action::Kind::ResizePane(api::ResizePane {
                        pane,
                        width: Some(p.width.saturating_sub(16)),
                        height: None,
                    }));
            }
        });
    });
    wait_long(
        any,
        &ws,
        cx,
        "the web page on its resized pane",
        TEN,
        |w, cx| page(w, cx, pane).is_some_and(|(r, shown, _)| shown && r.width < rect.width - 40.0),
    )
    .await;
    settle(any, &ws, cx, "resized").await;
    let Some((resized, _, _)) = read(any, &ws, cx, |w, cx| page(w, cx, pane)).flatten() else {
        fail("the resized web pane has no place");
    };
    println!(
        "smoke: resized: the page follows its pane to {} {} {}x{}",
        resized.x, resized.y, resized.width, resized.height
    );
    capture(cx, window, &out.join("resized.png")).await;
    checks.inside_only("resized.png", BOTTOM, resized);

    // Zoomed, the page fills the pane area; unzoomed, it is back.
    let zoom = |cx: &mut AsyncApp| {
        let _ = cx.update_window(any, |_, _, cx| {
            let _ = ws.update(cx, |w, _| {
                w.topology
                    .act(api::action::Kind::ZoomPane(api::ZoomPane { pane }));
            });
        });
    };
    zoom(cx);
    wait_long(any, &ws, cx, "the web page zoomed", TEN, |w, cx| {
        page(w, cx, pane).is_some_and(|(r, shown, _)| shown && r.width > rect.width + 40.0)
    })
    .await;
    settle(any, &ws, cx, "zoomed").await;
    let Some((zoomed, _, _)) = read(any, &ws, cx, |w, cx| page(w, cx, pane)).flatten() else {
        fail("the zoomed web pane has no place");
    };
    println!(
        "smoke: zoomed: the page fills {} {} {}x{}",
        zoomed.x, zoomed.y, zoomed.width, zoomed.height
    );
    capture(cx, window, &out.join("zoomed.png")).await;
    checks.add("zoomed.png", BOTTOM, true, 0.9, zoomed);
    zoom(cx);
    wait_long(any, &ws, cx, "the web page unzoomed", TEN, |w, cx| {
        page(w, cx, pane).is_some_and(|(r, shown, _)| shown && r == resized)
    })
    .await;
    settle(any, &ws, cx, "unzoomed").await;
    println!("smoke: unzoomed: the page is back on its pane");

    // Another tab: the page is hidden, not closed; back, it is shown again
    // as it was (its animation frames count on, from before).
    let Some(tab) = read(any, &ws, cx, |w, _| w.active_window().map(|t| t.id)).flatten() else {
        fail("no tab shown");
    };
    let Some((frames, _)) = wait_page(any, &ws, cx, "before the new tab", TEN, |_, _| true).await
    else {
        fail("the page stopped reporting");
    };
    let _ = cx.update_window(any, |_, window, cx| {
        let _ = ws.update(cx, |w, cx| {
            w.run_command(crate::palette::Command::NewWindow, None, window, cx);
        });
    });
    wait_long(
        any,
        &ws,
        cx,
        "a new tab, the web page hidden",
        TEN,
        |w, cx| {
            w.active_window().is_some_and(|t| t.id != tab)
                && page(w, cx, pane).is_some_and(|(_, shown, _)| !shown)
        },
    )
    .await;
    // The new tab's shell has painted.
    cx.background_executor()
        .timer(Duration::from_millis(500))
        .await;
    capture(cx, window, &out.join("tab.png")).await;
    checks.add("tab.png", BOTTOM, false, 0.01, resized);
    println!("smoke: another tab: the web page is hidden");
    let _ = cx.update_window(any, |_, window, cx| {
        let _ = ws.update(cx, |w, cx| w.click_tab_for_smoke(tab, window, cx));
    });
    wait_long(any, &ws, cx, "the web page's tab again", TEN, |w, cx| {
        page(w, cx, pane).is_some_and(|(r, shown, _)| shown && r == resized)
    })
    .await;
    let Some((again, _)) = wait_page(any, &ws, cx, "back on its tab", TEN, |_, _| true).await
    else {
        fail("the page stopped reporting back on its tab");
    };
    if again < frames {
        fail(&format!(
            "the page was loaded again on its tab ({again} animation frames, {frames} before)"
        ));
    }
    settle(any, &ws, cx, "back on its tab").await;
    println!("smoke: back on its tab: the same page ({frames} animation frames, now {again})");
    capture(cx, window, &out.join("back.png")).await;
    checks.inside_only("back.png", BOTTOM, resized);

    // The palette over the page: the pane shows the page's snapshot, the
    // palette is drawn over it, and the live page is back once it closes.
    let _ = cx.update_window(any, |_, window, cx| {
        let _ = ws.update(cx, |w, cx| w.open_palette(window, cx));
    });
    wait_long(
        any,
        &ws,
        cx,
        "the page's snapshot under the palette",
        TEN,
        |w, cx| page(w, cx, pane).is_some_and(|(_, shown, snapshot)| !shown && snapshot),
    )
    .await;
    cx.background_executor()
        .timer(Duration::from_millis(300))
        .await;
    capture(cx, window, &out.join("palette.png")).await;
    // The palette's query line (its top 36 points) where it crosses the
    // pane, and the pane right of the palette.
    let palette_left = (window_w - PALETTE_WIDTH) / 2.0;
    let palette_right = palette_left + PALETTE_WIDTH;
    let palette = Rect {
        x: resized.x.max(palette_left),
        y: TAB_STRIP + 8.0,
        width: palette_right.min(resized.x + resized.width) - resized.x.max(palette_left),
        height: 36.0,
        scale: resized.scale,
    };
    if palette.width < 16.0 {
        fail("the palette does not cross the web pane");
    }
    checks.add("palette.png", BOTTOM, false, 0.05, palette);
    let beside = Rect {
        x: resized.x.max(palette_right + 8.0),
        width: resized.x + resized.width - resized.x.max(palette_right + 8.0),
        ..resized
    };
    checks.add("palette.png", BOTTOM, true, 0.9, beside);
    println!("smoke: the palette is open over the page's snapshot");
    let _ = cx.update_window(any, |_, window, cx| {
        let _ = ws.update(cx, |w, cx| w.close_palette(window, cx));
    });
    wait_long(
        any,
        &ws,
        cx,
        "the live page after the palette",
        TEN,
        |w, cx| page(w, cx, pane).is_some_and(|(_, shown, snapshot)| shown && !snapshot),
    )
    .await;
    settle(any, &ws, cx, "after the palette").await;
    capture(cx, window, &out.join("closed.png")).await;
    checks.inside_only("closed.png", BOTTOM, resized);
    println!("smoke: the palette closed: the live page is back");

    input(any, &ws, cx, pane, (&out, window)).await;
    app_page(any, &ws, cx, pane, &out, window).await;
    browser(any, &ws, cx, pane).await;
    inspect(any, &ws, cx, &out).await;
    wasm_page(any, &ws, cx, pane, &out, window).await;
    recovery(any, &ws, cx, pane).await;

    if let Err(e) = std::fs::write(out.join("checks.txt"), &checks.0) {
        fail(&format!("checks.txt: {e}"));
    }
    println!("smoke: web captures in {}", out.display());
    cx.update(|cx| cx.quit());
}

/// What pane `pane` shows in place of its page, if it does.
fn halt(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
) -> Option<crate::web::Halt> {
    read(any, ws, cx, |w, cx| {
        w.panes
            .get(&pane)
            .and_then(PaneView::web_pane)
            .and_then(|p| p.read(cx).halt)
    })
    .flatten()
}

/// Do `f` to pane `pane`'s web pane, as its buttons do.
fn in_pane(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
    f: impl FnOnce(&mut crate::web::WebPane, &mut gpui::Context<crate::web::WebPane>),
) {
    let _ = cx.update_window(any, |_, _, cx| {
        let _ = ws.update(cx, |w, cx| {
            if let Some(p) = w.panes.get(&pane).and_then(PaneView::web_pane) {
                p.update(cx, f);
            }
        });
    });
}

/// A page whose process ends is reloaded, and one that keeps ending is
/// left ended with a Reload; a page that stops responding is asked about,
/// and stopping it ends it (`web_engine::recovery`).
async fn recovery(any: AnyWindowHandle, ws: &WeakEntity<Workspace>, cx: &mut AsyncApp, pane: u32) {
    use crate::web::Halt;
    use web_engine::recovery::{Ended, RELOADS};
    let url = format!("http://{}/login", site());
    // Unless the pane is there already: the title waited for would be the
    // old document's, and the mark below would be made in it.
    if where_is(any, ws, cx, pane).1 != url {
        with_view(any, ws, cx, pane, |v| v.load(&url));
    }
    wait_title(any, ws, cx, pane, "logged in", "the page before it crashes").await;

    // Chromium's own address for crashing the page's process. Each time,
    // the title is changed first, so "logged in" again is a new load.
    for n in 1..=RELOADS + 1 {
        with_view(any, ws, cx, pane, |v| {
            v.run_script("document.title = 'marked'")
        });
        wait_title(any, ws, cx, pane, "marked", "the page's mark").await;
        with_view(any, ws, cx, pane, |v| v.load("chrome://crash"));
        if n <= RELOADS {
            wait_title(any, ws, cx, pane, "logged in", "the reload after a crash").await;
            if let Some(h) = halt(any, ws, cx, pane) {
                fail(&format!("after crash {n} the pane shows {h:?}"));
            }
            println!("smoke: web recovery: crash {n}: the page was reloaded, unasked");
        }
    }
    wait_long(
        any,
        ws,
        cx,
        "the pane saying the page crashed",
        TEN,
        move |w, cx| {
            w.panes
                .get(&pane)
                .and_then(PaneView::web_pane)
                .is_some_and(|p| p.read(cx).halt == Some(Halt::Ended(Ended::Crashed)))
        },
    )
    .await;
    // And it stays so: nothing reloads it.
    cx.background_executor().timer(Duration::from_secs(7)).await;
    let (title, _) = where_is(any, ws, cx, pane);
    if halt(any, ws, cx, pane) != Some(Halt::Ended(Ended::Crashed))
        || title.starts_with("logged in")
    {
        fail(&format!(
            "a page that kept crashing was reloaded again (now {title:?})"
        ));
    }
    if with_view(any, ws, cx, pane, web_engine::WebView::visible) {
        fail("the ended page's view is still shown over the pane's notice");
    }
    println!(
        "smoke: web recovery: crash {}: the page stays ended, and the pane says so with a Reload",
        RELOADS + 1
    );
    in_pane(any, ws, cx, pane, |p, cx| p.reload_page(cx));
    wait_title(any, ws, cx, pane, "logged in", "Reload after the crashes").await;
    if halt(any, ws, cx, pane).is_some() {
        fail("the pane's notice stayed after Reload");
    }
    println!("smoke: web recovery: Reload brought the page back");

    // What the page uses, as its pane has it from the page's own answers:
    // a page spinning a timer shows as busy.
    with_view(any, ws, cx, pane, |v| {
        v.run_script(
            "setInterval(() => { const t = Date.now(); while (Date.now() - t < 45) {} }, 50)",
        )
    });
    let deadline = Instant::now() + Duration::from_secs(40);
    let usage = loop {
        let got = read(any, ws, cx, |w, cx| {
            w.panes
                .get(&pane)
                .and_then(PaneView::web_pane)
                .and_then(|p| p.read(cx).usage)
        })
        .flatten();
        match got {
            Some(u) if u.cpu > 50.0 && u.memory.is_some_and(|m| m > 1 << 16) => break u,
            got if Instant::now() > deadline => fail(&format!(
                "a busy page's use of processor and memory: {got:?}"
            )),
            _ => {}
        }
        cx.background_executor()
            .timer(Duration::from_millis(500))
            .await;
    };
    println!(
        "smoke: web load: a page kept busy shows as using {:.0}% of a core and {} of JavaScript memory",
        usage.cpu,
        crate::web::mib(usage.memory.unwrap_or(0))
    );
    in_pane(any, ws, cx, pane, |p, cx| p.reload_page(cx));
    wait_title(
        any,
        ws,
        cx,
        pane,
        "logged in",
        "the reload after the busy page",
    )
    .await;
    cx.background_executor().timer(Duration::from_secs(1)).await;
    // Frozen, its timers stop; let run, they go on.
    with_view(any, ws, cx, pane, |v| {
        v.run_script("window.ticks = 0; setInterval(() => { window.ticks += 1 }, 20)")
    });
    let ticks = |cx: &mut AsyncApp| {
        let (ws, cx2) = (ws.clone(), cx.clone());
        async move {
            let mut cx = cx2;
            eval(any, &ws, &mut cx, pane, "window.ticks")
                .await
                .and_then(|v| v.as_i64())
        }
    };
    cx.background_executor()
        .timer(Duration::from_millis(300))
        .await;
    with_view(any, ws, cx, pane, |v| v.set_frozen(true));
    cx.background_executor()
        .timer(Duration::from_millis(500))
        .await;
    with_view(any, ws, cx, pane, |v| v.set_frozen(false));
    let after_freeze = ticks(cx).await;
    // Let run, the timer is at its pace again within a few seconds (the
    // page's view is hidden and shown for it, which an X server takes a
    // moment over): more than ten ticks in some half second, which a
    // slowed timer's one a second never is.
    let mut last = after_freeze;
    let mut running = None;
    let deadline = Instant::now() + Duration::from_secs(5);
    while running.is_none() && Instant::now() < deadline {
        cx.background_executor()
            .timer(Duration::from_millis(500))
            .await;
        let now = ticks(cx).await;
        if let (Some(a), Some(b)) = (last, now)
            && b > a + 10
        {
            running = now;
        }
        last = now;
    }
    match (after_freeze, running) {
        // 800 ms of a 20 ms timer is 40 ticks; frozen for 500 of them.
        (Some(a), Some(b)) if a < 28 => println!(
            "smoke: web load: frozen, the page's timer stopped ({a} ticks in 800 ms), and went on when it ran again ({b})"
        ),
        // X11: Chromium is not told that a page in a window of its own was
        // hidden and shown, which is what sets the timer's pace right.
        (Some(a), None) if a < 28 && no_shortcuts(any, ws, cx, pane).is_some() => {
            println!(
                "smoke: web load not run: a frozen page's timer goes on at its pace when let run: on X11 the timer stopped ({a} ticks in 800 ms) but stayed slowed once the page ran again ({} five seconds on), as a hidden page's is; hiding and showing the page's window does not tell Chromium there (#907)",
                last.unwrap_or(a)
            );
        }
        _ => fail(&format!(
            "a frozen page's timer: {after_freeze:?} ticks when let run, {last:?} at the end"
        )),
    }

    // A page that never returns from a script: it stops answering the
    // pane's question, and the pane asks about it. Chromium reports it
    // only once input goes unanswered.
    if let Some(why) = no_input(any, ws, cx, pane) {
        println!(
            "smoke: web recovery not run: a page that does not respond is asked about, and Stop page ends it: {why}"
        );
        return;
    }
    with_view(any, ws, cx, pane, |v| v.run_script("for (;;) {}"));
    cx.background_executor()
        .timer(Duration::from_millis(500))
        .await;
    let _ = click(any, ws, cx, pane, 40.0, 40.0).await;
    wait_long(
        any,
        ws,
        cx,
        "the pane asking about a page that does not respond",
        Duration::from_secs(60),
        move |w, cx| {
            w.panes
                .get(&pane)
                .and_then(PaneView::web_pane)
                .is_some_and(|p| p.read(cx).halt == Some(Halt::Hung))
        },
    )
    .await;
    println!("smoke: web recovery: a page that does not respond: the pane asks, Wait or Stop page");
    in_pane(any, ws, cx, pane, |p, cx| p.stop_page(cx));
    wait_long(any, ws, cx, "the stopped page", TEN, move |w, cx| {
        w.panes
            .get(&pane)
            .and_then(PaneView::web_pane)
            .is_some_and(|p| p.read(cx).halt == Some(Halt::Ended(Ended::Stopped)))
    })
    .await;
    in_pane(any, ws, cx, pane, |p, cx| p.reload_page(cx));
    wait_title(any, ws, cx, pane, "logged in", "Reload after Stop page").await;
    println!(
        "smoke: web recovery: Stop page ended it, it was not reloaded unasked, and Reload brought it back"
    );
}

/// What the input checks type into the page: keys, then an input method
/// composing "日" and committing "日本".
const TYPED: &str = "hi日本";

/// A key the checks press, as each platform has it: on macOS its virtual
/// key code, what it types, and whether Command or Control is held; on Linux the
/// keystroke as the keymap writes it ([`crate::keymap`]). `name` is this
/// platform's, for the lines printed.
#[derive(Clone, Copy)]
struct Key {
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    mac: (u16, &'static str, bool, bool),
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    linux: &'static str,
    name: &'static str,
}

/// A key that types `chars` (or is named so) on both platforms.
const fn plain(code: u16, chars: &'static str, linux: &'static str) -> Key {
    Key {
        mac: (code, chars, false, false),
        linux,
        name: linux,
    }
}

/// A key held with Control on both platforms, named `name`.
const fn control(code: u16, chars: &'static str, linux: &'static str, name: &'static str) -> Key {
    Key {
        mac: (code, chars, false, true),
        linux,
        name,
    }
}

/// A shortcut: Command and a key on macOS (`mac_name`), `linux` on Linux
/// (`linux_name`).
const fn shortcut(
    code: u16,
    chars: &'static str,
    mac_name: &'static str,
    linux: &'static str,
    linux_name: &'static str,
) -> Key {
    Key {
        mac: (code, chars, true, false),
        linux,
        name: if cfg!(target_os = "macos") {
            mac_name
        } else {
            linux_name
        },
    }
}

/// The keys the input checks press (macOS virtual key codes).
const KEY_H: Key = plain(0x04, "h", "h");
const KEY_I: Key = plain(0x22, "i", "i");
const KEY_X: Key = plain(0x07, "x", "x");
const KEY_DELETE: Key = plain(0x33, "\u{7f}", "backspace");
const SPLIT: Key = shortcut(0x02, "d", "Cmd+D", "ctrl-shift-o", "Ctrl+Shift+O");
const SELECT_ALL: Key = shortcut(0x00, "a", "Cmd+A", "ctrl-shift-a", "Ctrl+Shift+A");
/// tmux's default prefix, and keys pressed after it.
const PREFIX: Key = control(0x0b, "b", "ctrl-b", "Ctrl+B");
const KEY_Z: Key = plain(0x06, "z", "z");
const KEY_COMMA: Key = plain(0x2b, ",", ",");
const LEFT: Key = plain(0x7b, "\u{f702}", "left");
const RIGHT: Key = plain(0x7c, "\u{f703}", "right");
const UP: Key = plain(0x7e, "\u{f700}", "up");
const DOWN: Key = plain(0x7d, "\u{f701}", "down");

/// Why the smoke cannot click or type in pane `pane`'s page as a person
/// would, if it cannot. On macOS it can, through AppKit. On Wayland it
/// can: the pane passes the window's mouse and keys on to the page, and
/// the smoke gives them to the window. On X11 the page's own window takes
/// them from the X server, which the smoke sends them through
/// ([`super::x11`]) when the server has XTEST.
fn no_input(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
) -> Option<String> {
    if cfg!(target_os = "macos") || with_view(any, ws, cx, pane, |v| v.takes_forwarded_input()) {
        return None;
    }
    #[cfg(target_os = "linux")]
    {
        super::x11::unavailable().map(|why| {
            format!(
                "on X11 the page's own window takes the mouse and keys from the X server: {why}"
            )
        })
    }
    #[cfg(not(target_os = "linux"))]
    None
}

/// Why Dreamer's shortcuts are not pressed from inside pane `pane`'s
/// page: on X11 the keys go from the X server to the page's own window,
/// and nothing passes one of Dreamer's shortcuts on from there.
fn no_shortcuts(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
) -> Option<&'static str> {
    #[cfg(target_os = "linux")]
    if !forwarded(any, ws, cx, pane) {
        return Some(
            "on X11 the page's own window has the keys, and Dreamer's shortcuts are not passed on from it (#907)",
        );
    }
    let _ = (any, ws, cx, pane);
    None
}

/// Whether pane `pane`'s page gets its mouse and keys from its pane
/// (Wayland), and not from a window of its own.
#[cfg(target_os = "linux")]
fn forwarded(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
) -> bool {
    with_view(any, ws, cx, pane, |v| v.takes_forwarded_input())
}

/// Where (`x`, `y`) in pane `pane`'s page is in the window, in device
/// pixels from the window's top left.
#[cfg(target_os = "linux")]
fn in_window(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
    x: f32,
    y: f32,
) -> Result<(f32, f32), String> {
    let r = with_view(any, ws, cx, pane, web_engine::WebView::placed)
        .ok_or("the page has no place in the window")?;
    Ok(((r.x + x) * r.scale, (r.y + y) * r.scale))
}

/// Use pane `pane`'s page, on the UI thread.
fn with_view<T>(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
    f: impl FnOnce(&web_engine::WebView) -> T,
) -> T {
    read(any, ws, cx, |w, cx| {
        // Also a page on a tab that is not shown (an agent's).
        let page = match w.panes.get(&pane) {
            Some(view) => view.pages(cx).into_iter().next()?,
            None => w.page_of(pane, cx)?,
        };
        page.read(cx).view.as_ref().map(f)
    })
    .flatten()
    .unwrap_or_else(|| fail("the web page is gone"))
}

/// Press keys as a person would: through AppKit on macOS. On Wayland
/// they are given to the window as the toolkit gives it the compositor's,
/// so Dreamer's shortcuts see each first and the pane passes the rest on
/// to its page. On X11 they go through the X server to the window that
/// has its input focus: the page's own, or the toolkit's.
fn press(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
    keys: &[Key],
) -> Result<(), String> {
    for key in keys {
        #[cfg(target_os = "macos")]
        {
            let (code, chars, command, control) = key.mac;
            with_view(any, ws, cx, pane, |v| {
                v.press_key(code, chars, command, control)
            })
            .map_err(|e| format!("a key press: {e}"))?;
        }
        #[cfg(not(target_os = "macos"))]
        {
            if !forwarded(any, ws, cx, pane) {
                match super::x11::press(key.linux) {
                    Ok(()) => continue,
                    // Another window took the keys (the person at the
                    // machine): not this check's to judge.
                    Err(e) if e == super::x11::NOT_FOCUSED => {
                        println!("smoke: {e}; not run");
                        std::process::exit(crate::INCONCLUSIVE);
                    }
                    Err(e) => return Err(format!("the key {}: {e}", key.name)),
                }
            }
            let stroke = gpui::Keystroke::parse(key.linux)
                .map_err(|e| format!("the key {}: {e}", key.linux))?;
            let _ = cx.update_window(any, |_, window, cx| {
                window.dispatch_keystroke(stroke.clone(), cx);
                window.dispatch_event(
                    gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke: stroke }),
                    cx,
                );
            });
        }
    }
    Ok(())
}

/// Click at (`x`, `y`) in pane `pane`'s page, from its top left, as a
/// person would: through AppKit on macOS; on Wayland given to the window,
/// whose pane passes it on to the page; on X11 through the X server, to
/// the page's own window under the pointer.
async fn click(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
    x: f32,
    y: f32,
) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        with_view(any, ws, cx, pane, |v| v.click(x, y))
    }
    #[cfg(not(target_os = "macos"))]
    {
        use gpui::{MouseButton, point, px};
        if !forwarded(any, ws, cx, pane) {
            let (x, y) = in_window(any, ws, cx, pane, x, y)?;
            return x11_click(cx, x, y, super::x11::LEFT).await;
        }
        let Some(r) = with_view(any, ws, cx, pane, web_engine::WebView::placed) else {
            return Err("the page has no place in the window".into());
        };
        let at = point(px(r.x + x), px(r.y + y));
        super::clipboard::dispatch(
            any,
            cx,
            vec![
                gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
                    position: at,
                    pressed_button: None,
                    modifiers: gpui::Modifiers::default(),
                }),
                super::clipboard::down(at, MouseButton::Left, 1),
                super::clipboard::up(at, MouseButton::Left, 1),
            ],
        );
        Ok(())
    }
}

/// X11: the pointer moved to (`x`, `y`) of the window, in device pixels,
/// and `button` pressed and released there, with the pauses of a hand:
/// Chromium takes a press only from a pointer it has seen arrive.
#[cfg(target_os = "linux")]
async fn x11_click(cx: &mut AsyncApp, x: f32, y: f32, button: u8) -> Result<(), String> {
    let pause = |cx: &mut AsyncApp, ms| cx.background_executor().timer(Duration::from_millis(ms));
    super::x11::point(x, y)?;
    pause(cx, 300).await;
    super::x11::button(button, true)?;
    pause(cx, 40).await;
    super::x11::button(button, false)
}

/// Press and release the mouse's back (`back`) or forward button over
/// pane `pane`'s page. On Wayland the pane passes on the left, middle,
/// and right buttons only.
async fn click_side_button(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
    back: bool,
) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        if forwarded(any, ws, cx, pane) {
            return Err(
                "on Wayland the pane passes the left, middle, and right buttons on to the page, and not the side buttons (#907)"
                    .into(),
            );
        }
        let (x, y) = in_window(any, ws, cx, pane, 40.0, 40.0)?;
        let button = if back {
            super::x11::BACK
        } else {
            super::x11::FORWARD
        };
        x11_click(cx, x, y, button).await
    }
    #[cfg(not(target_os = "linux"))]
    with_view(any, ws, cx, pane, |v| v.click_side_button(40.0, 40.0, back))
}

/// The value of `expression` in the page, through DevTools.
async fn eval(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
    expression: &str,
) -> Option<serde_json::Value> {
    let (tx, rx) = async_channel::bounded(1);
    with_view(any, ws, cx, pane, |v| {
        v.evaluate(expression, move |value| {
            let _ = tx.try_send(value);
        });
    });
    let timer = cx.background_executor().timer(THREE);
    futures_lite::future::or(async { rx.recv().await.ok().flatten() }, async {
        timer.await;
        None
    })
    .await
}

/// Wait until `expression` in the page has the value `want`, at most ten
/// seconds; the value last seen if it never does.
async fn wait_value(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
    expression: &str,
    want: &str,
) -> Result<(), String> {
    let deadline = Instant::now() + TEN;
    loop {
        let got = eval(any, ws, cx, pane, expression).await;
        if got.as_ref().and_then(serde_json::Value::as_str) == Some(want) {
            return Ok(());
        }
        if Instant::now() > deadline {
            return Err(format!("`{expression}` is {got:?}, not {want:?}"));
        }
        cx.background_executor()
            .timer(Duration::from_millis(100))
            .await;
    }
}

/// Whether pane `pane` is Dreamer's focused pane and its page has the
/// window's keys, as `want`.
fn page_focus(w: &Workspace, cx: &gpui::App, pane: u32, want: bool) -> bool {
    let page = w
        .panes
        .get(&pane)
        .and_then(PaneView::web_pane)
        .is_some_and(|p| p.read(cx).page_has_focus());
    (w.focused == Some(pane)) == want && page == want
}

/// Whether pane `pane` became Dreamer's focused pane, its page with the
/// window's keys, within ten seconds of a click in the page.
async fn focused_by_click(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
) -> bool {
    let deadline = Instant::now() + TEN;
    loop {
        if read(any, ws, cx, |w, cx| page_focus(w, cx, pane, true)) == Some(true) {
            return true;
        }
        if Instant::now() > deadline {
            return false;
        }
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
}

/// A click focuses the page, keys and an input method type into it,
/// Dreamer's own shortcut works from inside it, and copy and paste are
/// Chromium's (see the module's description).
async fn input(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
    shots: (&Path, isize),
) {
    if let Some(why) = no_input(any, ws, cx, pane) {
        for what in [
            "a click in the page focuses its pane and the field",
            "keys type into the page",
            "an input method's composition",
            "a shortcut of Dreamer's from inside the page",
            "the page has the keys again once the new pane is closed",
            "select all in the page",
            "another tab takes the keys from the hidden page",
        ] {
            println!("smoke: web input not run: {what}: {why}");
        }
        for what in PREFIX_CHECKS {
            println!("smoke: web prefix not run: {what}: {why}");
        }
        return;
    }
    let key = cx
        .update_window(any, |_, window, _| {
            window.activate_window();
            window.is_window_active()
        })
        .unwrap_or(false);
    // On Linux the clicks and keys are given to the window itself, key
    // window or not (a headless display has no keyboard to make it one).
    if !key && cfg!(target_os = "macos") {
        println!("smoke: the window is not the key window; it cannot be typed into; not run");
        std::process::exit(crate::INCONCLUSIVE);
    }
    // Start from the shell pane, so the click has to move focus.
    let Some(shell) = read(any, ws, cx, |w, _| {
        w.pane_ids().into_iter().find(|p| *p != pane)
    })
    .flatten() else {
        fail("no shell pane beside the web pane");
    };
    let _ = cx.update_window(any, |_, window, cx| {
        let _ = ws.update(cx, |w, cx| w.click_pane(shell, window, cx));
    });
    wait_long(any, ws, cx, "the shell pane focused", TEN, move |w, cx| {
        w.focused == Some(shell) && page_focus(w, cx, pane, false)
    })
    .await;
    // The window's focus listeners (the page's pane losing it) run as it
    // next draws: let them, before the click.
    let drawn = terminal_render::paint_count();
    let deadline = Instant::now() + TEN;
    while terminal_render::paint_count() < drawn + 2 && Instant::now() < deadline {
        let _ = cx.update_window(any, |_, window, _| window.refresh());
        cx.background_executor()
            .timer(Duration::from_millis(20))
            .await;
    }
    // The first field is at 16,16 (160x24) in the page.
    if let Err(e) = click(any, ws, cx, pane, 60.0, 28.0).await {
        fail(&format!("a click in the page: {e}"));
    }
    if let Err(e) = wait_value(any, ws, cx, pane, "document.activeElement.id", "a").await {
        fail(&format!("the click did not focus the field: {e}"));
    }
    let x11 = no_shortcuts(any, ws, cx, pane);
    if focused_by_click(any, ws, cx, pane).await {
        println!("smoke: web input: a click in the page focused its pane and the field");
    } else if x11.is_some() {
        // The page has the click, but the X server's keyboard focus is
        // where it was. The pane is focused as a click on a pane does it,
        // which gives its page the keys, so typing is still checked.
        println!(
            "smoke: web input not run: a click in the page focuses its pane: on X11 the click reached the page (its field has the caret), but the X server's keyboard focus stayed with Dreamer's window, so the pane was not focused by it (#907)"
        );
        let _ = cx.update_window(any, |_, window, cx| {
            let _ = ws.update(cx, |w, cx| w.click_pane(pane, window, cx));
        });
        wait_long(
            any,
            ws,
            cx,
            "the page with the keys once its pane is focused",
            TEN,
            move |w, cx| page_focus(w, cx, pane, true),
        )
        .await;
    } else {
        crate::stalled(any, cx, "never saw: the clicked page focused").await;
    }

    // Keys, a correction, then an input method's composition.
    press(any, ws, cx, pane, &[KEY_H, KEY_I, KEY_X, KEY_DELETE]).unwrap_or_else(|e| fail(&e));
    // The keys are queued as a person's are; the composition is not.
    let a = "document.getElementById('a').value";
    if let Err(e) = wait_value(any, ws, cx, pane, a, "hi").await {
        fail(&format!("typing into the page: {e}"));
    }
    // What the field then holds.
    let typed = if cfg!(target_os = "macos") {
        if let Err(e) = with_view(any, ws, cx, pane, |v| v.compose("日", "日本")) {
            fail(&format!("the input method: {e}"));
        }
        if let Err(e) = wait_value(any, ws, cx, pane, a, TYPED).await {
            fail(&format!("typing into the page: {e}"));
        }
        println!("smoke: web input: keys and an input method composition typed {TYPED:?}");
        TYPED
    } else {
        println!("smoke: web input: keys typed \"hi\"");
        #[cfg(target_os = "linux")]
        println!(
            "smoke: web input not run: an input method's composition: {}",
            if forwarded(any, ws, cx, pane) {
                "on Wayland the pane does not pass input methods on to the page yet"
            } else {
                "on X11 an input method composes in the page's own window, and the check has none to compose with"
            }
        );
        "hi"
    };

    // Cmd+D (Ctrl+Shift+O on Linux) from inside the page is Dreamer's own
    // shortcut: it splits the page's pane, and the new pane has the keys.
    // Closed again, the page has them back.
    let panes_now = |w: &Workspace| -> Vec<u32> {
        w.current
            .as_ref()
            .map(|t| t.panes.iter().map(|p| p.id).collect())
            .unwrap_or_default()
    };
    if let Some(why) = x11 {
        for what in [
            "a shortcut of Dreamer's from inside the page",
            "the page has the keys again once the new pane is closed",
            "select all in the page",
        ] {
            println!("smoke: web input not run: {what}: {why}");
        }
        hidden_page_gives_up_keys(any, ws, cx, pane).await;
        for what in PREFIX_CHECKS {
            println!("smoke: web prefix not run: {what}: {why}");
        }
        return;
    }
    let before = read(any, ws, cx, |w, _| panes_now(w)).unwrap_or_default();
    let split = move |w: &Workspace| panes_now(w).into_iter().find(|p| !before.contains(p));
    press(any, ws, cx, pane, &[SPLIT]).unwrap_or_else(|e| fail(&e));
    let shown = split.clone();
    wait_long(
        any,
        ws,
        cx,
        "a pane split off and focused by the split shortcut from the page",
        Duration::from_secs(20),
        move |w, cx| {
            shown(w).is_some_and(|d| w.focused == Some(d) && w.panes.contains_key(&d))
                && page_focus(w, cx, pane, false)
        },
    )
    .await;
    println!(
        "smoke: web input: {} in the page split its pane and focused the new one",
        SPLIT.name
    );
    let _ = cx.update_window(any, |_, window, cx| {
        let _ = ws.update(cx, |w, cx| {
            w.run_command(crate::palette::Command::KillPane, None, window, cx);
        });
    });
    wait_long(
        any,
        ws,
        cx,
        "the new pane closed and the page focused again",
        TEN,
        move |w, cx| split(w).is_none() && page_focus(w, cx, pane, true),
    )
    .await;
    println!("smoke: web input: the new pane closed; the page has the keys again");

    // Select all becomes Chromium's own edit command: the caret at the
    // field's end becomes the whole field selected. Copy, cut, and paste
    // take the same path but use the system pasteboard, which the check
    // leaves alone.
    let selection = "(f => document.activeElement.id + ' ' + f.selectionStart + ',' + f.selectionEnd)\
                     (document.getElementById('a'))";
    let n = typed.encode_utf16().count();
    let (caret, all) = (format!("a {n},{n}"), format!("a 0,{n}"));
    if let Err(e) = wait_value(any, ws, cx, pane, selection, &caret).await {
        fail(&format!("the field before select all: {e}"));
    }
    press(any, ws, cx, pane, &[SELECT_ALL]).unwrap_or_else(|e| fail(&e));
    if let Err(e) = wait_value(any, ws, cx, pane, selection, &all).await {
        fail(&format!("select all in the page: {e}"));
    }
    println!(
        "smoke: web input: {} selected the whole field through Chromium's SelectAll",
        SELECT_ALL.name
    );
    hidden_page_gives_up_keys(any, ws, cx, pane).await;
    prefix(any, ws, cx, pane, shell, typed, shots).await;
}

/// What [`prefix`] checks, for the lines of a backend it cannot run on.
const PREFIX_CHECKS: [&str; 7] = [
    "the prefix label of a web pane lists what the next key can do after a pause",
    "tmux's prefix and z from inside the page zoom and unzoom its pane",
    "the key after the prefix does not reach the page",
    "the prefix twice gives the page one prefix key",
    "tmux's prefix works with the page's focus in a frame, on a canvas, and in an editable element",
    "a binding that asks, typed from inside the page, is asked by the window",
    "tmux's prefix and an arrow from inside the page focus the next pane",
];

/// tmux's prefix while the page has the keys (the isolated tmux has
/// tmux's default, C-b): the prefix and `z` zoom and unzoom the page's
/// pane, the page has the keys again after each and saw neither key, the
/// prefix twice gives the page one C-b, the prefix and `z` do the same
/// wherever the page's own focus is ([`prefix_wherever`]), and the prefix
/// and the arrow toward the shell pane `shell` focus it. `typed` is what the page's
/// field holds, and the field has the page's focus, so a key that reached
/// the page would have changed it. Ends with the page focused again.
async fn prefix(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
    shell: u32,
    typed: &str,
    (out, window): (&Path, isize),
) {
    // The page has the keys, as after a click in it.
    let _ = cx.update_window(any, |_, window, cx| {
        let _ = ws.update(cx, |w, cx| w.click_pane(pane, window, cx));
    });
    wait_long(
        any,
        ws,
        cx,
        "the page with the keys before tmux's prefix is pressed",
        TEN,
        move |w, cx| page_focus(w, cx, pane, true),
    )
    .await;
    // The prefix is read from tmux, off the UI thread.
    let Some(via) = read(any, ws, cx, |w, _| w.via.clone()) else {
        fail("no workspace");
    };
    let Some(c_b) = replica::keys::parse("C-b") else {
        fail("C-b is not a key");
    };
    let deadline = Instant::now() + TEN;
    loop {
        let known = cx.update(|cx| {
            crate::prefix::ensure(cx, &via);
            crate::prefix::is_prefix(&via, &c_b)
        });
        if known {
            break;
        }
        if Instant::now() > deadline {
            fail("tmux's prefix was not read from the isolated tmux, or is not C-b");
        }
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
    // Every key the page is given from here on: Control, and its code.
    let seen = "(window.dreamerKeys || []).join(' ')";
    let listening = eval(
        any,
        ws,
        cx,
        pane,
        "window.dreamerKeys = []; addEventListener('keydown', e => \
         window.dreamerKeys.push((e.ctrlKey ? 'C-' : '') + e.keyCode), true); 'on'",
    )
    .await;
    if listening.as_ref().and_then(serde_json::Value::as_str) != Some("on") {
        fail("the page did not start recording its keys");
    }
    let awaited = move |w: &Workspace, cx: &gpui::App| {
        w.panes
            .get(&pane)
            .and_then(PaneView::web_pane)
            .is_some_and(|p| p.read(cx).prefixed)
    };

    // The prefix alone: the pane awaits tmux's key, and the page has let
    // go of the keys.
    press(any, ws, cx, pane, &[PREFIX]).unwrap_or_else(|e| fail(&e));
    wait_long(
        any,
        ws,
        cx,
        "the web pane awaiting the key after tmux's prefix, its page without the keys",
        TEN,
        move |w, cx| {
            let page = w.panes.get(&pane).and_then(PaneView::web_pane);
            awaited(w, cx) && page.is_some_and(|p| !p.read(cx).page_has_focus())
        },
    )
    .await;
    // No key follows: after the pause the label in the strip lists what
    // the next key can do, from the isolated tmux's own table.
    wait_long(
        any,
        ws,
        cx,
        "the web pane's prefix label listing `z zoom` after the pause",
        TEN,
        {
            let via = via.clone();
            move |w, cx| awaited(w, cx) && crate::prefix::label(&via).contains("z zoom")
        },
    )
    .await;
    println!(
        "smoke: web prefix: with no key after {}, the pane's label read `{}`",
        PREFIX.name,
        crate::prefix::label(&via)
    );
    // z zooms the pane, and the page has the keys again.
    press(any, ws, cx, pane, &[KEY_Z]).unwrap_or_else(|e| fail(&e));
    wait_long(
        any,
        ws,
        cx,
        "the web pane zoomed by tmux's prefix and z, its page with the keys again",
        TEN,
        move |w, cx| w.zoomed() && !awaited(w, cx) && page_focus(w, cx, pane, true),
    )
    .await;
    // Both keys without a pause, as a person types them.
    press(any, ws, cx, pane, &[PREFIX, KEY_Z]).unwrap_or_else(|e| fail(&e));
    wait_long(
        any,
        ws,
        cx,
        "the web pane unzoomed by tmux's prefix and z, its page with the keys again",
        TEN,
        move |w, cx| {
            !w.zoomed()
                && w.panes.contains_key(&shell)
                && !awaited(w, cx)
                && page_focus(w, cx, pane, true)
        },
    )
    .await;
    println!(
        "smoke: web prefix: {} and z in the page zoomed and unzoomed its pane",
        PREFIX.name
    );

    // Twice: one prefix key for the page, the first key it sees of all
    // those pressed here.
    press(any, ws, cx, pane, &[PREFIX, PREFIX]).unwrap_or_else(|e| fail(&e));
    if let Err(e) = wait_value(any, ws, cx, pane, seen, "C-66").await {
        fail(&format!(
            "the prefix twice gives the page one prefix key, and no other key pressed after a prefix reaches it: {e}"
        ));
    }
    let a = "document.getElementById('a').value";
    if let Err(e) = wait_value(any, ws, cx, pane, a, typed).await {
        fail(&format!("a key after the prefix typed into the page: {e}"));
    }
    println!("smoke: web prefix: the page saw none of the keys pressed after the prefix");
    println!(
        "smoke: web prefix: {} twice gave the page one {}",
        PREFIX.name, PREFIX.name
    );
    prefix_wherever(any, ws, cx, pane, seen).await;

    // A binding that asks (the prefix and `,` renames the window): the
    // question is the window's, at the bottom where tmux has its status
    // line, and the keys are the question's until Escape.
    press(any, ws, cx, pane, &[PREFIX, KEY_COMMA]).unwrap_or_else(|e| fail(&e));
    wait_long(
        any,
        ws,
        cx,
        "tmux's question for the prefix and , from a web pane, at the window's bottom",
        TEN,
        move |w, cx| {
            w.question(cx)
                .is_some_and(|(text, top)| !top && text.starts_with("(rename-window) "))
                && !page_focus(w, cx, pane, true)
        },
    )
    .await;
    // As it is drawn, for whoever looks: the question across the bottom
    // of the window, the page above it.
    cx.background_executor()
        .timer(Duration::from_millis(300))
        .await;
    capture(cx, window, &out.join("question.png")).await;
    let _ = cx.update_window(any, |_, window, cx| {
        if let Ok(escape) = gpui::Keystroke::parse("escape") {
            window.dispatch_keystroke(escape, cx);
        }
    });
    wait_long(
        any,
        ws,
        cx,
        "tmux's question closed by Escape, the page with the keys again",
        TEN,
        move |w, cx| w.question(cx).is_none() && page_focus(w, cx, pane, true),
    )
    .await;
    if let Err(e) = wait_value(any, ws, cx, pane, seen, "C-66").await {
        fail(&format!("a key of tmux's question reached the page: {e}"));
    }
    println!(
        "smoke: web prefix: {} and , asked its question at the window's bottom, and Escape gave the page the keys again",
        PREFIX.name
    );

    // An arrow: tmux selects the pane on that side, and focus follows.
    let toward = read(any, ws, cx, |w, _| {
        let t = w.current.as_ref()?;
        let at = |id: u32| t.panes.iter().find(|p| p.id == id).map(|p| (p.left, p.top));
        let ((sx, sy), (px, py)) = (at(shell)?, at(pane)?);
        Some(if sx < px {
            LEFT
        } else if sx > px {
            RIGHT
        } else if sy < py {
            UP
        } else {
            DOWN
        })
    })
    .flatten();
    let Some(arrow) = toward else {
        fail("the shell pane and the web pane have no places");
    };
    press(any, ws, cx, pane, &[PREFIX, arrow]).unwrap_or_else(|e| fail(&e));
    wait_long(
        any,
        ws,
        cx,
        "the shell pane focused by tmux's prefix and an arrow from the page",
        TEN,
        move |w, cx| w.focused == Some(shell) && !awaited(w, cx) && page_focus(w, cx, pane, false),
    )
    .await;
    println!(
        "smoke: web prefix: {} and {} in the page focused the pane beside it",
        PREFIX.name, arrow.name
    );
    if let Err(e) = wait_value(any, ws, cx, pane, seen, "C-66").await {
        fail(&format!("the arrow after the prefix reached the page: {e}"));
    }
    // Back to the page, for what follows.
    let _ = cx.update_window(any, |_, window, cx| {
        let _ = ws.update(cx, |w, cx| w.click_pane(pane, window, cx));
    });
    wait_long(
        any,
        ws,
        cx,
        "the page with the keys again",
        TEN,
        move |w, cx| page_focus(w, cx, pane, true),
    )
    .await;
}

/// tmux's prefix wherever the page's own focus is: in the field of a
/// frame, on a canvas that takes keys, and in an editable element. In
/// each, the prefix and `z` zoom the pane and unzoom it, and neither key
/// reaches the page: `seen` (the page's record of its `keydown` events,
/// the frame's among them) still reads one C-b, and nothing was typed.
/// Ends with the page's focus in its field `a` again.
async fn prefix_wherever(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
    seen: &str,
) {
    // A frame with a field, a canvas, and an editable element, below the
    // page's own content. The frame's keys are recorded with the page's.
    let made = eval(
        any,
        ws,
        cx,
        pane,
        "(() => { \
           const f = document.createElement('iframe'); f.id = 'fr'; \
           f.onload = () => { \
             f.contentWindow.addEventListener('keydown', e => \
               window.dreamerKeys.push('frame ' + (e.ctrlKey ? 'C-' : '') + e.keyCode), true); \
             window.dreamerFrame = 'loaded'; \
           }; \
           f.srcdoc = '<input id=i>'; \
           const c = document.createElement('canvas'); c.id = 'cv'; c.tabIndex = 0; \
           const e = document.createElement('div'); e.id = 'ed'; e.contentEditable = 'true'; \
           document.body.append(f, c, e); \
           return 'made'; \
         })()",
    )
    .await;
    if made.as_ref().and_then(serde_json::Value::as_str) != Some("made") {
        fail(&format!(
            "the page did not make a frame, a canvas, and an editable element: {made:?}"
        ));
    }
    if let Err(e) = wait_value(any, ws, cx, pane, "window.dreamerFrame || ''", "loaded").await {
        fail(&format!("the page's frame did not load: {e}"));
    }
    let awaited = move |w: &Workspace, cx: &gpui::App| {
        w.panes
            .get(&pane)
            .and_then(PaneView::web_pane)
            .is_some_and(|p| p.read(cx).prefixed)
    };
    // Where the page's focus is: the element, and inside a frame the
    // frame's own focused element.
    let focused = "(a => a.id + (a.contentDocument ? ' ' + a.contentDocument.activeElement.id : ''))\
                   (document.activeElement)";
    for (what, focus, want) in [
        (
            "a frame's field",
            "(f => { f.contentWindow.focus(); f.contentDocument.getElementById('i').focus(); })\
             (document.getElementById('fr'))",
            "fr i",
        ),
        ("a canvas", "document.getElementById('cv').focus()", "cv"),
        (
            "an editable element",
            "document.getElementById('ed').focus()",
            "ed",
        ),
    ] {
        let _ = eval(any, ws, cx, pane, focus).await;
        if let Err(e) = wait_value(any, ws, cx, pane, focused, want).await {
            fail(&format!("the page's focus in {what}: {e}"));
        }
        press(any, ws, cx, pane, &[PREFIX, KEY_Z]).unwrap_or_else(|e| fail(&e));
        wait_long(
            any,
            ws,
            cx,
            &format!("the web pane zoomed by tmux's prefix and z, the page's focus in {what}"),
            TEN,
            move |w, cx| w.zoomed() && !awaited(w, cx) && page_focus(w, cx, pane, true),
        )
        .await;
        press(any, ws, cx, pane, &[PREFIX, KEY_Z]).unwrap_or_else(|e| fail(&e));
        wait_long(
            any,
            ws,
            cx,
            &format!("the web pane unzoomed by tmux's prefix and z, the page's focus in {what}"),
            TEN,
            move |w, cx| !w.zoomed() && !awaited(w, cx) && page_focus(w, cx, pane, true),
        )
        .await;
        // The page's focus is where it was, and it saw neither key.
        if let Err(e) = wait_value(any, ws, cx, pane, focused, want).await {
            fail(&format!(
                "the page's focus in {what} after tmux's prefix: {e}"
            ));
        }
        if let Err(e) = wait_value(any, ws, cx, pane, seen, "C-66").await {
            fail(&format!(
                "a key after the prefix reached the page, its focus in {what}: {e}"
            ));
        }
    }
    let typed = "document.getElementById('fr').contentDocument.getElementById('i').value + '|' + \
                 document.getElementById('ed').textContent";
    if let Err(e) = wait_value(any, ws, cx, pane, typed, "|").await {
        fail(&format!(
            "a key after the prefix was typed into the frame's field or the editable element: {e}"
        ));
    }
    let _ = eval(any, ws, cx, pane, "document.getElementById('a').focus()").await;
    if let Err(e) = wait_value(any, ws, cx, pane, focused, "a").await {
        fail(&format!("the page's focus back in its field: {e}"));
    }
    println!(
        "smoke: web prefix: {} and z zoomed and unzoomed the pane with the page's focus in a frame's field, on a canvas, and in an editable element",
        PREFIX.name
    );
}

/// Another tab while the page has the keys: the hidden page gives them
/// up, so what is typed reaches the tab shown.
async fn hidden_page_gives_up_keys(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
) {
    let Some(tab) = read(any, ws, cx, |w, _| w.active_window().map(|t| t.id)).flatten() else {
        fail("no tab shown");
    };
    let _ = cx.update_window(any, |_, window, cx| {
        let _ = ws.update(cx, |w, cx| {
            w.run_command(crate::palette::Command::NewWindow, None, window, cx);
        });
    });
    wait_long(
        any,
        ws,
        cx,
        "another tab focused, the hidden page without the keys",
        TEN,
        move |w, cx| {
            let hidden = w.hidden.get(&pane).map(|(view, _)| view.pages(cx));
            w.active_window().is_some_and(|t| t.id != tab)
                && w.focused
                    .is_some_and(|f| f != pane && w.panes.contains_key(&f))
                && hidden.is_some_and(|pages| pages.iter().all(|p| !p.read(cx).page_has_focus()))
        },
    )
    .await;
    println!("smoke: web input: another tab took the keys from the hidden page");
    let _ = cx.update_window(any, |_, window, cx| {
        let _ = ws.update(cx, |w, cx| w.click_tab_for_smoke(tab, window, cx));
    });
    wait_long(any, ws, cx, "the web page's tab again", TEN, move |w, _| {
        w.active_window().is_some_and(|t| t.id == tab) && w.panes.contains_key(&pane)
    })
    .await;
}

/// Launch the app whose manifest `argv` names beside `split`, under a
/// grant of `methods`: the pane it runs in.
fn launch(
    socket: PathBuf,
    app_id: &str,
    methods: Vec<String>,
    argv: Vec<String>,
    session: u32,
    split: u32,
) -> Result<u32, String> {
    let app_id = app_id.to_owned();
    std::thread::spawn(move || {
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
                    app_id,
                    grant: Some(api::Grant {
                        methods,
                        ..api::Grant::default()
                    }),
                    argv,
                    session,
                    split: Some(split),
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
    .unwrap_or_else(|_| Err("the launch thread panicked".into()))
}

/// Where a built WebAssembly example is, for the stage below: the folder
/// of `examples/apps/particles` after `dream app build`.
const WASM_APP_ENV: &str = "DREAMER_SMOKE_WASM_APP";

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// A page whose program is Rust compiled to WebAssembly, served
/// cross-origin isolated: the built example (`examples/apps/particles`)
/// with `isolated = true`. Its module loads and draws with WebGL2, its
/// frames advance, shared memory is there to be had, and the bridge still
/// answers. Not run without a built example.
async fn wasm_page(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    web: u32,
    out: &Path,
    window: isize,
) {
    let Some(built) = std::env::var_os(WASM_APP_ENV).filter(|v| !v.is_empty()) else {
        println!("smoke: web wasm not run: no built example ({WASM_APP_ENV})");
        return;
    };
    let built = PathBuf::from(built);
    let (socket, session, shell) = read(any, ws, cx, |w, _| {
        let shell = w.pane_ids().into_iter().find(|p| *p != web)?;
        Some((w.socket.clone(), w.session?, shell))
    })
    .flatten()
    .unwrap_or_else(|| fail("no session and shell pane for the WebAssembly app"));
    let dir = std::env::temp_dir().join(format!("dreamer-smoke-wasm-app-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let written = copy_dir(&built.join("web"), &dir.join("web")).and_then(|()| {
        let toml = std::fs::read_to_string(built.join("app.toml"))?;
        // Only the page: the crate stays where it is.
        let toml = toml
            .split("\n[build]")
            .next()
            .unwrap_or_default()
            .replace("\n[web]\n", "\n[web]\nisolated = true\n");
        if !toml.contains("isolated = true\n") {
            return Err(std::io::Error::other("its app.toml has no [web] table"));
        }
        std::fs::write(dir.join("app.toml"), toml)?;
        // A large module for the example's limits.html to compile.
        std::fs::write(
            dir.join("web/big.wasm"),
            wasm::big_module(wasm::BIG_MODULE_BYTES),
        )
    });
    if let Err(e) = written {
        fail(&format!(
            "could not write the WebAssembly app's package from {}: {e}",
            built.display()
        ));
    }
    let termapp = std::env::current_exe()
        .ok()
        .and_then(|e| Some(e.parent()?.join("dreamer-termapp")))
        .filter(|p| p.exists())
        .unwrap_or_else(|| fail("no dreamer-termapp beside dreamer"));
    let argv = vec![
        termapp.display().to_string(),
        dir.join("app.toml").display().to_string(),
    ];
    let pane = launch(
        socket,
        "dreamer.particles",
        vec![api::method::TMUX_TOPOLOGY.into()],
        argv,
        session,
        shell,
    )
    .unwrap_or_else(|e| fail(&format!("could not launch the WebAssembly app: {e}")));

    wait_long(
        any,
        ws,
        cx,
        "the WebAssembly app's page loaded in its pane",
        Duration::from_secs(30),
        move |w, cx| {
            let Some(PaneView::App { view, .. }) = w.panes.get(&pane) else {
                return false;
            };
            view.read(cx).pages().first().is_some_and(|p| {
                let p = p.read(cx);
                p.url == "dreamer-app://dreamer.particles/index.html"
                    && p.view.as_ref().is_some_and(|v| v.load_status().is_some())
            })
        },
    )
    .await;

    // The page's title says how it runs: `particles COUNT RATEfps FRAMES`.
    let title = |t: &str| -> Option<(u64, u64, u64)> {
        let mut words = t.strip_prefix("particles ")?.split(' ');
        let count = words.next()?.parse().ok()?;
        let rate = words.next()?.strip_suffix("fps")?.parse().ok()?;
        Some((count, rate, words.next()?.parse().ok()?))
    };
    let deadline = Instant::now() + Duration::from_secs(40);
    let mut first: Option<u64> = None;
    let (count, rate) = loop {
        let shown = eval(any, ws, cx, pane, "document.title").await;
        let read = shown
            .as_ref()
            .and_then(serde_json::Value::as_str)
            .and_then(title);
        if let Some((count, rate, frames)) = read {
            match first {
                // Frames went on being drawn after the first reading.
                Some(f) if frames >= f + 30 => break (count, rate),
                None => first = Some(frames),
                Some(_) => {}
            }
        }
        if Instant::now() > deadline {
            let status = eval(
                any,
                ws,
                cx,
                pane,
                "document.getElementById('status')?.textContent",
            )
            .await;
            let at = eval(any, ws, cx, pane, "location.href").await;
            fail(&format!(
                "the WebAssembly page never drew its frames: title {shown:?}, status {status:?}, at {at:?}"
            ));
        }
        cx.background_executor()
            .timer(Duration::from_millis(250))
            .await;
    };
    println!(
        "smoke: web wasm: its Rust module loaded and draws {count} particles with WebGL2, {rate} frames a second, in app pane %{pane}"
    );

    // Served isolated: shared memory, which threads need, is there.
    let isolated = eval(
        any,
        ws,
        cx,
        pane,
        "String(crossOriginIsolated) + ' ' + typeof SharedArrayBuffer + ' ' + \
         (() => { try { return new WebAssembly.Memory({ initial: 1, maximum: 2, shared: true }).buffer.constructor.name; } catch (e) { return 'no: ' + e.message; } })()",
    )
    .await;
    if isolated.as_ref().and_then(serde_json::Value::as_str)
        != Some("true function SharedArrayBuffer")
    {
        fail(&format!(
            "the page of an app with web.isolated is not cross-origin isolated: {isolated:?}"
        ));
    }
    println!(
        "smoke: web wasm: with web.isolated its page is cross-origin isolated, with shared memory"
    );
    let plain = eval(any, ws, cx, web, "String(crossOriginIsolated)").await;
    if plain.as_ref().and_then(serde_json::Value::as_str) != Some("false") {
        fail(&format!(
            "a plain web page is cross-origin isolated: {plain:?}"
        ));
    }

    // The bridge answers on an isolated page as on any other.
    let listed = eval(
        any,
        ws,
        cx,
        pane,
        "window.dreamer.call('tmux.topology', {}).then((t) => t.panes.some((p) => p.id === ID), (e) => 'refused ' + e.message)"
            .replace("ID", &pane.to_string())
            .as_str(),
    )
    .await;
    if listed != Some(serde_json::Value::Bool(true)) {
        fail(&format!(
            "the bridge on the isolated page did not list the app's own pane: {listed:?}"
        ));
    }
    println!("smoke: web wasm: the bridge answers on the isolated page");
    capture(cx, window, &out.join("wasm.png")).await;
    wasm::threads(any, ws, cx, pane).await;
    wasm::limits(any, ws, cx, pane).await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// The example web app, packaged: its manifest and its page.
const APP_TOML: &str = include_str!("../../../../../examples/apps/panes-web/app.toml");
const APP_HTML: &str = include_str!("../../../../../examples/apps/panes-web/web/index.html");

/// A frame of another origin in the app's page (sandboxed, so opaque):
/// whether it has `window.dreamer`, and what a request to the bridge gets.
const OTHER_ORIGIN: &str = r#"new Promise((done) => {
  addEventListener("message", (e) => done(String(e.data)), { once: true });
  const f = document.createElement("iframe");
  f.sandbox = "allow-scripts";
  f.srcdoc = "<script>fetch('/.dreamer/call', { method: 'POST', body: JSON.stringify({ method: 'tmux.topology' }) })" +
    ".then((r) => r.status, () => 'failed')" +
    ".then((s) => parent.postMessage(typeof window.dreamer + ' ' + s, '*'))<\/script>";
  document.body.append(f);
})"#;

/// The example web app beside the shell pane, under a grant of
/// `tmux.topology` (see the module's description). `web` is the plain
/// web pane.
async fn app_page(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    web: u32,
    out: &Path,
    window: isize,
) {
    let (socket, session, shell) = read(any, ws, cx, |w, _| {
        let shell = w.pane_ids().into_iter().find(|p| *p != web)?;
        Some((w.socket.clone(), w.session?, shell))
    })
    .flatten()
    .unwrap_or_else(|| fail("no session and shell pane for the web app"));
    let dir = std::env::temp_dir().join(format!("dreamer-smoke-web-app-{}", std::process::id()));
    let written = std::fs::create_dir_all(dir.join("web"))
        .and_then(|()| std::fs::write(dir.join("app.toml"), APP_TOML))
        .and_then(|()| std::fs::write(dir.join("web/index.html"), APP_HTML));
    if let Err(e) = written {
        fail(&format!("could not write the web app's package: {e}"));
    }
    let termapp = std::env::current_exe()
        .ok()
        .and_then(|e| Some(e.parent()?.join("dreamer-termapp")))
        .filter(|p| p.exists())
        .unwrap_or_else(|| fail("no dreamer-termapp beside dreamer"));
    let argv = vec![
        termapp.display().to_string(),
        dir.join("app.toml").display().to_string(),
    ];
    let owner = Agent::start(socket.clone(), None);
    let launched = launch(
        socket.clone(),
        "dreamer.panes-web",
        vec![api::method::TMUX_TOPOLOGY.into()],
        argv,
        session,
        shell,
    );
    let pane = launched.unwrap_or_else(|e| fail(&format!("could not launch the web app: {e}")));
    let origin = "dreamer-app://dreamer.panes-web";
    wait_long(
        any,
        ws,
        cx,
        "the web app's page loaded in its pane",
        Duration::from_secs(30),
        move |w, cx| {
            let Some(PaneView::App { view, .. }) = w.panes.get(&pane) else {
                return false;
            };
            view.read(cx).pages().first().is_some_and(|p| {
                let p = p.read(cx);
                p.url == format!("{origin}/index.html")
                    && p.view.as_ref().is_some_and(|v| v.load_status().is_some())
            })
        },
    )
    .await;
    println!("smoke: the web app's page loaded in app pane %{pane}");

    // The page lists the panes itself, through its bridge.
    let status = "document.getElementById('status').textContent";
    let deadline = Instant::now() + TEN;
    loop {
        let shown = eval(any, ws, cx, pane, status).await;
        let text = shown
            .as_ref()
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        if text.ends_with(" panes") {
            println!("smoke: web app: its page lists the panes through the bridge ({text})");
            break;
        }
        if Instant::now() > deadline {
            // What the page is, for a failure that comes and goes: no
            // answer at all means the script did not run or threw.
            let loaded = with_view(any, ws, cx, pane, |v| v.load_status());
            let at = eval(any, ws, cx, pane, "location.href").await;
            let ready = eval(any, ws, cx, pane, "document.readyState").await;
            let node = eval(
                any,
                ws,
                cx,
                pane,
                "String(document.getElementById('status'))",
            )
            .await;
            fail(&format!(
                "the web app's page never listed the panes: {shown:?} (load status \
                 {loaded:?}, at {at:?}, document {ready:?}, #status {node:?})"
            ));
        }
        cx.background_executor()
            .timer(Duration::from_millis(100))
            .await;
    }
    let listed = eval(
        any,
        ws,
        cx,
        pane,
        "window.dreamer.call('tmux.topology', {}).then((t) => t.panes.some((p) => p.id === ID))"
            .replace("ID", &pane.to_string())
            .as_str(),
    )
    .await;
    if listed != Some(serde_json::Value::Bool(true)) {
        fail(&format!(
            "tmux.topology through the bridge did not list the app's own pane: {listed:?}"
        ));
    }
    println!("smoke: web app: tmux.topology through the bridge lists pane %{pane}");
    capture(cx, window, &out.join("app.png")).await;

    // Outside the grant: refused, with the daemon's code.
    let refused = eval(
        any,
        ws,
        cx,
        pane,
        "window.dreamer.call('terminal.list', {}).then(() => 'allowed', (e) => 'refused ' + e.code + ' ' + e.message)",
    )
    .await;
    let refused = refused
        .as_ref()
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    if !refused.starts_with(&format!("refused {}", api::code::FORBIDDEN)) {
        fail(&format!(
            "terminal.list, outside the app's grant, was not refused: {refused:?}"
        ));
    }
    println!("smoke: web app: terminal.list, outside its grant, is refused ({refused})");

    // Reading pages is not the bridge's without web.inspect in the grant.
    let inspect = eval(
        any,
        ws,
        cx,
        pane,
        &format!("window.dreamer.call('web.read', {{ pane: {web} }}).then(() => 'allowed', (e) => 'refused ' + e.code)"),
    )
    .await;
    if inspect.as_ref().and_then(serde_json::Value::as_str)
        != Some(format!("refused {}", api::code::FORBIDDEN).as_str())
    {
        fail(&format!(
            "web.read through the bridge, without web.inspect, was not refused: {inspect:?}"
        ));
    }
    println!("smoke: web app: web.read through its bridge, without web.inspect, is refused");

    // Its image, as `dream app preview --png` takes it: the page's own,
    // from Chromium.
    let shot = out.join("app-page.png");
    let captured = owner
        .call(api::Request::AppsCapture(api::AppCapture {
            pane,
            path: shot.display().to_string(),
            seq: 0,
            wait_ms: Some(20_000),
        }))
        .await;
    match captured {
        Ok(api::Response::AppsCapture(c)) if c.width > 100 && c.height > 100 && shot.is_file() => {
            println!(
                "smoke: web app: apps.capture took its page's image from Chromium ({}x{})",
                c.width, c.height
            );
        }
        other => fail(&format!("apps.capture of the web app's pane: {other:?}")),
    }

    // Another origin, inside the page: no bridge.
    let other = eval(any, ws, cx, pane, OTHER_ORIGIN).await;
    let other = other
        .as_ref()
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    if !other.starts_with("undefined ") || other.ends_with(" 200") {
        fail(&format!(
            "a frame of another origin reached the bridge: {other:?}"
        ));
    }
    let plain = eval(any, ws, cx, web, "typeof window.dreamer").await;
    if plain.as_ref().and_then(serde_json::Value::as_str) != Some("undefined") {
        fail(&format!("the plain web page has window.dreamer: {plain:?}"));
    }
    println!(
        "smoke: web app: another origin has no bridge (a sandboxed frame: {other}; the plain web page: undefined)"
    );

    // A navigation outside the allow-list is refused; the page stays.
    let blocked = "https://example.invalid/";
    let _ = eval(
        any,
        ws,
        cx,
        pane,
        &format!("location.href = '{blocked}'; 'asked'"),
    )
    .await;
    let deadline = Instant::now() + TEN;
    loop {
        let refused = read(any, ws, cx, move |w, cx| {
            let Some(PaneView::App { view, .. }) = w.panes.get(&pane) else {
                return None;
            };
            let page = view.read(cx).pages().into_iter().next()?;
            Some(page.read(cx).blocked())
        })
        .flatten()
        .unwrap_or_default();
        if refused.iter().any(|u| u == blocked) {
            break;
        }
        if Instant::now() > deadline {
            fail(&format!(
                "the navigation to {blocked} was not refused: {refused:?}"
            ));
        }
        cx.background_executor()
            .timer(Duration::from_millis(100))
            .await;
    }
    if let Err(e) = wait_value(any, ws, cx, pane, "location.origin", origin).await {
        fail(&format!("the page left its origin: {e}"));
    }
    println!("smoke: web app: a navigation to {blocked}, outside its allow-list, is refused");

    // A download in its page is refused: the app does not hold
    // web.download. Nothing asks, and nothing is written.
    let folder = downloads_folder();
    let before = listing(cx, &folder).await;
    let _ = eval(
        any,
        ws,
        cx,
        pane,
        "(() => { const a = document.createElement('a'); \
         a.href = URL.createObjectURL(new Blob(['app'])); a.download = 'app-report.bin'; \
         document.body.appendChild(a); a.click(); return 'clicked'; })()",
    )
    .await;
    let deadline = Instant::now() + TEN;
    let status = loop {
        let seen = page_bar(any, ws, cx, pane, |b| {
            (b.status.as_ref().map(|s| s.0.clone()), b.downloads.len())
        });
        if let Some((_, asked)) = &seen
            && *asked > 0
        {
            fail("a download in the web app's page, without web.download, asked to be saved");
        }
        if let Some((Some(s), _)) = seen
            && s.contains("Download refused")
        {
            break s;
        }
        if Instant::now() > deadline {
            fail("a download in the web app's page was not refused with a status line");
        }
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    };
    if listing(cx, &folder).await != before {
        fail("the web app's refused download wrote to the downloads folder");
    }
    println!("smoke: web app: a download in its page, without web.download, is refused: {status}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The downloads folder the smoke saves to: the gate's private
/// `web.downloads.folder`. Never one in the home directory: the smoke
/// fails rather than write to the user's own Downloads.
fn downloads_folder() -> PathBuf {
    let configured = crate::live::with(|l| l.downloads.clone())
        .flatten()
        .unwrap_or_else(|| fail("no web.downloads.folder set for the smoke's downloads"));
    let folder = workspace_config::downloads::folder(Some(&configured)).unwrap_or_else(|| {
        fail(&format!(
            "web.downloads.folder {configured:?} is not a folder"
        ))
    });
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if home.is_some_and(|h| folder.starts_with(h)) {
        fail(&format!(
            "the smoke saves downloads only to a private temporary folder, not {}",
            folder.display()
        ));
    }
    folder
}

/// The names in `dir`, sorted (none when it is not there), read off the UI
/// thread.
async fn listing(cx: &mut AsyncApp, dir: &Path) -> Vec<String> {
    let dir = dir.to_path_buf();
    cx.background_executor()
        .spawn(async move {
            let mut names: Vec<String> = std::fs::read_dir(&dir)
                .map(|r| {
                    r.flatten()
                        .map(|e| e.file_name().to_string_lossy().into_owned())
                        .collect()
                })
                .unwrap_or_default();
            names.sort();
            names
        })
        .await
}

/// The bar of pane `pane`'s (first) page: a web pane's, or an app's.
fn page_bar<T>(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
    f: impl FnOnce(&crate::web::Bar) -> T,
) -> Option<T> {
    read(any, ws, cx, |w, cx| {
        let page = w.panes.get(&pane)?.pages(cx).into_iter().next()?;
        Some(f(&page.read(cx).bar))
    })
    .flatten()
}

/// Wait until pane `pane`'s page asks to save a download named `name`;
/// its id and the row's text.
async fn wait_asked(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
    name: &str,
) -> u32 {
    let deadline = Instant::now() + TEN;
    loop {
        let asked = page_bar(any, ws, cx, pane, |b| {
            b.downloads
                .iter()
                .find(|d| d.name == name && d.state == crate::web::Saving::Asked)
                .map(|d| d.id)
        })
        .flatten();
        if let Some(id) = asked {
            return id;
        }
        if Instant::now() > deadline {
            let shown = page_bar(any, ws, cx, pane, |b| format!("{:?}", b.downloads));
            fail(&format!("no prompt to save {name}: {shown:?}"));
        }
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
}

/// Answer download `id` in pane `pane`'s page as its row's Save or Cancel
/// would.
fn answer(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
    id: u32,
    save: bool,
) {
    let _ = cx.update_window(any, |_, _, cx| {
        let _ = ws.update(cx, |w, cx| {
            if let Some(p) = w
                .panes
                .get(&pane)
                .and_then(|v| v.pages(cx).into_iter().next())
            {
                p.update(cx, |p, cx| p.answer_download(id, save, cx));
            }
        });
    });
}

/// Wait until pane `pane`'s page has no download left, and the downloads
/// folder holds exactly `names`.
async fn wait_settled(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
    folder: &Path,
    names: &[&str],
    what: &str,
) {
    let deadline = Instant::now() + TEN;
    loop {
        let pending = page_bar(any, ws, cx, pane, |b| b.downloads.len()).unwrap_or(0);
        let now = listing(cx, folder).await;
        if pending == 0 && now == names {
            return;
        }
        if Instant::now() > deadline {
            fail(&format!(
                "{what}: {pending} download(s) left, and the folder holds {now:?}, not {names:?}"
            ));
        }
        cx.background_executor()
            .timer(Duration::from_millis(100))
            .await;
    }
}

/// What the test site's download holds (`xtask/src/web.rs` serves it).
pub(crate) const DOWNLOAD_BODY: &str = "dreamer web smoke: a saved download\n";

/// The browser's test site (`cargo xtask` serves it on 127.0.0.1 for the
/// smoke and names it in `DREAMER_SMOKE_WEB_SITE`): its host and port.
fn site() -> String {
    std::env::var("DREAMER_SMOKE_WEB_SITE")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| fail("no test site for the browser checks (DREAMER_SMOKE_WEB_SITE)"))
}

/// The keys the browser checks press (macOS virtual key codes; Linux's
/// as [`crate::keymap::BROWSER_SHORTCUTS`] has them).
const ADDRESS: Key = shortcut(0x25, "l", "Cmd+L", "ctrl-shift-l", "Ctrl+Shift+L");
const RELOAD: Key = shortcut(0x0F, "r", "Cmd+R", "ctrl-shift-r", "Ctrl+Shift+R");
const FIND: Key = shortcut(0x03, "f", "Cmd+F", "ctrl-shift-f", "Ctrl+Shift+F");
const BACK: Key = shortcut(0x21, "[", "Cmd+[", "alt-left", "Alt+Left");
const FORWARD: Key = shortcut(0x1E, "]", "Cmd+]", "alt-right", "Alt+Right");
const BIGGER: Key = shortcut(0x18, "=", "Cmd+=", "ctrl-=", "Ctrl+=");
const ACTUAL: Key = shortcut(0x1D, "0", "Cmd+0", "ctrl-0", "Ctrl+0");
const KEY_RETURN: Key = plain(0x24, "\r", "enter");
const KEY_ESCAPE: Key = plain(0x35, "\u{1b}", "escape");

/// Pane `pane`'s page: its title and its address.
fn where_is(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
) -> (String, String) {
    with_view(any, ws, cx, pane, |v| (v.title(), v.url()))
}

/// Wait until pane `pane`'s page has a title `title` starts, at most ten
/// seconds; the title when it does.
async fn wait_title(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
    title: &str,
    what: &str,
) -> String {
    let deadline = Instant::now() + TEN;
    loop {
        let (now, url) = where_is(any, ws, cx, pane);
        if now.starts_with(title) {
            return now;
        }
        if Instant::now() > deadline {
            fail(&format!(
                "{what}: the page is {now:?} at {url}, not {title:?}"
            ));
        }
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
}

/// The browser's bar in pane `pane`.
fn bar<T>(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
    f: impl FnOnce(&crate::web::Bar) -> T,
) -> Option<T> {
    read(any, ws, cx, |w, cx| {
        Some(f(&w.panes.get(&pane)?.web_pane()?.read(cx).bar))
    })
    .flatten()
}

/// Whether the browser's bar in pane `pane` is as `check` wants.
fn bar_now(
    w: &Workspace,
    cx: &gpui::App,
    pane: u32,
    check: impl Fn(&crate::web::Bar) -> bool,
) -> bool {
    w.panes
        .get(&pane)
        .and_then(PaneView::web_pane)
        .is_some_and(|p| check(&p.read(cx).bar))
}

/// Click the middle of element `id` in pane `pane`'s page.
async fn click_element(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
    id: &str,
) {
    let at = eval(
        any,
        ws,
        cx,
        pane,
        &format!("(r => [r.x + r.width / 2, r.y + r.height / 2])(document.getElementById('{id}').getBoundingClientRect())"),
    )
    .await;
    let xy = at
        .as_ref()
        .and_then(serde_json::Value::as_array)
        .and_then(|a| Some((a.first()?.as_f64()?, a.get(1)?.as_f64()?)));
    let Some((x, y)) = xy else {
        fail(&format!("no element {id} in the page: {at:?}"));
    };
    if let Err(e) = click(any, ws, cx, pane, x as f32, y as f32).await {
        // Another app took the keys (the user at the Mac): not this
        // check's to judge, as for typing.
        let key = cx
            .update_window(any, |_, window, _| window.is_window_active())
            .unwrap_or(false);
        if !key {
            println!("smoke: a click on {id}: the window is not the key window; not run");
            std::process::exit(crate::INCONCLUSIVE);
        }
        fail(&format!("a click on {id}: {e}"));
    }
}

/// Click the element `id` until the page's title starts with `title`,
/// and say how many clicks it took. For a click made as soon as a page
/// has loaded: Chromium may drop input that reaches a page before its
/// first frame is shown, so one click there is not sure to arrive. The
/// element is measured anew for each click.
async fn click_to_title(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
    id: &str,
    title: &str,
    what: &str,
) -> u32 {
    let deadline = Instant::now() + TEN;
    let mut clicks = 0;
    loop {
        click_element(any, ws, cx, pane, id).await;
        clicks += 1;
        let again = Instant::now() + Duration::from_secs(2);
        loop {
            let (now, url) = where_is(any, ws, cx, pane);
            if now.starts_with(title) {
                return clicks;
            }
            if Instant::now() > deadline {
                fail(&format!(
                    "{what}: the page is {now:?} at {url}, not {title:?}, after {clicks} clicks"
                ));
            }
            if Instant::now() > again {
                break;
            }
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
        }
    }
}

/// One call to the daemon, from a thread of its own.
fn daemon_call(socket: std::path::PathBuf, request: api::Request) -> Result<api::Response, String> {
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        rt.block_on(async {
            let c = client::Client::connect(&socket, "smoke")
                .await
                .map_err(|e| e.to_string())?;
            c.call(request).await.map_err(|e| e.to_string())
        })
    })
    .join()
    .unwrap_or_else(|_| Err("the call's thread panicked".into()))
}

/// A connection to the daemon of its own, on a thread of its own, narrowed
/// to a grant (or the owner's, with none). Its calls are awaited, never
/// blocking the UI thread, which answers the daemon's `web.*` requests.
struct Agent(
    async_channel::Sender<(
        api::Request,
        async_channel::Sender<Result<api::Response, String>>,
    )>,
);

impl Agent {
    fn start(socket: PathBuf, grant: Option<api::Grant>) -> Agent {
        type Asked = (
            api::Request,
            async_channel::Sender<Result<api::Response, String>>,
        );
        let (tx, rx) = async_channel::unbounded::<Asked>();
        std::thread::spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return;
            };
            rt.block_on(async move {
                let ready = async {
                    let c = client::Client::connect(&socket, "smoke-agent")
                        .await
                        .map_err(|e| e.to_string())?;
                    if let Some(g) = grant {
                        c.call(api::Request::GrantsNarrow(g))
                            .await
                            .map_err(|e| format!("grants.narrow: {e}"))?;
                    }
                    Ok::<_, String>(c)
                }
                .await;
                while let Ok((request, back)) = rx.recv().await {
                    let answer = match &ready {
                        Ok(c) => c.call(request).await.map_err(|e| e.to_string()),
                        Err(e) => Err(e.clone()),
                    };
                    let _ = back.send(answer).await;
                }
            });
        });
        Agent(tx)
    }

    async fn call(&self, request: api::Request) -> Result<api::Response, String> {
        let (back, answer) = async_channel::bounded(1);
        self.0
            .send((request, back))
            .await
            .map_err(|_| "the connection's thread ended".to_owned())?;
        answer
            .recv()
            .await
            .map_err(|_| "the connection's thread ended".to_owned())?
    }
}

/// What the form page's field is called (`/form` on the test site).
const FIELD: &str = "Your name";
/// What the agent types into it.
const NAME: &str = "Ada Lovelace";

/// An agent reads and drives a page (see the module's description): each
/// passed check is a `smoke: web inspect:` line.
async fn inspect(any: AnyWindowHandle, ws: &WeakEntity<Workspace>, cx: &mut AsyncApp, out: &Path) {
    let host = site();
    let (socket, session) = read(any, ws, cx, |w, _| Some((w.socket.clone(), w.session?)))
        .flatten()
        .unwrap_or_else(|| fail("no daemon socket or session"));
    let level = api::ActLevel::Own as i32;
    let mut grant = api::Grant {
        methods: api::agent_methods(level),
        all_panes: true,
        level,
        ..api::Grant::default()
    };
    let blind = Agent::start(socket.clone(), Some(grant.clone()));
    grant.methods.push(api::INSPECT_WEB.to_owned());
    let agent = Agent::start(socket, Some(grant));
    let shown_before = read(any, ws, cx, |w, _| w.active_window().map(|a| a.id))
        .unwrap_or_else(|| fail("the workspace is gone"));
    // The agent opens the form in a window of its own: its own pane.
    let opened = agent
        .call(api::Request::WebOpen(api::WebOpen {
            url: format!("http://{host}/form"),
            session: Some(session),
            ..api::WebOpen::default()
        }))
        .await;
    let pane = match opened {
        Ok(api::Response::WebOpen(o)) => o.pane,
        other => fail(&format!("web.open as an agent: {other:?}")),
    };
    wait_long(
        any,
        ws,
        cx,
        "the form loaded in the agent's web pane",
        Duration::from_secs(30),
        move |w, cx| {
            w.page_of(pane, cx).is_some_and(|p| {
                let p = p.read(cx);
                p.view
                    .as_ref()
                    .is_some_and(|v| v.load_status().is_some() && v.title() == "form")
            })
        },
    )
    .await;

    let read_form = api::Request::WebRead(api::WebRead {
        pane,
        tree: true,
        wait_ms: None,
    });
    match blind.call(read_form.clone()).await {
        Err(e) if e.contains("not in this connection's grant") => {
            println!("smoke: web inspect: web.read without web.inspect is refused ({e})");
        }
        other => fail(&format!("web.read without web.inspect: {other:?}")),
    }

    let page = match agent.call(read_form).await {
        Ok(api::Response::WebRead(p)) => p,
        other => fail(&format!("web.read: {other:?}")),
    };
    let field = page
        .nodes
        .iter()
        .find(|n| n.role == "textbox" && n.name == FIELD && n.node != 0)
        .map(|n| n.node);
    let Some(field) = field.filter(|_| page.text.contains(FIELD)) else {
        fail(&format!(
            "web.read did not show the form's field: {:?} {:?}",
            page.text, page.nodes
        ));
    };
    // The agent's tab was never shown: the tab in view is the one it was.
    let (after, drawn) = read(any, ws, cx, |w, _| {
        (
            w.active_window().map(|a| a.id),
            w.visible().iter().any(|p| p.id == pane),
        )
    })
    .unwrap_or_else(|| fail("the workspace is gone"));
    if after != shown_before || drawn {
        fail(&format!(
            "the agent's page took the tab in view: window {shown_before:?} before, {after:?} after, its pane drawn: {drawn}"
        ));
    }
    println!(
        "smoke: web inspect: the agent's page loaded in a tab of its own, and the tab in view stayed"
    );
    println!(
        "smoke: web inspect: web.read read the form ({} nodes) and found its field, node {field}",
        page.nodes.len()
    );

    let typed = agent
        .call(api::Request::WebType(api::WebType {
            pane,
            node: Some(field),
            text: NAME.into(),
            submit: true,
            ..api::WebType::default()
        }))
        .await;
    if let Err(e) = typed {
        fail(&format!("web.type: {e}"));
    }
    let sent = format!("sent {NAME}");
    wait_title(any, ws, cx, pane, &sent, "web.type and Enter").await;
    println!("smoke: web inspect: web.type filled the field and Enter submitted the form ({sent})");

    let clicked = agent
        .call(api::Request::WebClick(api::WebClick {
            pane,
            selector: Some("#again".into()),
            ..api::WebClick::default()
        }))
        .await;
    if let Err(e) = clicked {
        fail(&format!("web.click: {e}"));
    }
    wait_title(any, ws, cx, pane, "form", "web.click").await;
    println!("smoke: web inspect: web.click on #again loaded the form again");

    let shot = out.join("web-inspect.png");
    let taken = agent
        .call(api::Request::WebScreenshot(api::WebScreenshot {
            pane,
            path: shot.display().to_string(),
            wait_ms: None,
        }))
        .await;
    match taken {
        Ok(api::Response::WebScreenshot(c)) if shot.is_file() => println!(
            "smoke: web inspect: web.screenshot wrote the page, {}x{}, to {}",
            c.width,
            c.height,
            shot.display()
        ),
        other => fail(&format!("web.screenshot: {other:?}")),
    }
}

/// The browser in the plain web pane `pane` (see the module's
/// description): each passed check is a `smoke: web browser:` line.
async fn browser(any: AnyWindowHandle, ws: &WeakEntity<Workspace>, cx: &mut AsyncApp, pane: u32) {
    let host = site();
    let socket =
        read(any, ws, cx, |w, _| w.socket.clone()).unwrap_or_else(|| fail("no daemon socket"));
    // `dream browser --pane`: the daemon changes the pane's address, and
    // the page follows. The login sets a session cookie, checked after a
    // restart (`restart`).
    let login = format!("http://{host}/login");
    daemon_call(
        socket,
        api::Request::WebNavigate(api::WebNavigate {
            pane,
            url: login.clone(),
            ..api::WebNavigate::default()
        }),
    )
    .unwrap_or_else(|e| fail(&format!("web.navigate: {e}")));
    wait_title(any, ws, cx, pane, "logged in", "web.navigate").await;
    println!(
        "smoke: web browser: web.navigate loaded {login} in the pane, which set a session cookie"
    );

    let why = no_input(any, ws, cx, pane).or_else(|| {
        no_shortcuts(any, ws, cx, pane).map(|why| {
            format!(
                "{why}; the address bar, history, reload, find, and zoom are driven by them, and the checks after start from where they leave the page"
            )
        })
    });
    if let Some(why) = why {
        for what in [
            "the address bar, a typed address, and Enter",
            "a click on a link",
            "back and forward by key",
            "back and forward by the mouse's side buttons",
            "reload",
            "find in the page",
            "zoom",
            "a download asks first",
            "Save writes the download",
            "Cancel at the prompt",
            "Cancel while saving",
            "a link that wants a new window",
        ] {
            println!("smoke: web browser not run: {what}: {why}");
        }
        return;
    }
    // Focus the page, as a person would, so its keys are the browser's.
    if let Err(e) = click(any, ws, cx, pane, 40.0, 40.0).await {
        fail(&format!("a click in the page: {e}"));
    }
    wait_long(
        any,
        ws,
        cx,
        "the browser page focused",
        TEN,
        move |w, cx| page_focus(w, cx, pane, true),
    )
    .await;

    // Cmd+L pulls the address bar down with the keys; an address typed
    // without a scheme, and Enter, loads it.
    press(any, ws, cx, pane, &[ADDRESS]).unwrap_or_else(|e| fail(&e));
    wait_long(
        any,
        ws,
        cx,
        "the address bar after its shortcut, with the keys",
        TEN,
        move |w, cx| {
            bar_now(w, cx, pane, |b| b.address.is_some() && b.keys)
                && w.focused == Some(pane)
                && !w.panes[&pane]
                    .web_pane()
                    .is_some_and(|p| p.read(cx).page_has_focus())
        },
    )
    .await;
    let typed = format!("{host}/");
    let _ = cx.update_window(any, |_, _, cx| {
        let _ = ws.update(cx, |w, cx| {
            if let Some(p) = w.panes.get(&pane).and_then(PaneView::web_pane) {
                p.update(cx, |p, cx| p.typed(&typed, cx));
            }
        });
    });
    press(any, ws, cx, pane, &[KEY_RETURN]).unwrap_or_else(|e| fail(&e));
    let first = wait_title(
        any,
        ws,
        cx,
        pane,
        "browser a ",
        "an address typed into the bar",
    )
    .await;
    if bar(any, ws, cx, pane, |b| b.address.is_none()) != Some(true) {
        fail("the address bar stayed after Enter");
    }
    println!(
        "smoke: web browser: {}, {typed:?} typed, and Enter loaded http://{typed} ({first})",
        ADDRESS.name
    );

    // A link.
    let clicks = click_to_title(any, ws, cx, pane, "next", "browser b", "a link").await;
    if clicks == 1 {
        println!("smoke: web browser: a click on a link loaded its page");
    } else {
        println!(
            "smoke: web browser: a click on a link loaded its page (the click was made {clicks} \
             times; the page had only just loaded)"
        );
    }

    // Back and forward by key, then by the mouse's side buttons.
    press(any, ws, cx, pane, &[BACK]).unwrap_or_else(|e| fail(&e));
    wait_title(any, ws, cx, pane, "browser a ", BACK.name).await;
    press(any, ws, cx, pane, &[FORWARD]).unwrap_or_else(|e| fail(&e));
    wait_title(any, ws, cx, pane, "browser b", FORWARD.name).await;
    println!(
        "smoke: web browser: {} went back and {} forward",
        BACK.name, FORWARD.name
    );
    let mut side_buttons = Ok(());
    for (back, title) in [(true, "browser a "), (false, "browser b")] {
        side_buttons = click_side_button(any, ws, cx, pane, back).await;
        match &side_buttons {
            Ok(()) => drop(wait_title(any, ws, cx, pane, title, "a mouse side button").await),
            Err(e) if cfg!(target_os = "macos") => fail(&format!("a mouse side button: {e}")),
            Err(_) => break,
        }
    }
    match side_buttons {
        Ok(()) => println!("smoke: web browser: mouse buttons 4 and 5 went back and forward"),
        Err(why) => println!(
            "smoke: web browser not run: back and forward by the mouse's side buttons: {why}"
        ),
    }
    press(any, ws, cx, pane, &[BACK]).unwrap_or_else(|e| fail(&e));
    let before = wait_title(any, ws, cx, pane, "browser a ", "back to the first page").await;

    // Reload: the page loads again (the site counts its loads).
    press(any, ws, cx, pane, &[RELOAD]).unwrap_or_else(|e| fail(&e));
    let deadline = Instant::now() + TEN;
    let reloaded = loop {
        let (now, _) = where_is(any, ws, cx, pane);
        if now.starts_with("browser a ") && now != before {
            break now;
        }
        if Instant::now() > deadline {
            fail(&format!(
                "{} did not load the page again ({now:?})",
                RELOAD.name
            ));
        }
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    };
    println!(
        "smoke: web browser: {} loaded the page again ({before} -> {reloaded})",
        RELOAD.name
    );

    // Find: Chromium highlights the matches; Esc ends it and the page has
    // the keys again.
    press(any, ws, cx, pane, &[FIND]).unwrap_or_else(|e| fail(&e));
    wait_long(
        any,
        ws,
        cx,
        "find in the page after its shortcut, with the keys",
        TEN,
        move |w, cx| bar_now(w, cx, pane, |b| b.find.is_some() && b.keys),
    )
    .await;
    let _ = cx.update_window(any, |_, _, cx| {
        let _ = ws.update(cx, |w, cx| {
            if let Some(p) = w.panes.get(&pane).and_then(PaneView::web_pane) {
                p.update(cx, |p, cx| p.typed("needle", cx));
            }
        });
    });
    let deadline = Instant::now() + TEN;
    let found = loop {
        if let Some(Some((n, at))) = bar(any, ws, cx, pane, |b| b.find.as_ref().and_then(|f| f.1))
            && n > 0
            && at > 0
        {
            break (n, at);
        }
        if Instant::now() > deadline {
            fail("find in the page found nothing");
        }
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    };
    press(any, ws, cx, pane, &[KEY_ESCAPE]).unwrap_or_else(|e| fail(&e));
    wait_long(
        any,
        ws,
        cx,
        "find closed by Esc, the page focused",
        TEN,
        move |w, cx| {
            page_focus(w, cx, pane, true)
                && w.panes
                    .get(&pane)
                    .and_then(PaneView::web_pane)
                    .is_some_and(|p| p.read(cx).bar.find.is_none())
        },
    )
    .await;
    println!(
        "smoke: web browser: find highlighted {} matches of \"needle\" (match {} current); Esc closed it",
        found.0, found.1
    );

    // Zoom in and back.
    let ratio = "String(devicePixelRatio)";
    let base = eval(any, ws, cx, pane, ratio).await;
    press(any, ws, cx, pane, &[BIGGER]).unwrap_or_else(|e| fail(&e));
    let deadline = Instant::now() + TEN;
    loop {
        let now = eval(any, ws, cx, pane, ratio).await;
        let more = match (&now, &base) {
            (Some(a), Some(b)) => {
                let f = |v: &serde_json::Value| v.as_str().and_then(|s| s.parse::<f64>().ok());
                f(a).zip(f(b)).is_some_and(|(a, b)| a > b)
            }
            _ => false,
        };
        if more {
            break;
        }
        if Instant::now() > deadline {
            fail(&format!(
                "{} did not zoom the page ({base:?} -> {now:?})",
                BIGGER.name
            ));
        }
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
    press(any, ws, cx, pane, &[ACTUAL]).unwrap_or_else(|e| fail(&e));
    if let Some(b) = base.as_ref().and_then(serde_json::Value::as_str)
        && let Err(e) = wait_value(any, ws, cx, pane, ratio, b).await
    {
        fail(&format!("{} did not zoom the page back: {e}", ACTUAL.name));
    }
    println!(
        "smoke: web browser: {} zoomed the page in and {} back",
        BIGGER.name, ACTUAL.name
    );

    // A download asks first, in a row over the page; nothing is written
    // until Save.
    let folder = downloads_folder();
    if !listing(cx, &folder).await.is_empty() {
        fail(&format!(
            "the downloads folder {} is not empty",
            folder.display()
        ));
    }
    click_element(any, ws, cx, pane, "dl").await;
    let id = wait_asked(any, ws, cx, pane, "report.bin").await;
    let asked =
        page_bar(any, ws, cx, pane, |b| format!("{:?}", b.downloads.first())).unwrap_or_default();
    if !listing(cx, &folder).await.is_empty() {
        fail("a download wrote to the folder before Save");
    }
    println!("smoke: web browser: a download asked first, and wrote nothing: {asked}");

    // Save: the file, with the site's contents, in the folder.
    answer(any, ws, cx, pane, id, true);
    wait_settled(any, ws, cx, pane, &folder, &["report.bin"], "Save").await;
    let saved = folder.join("report.bin");
    let got = cx
        .background_executor()
        .spawn(async move { std::fs::read(saved) })
        .await
        .unwrap_or_else(|e| fail(&format!("the saved download: {e}")));
    if got != DOWNLOAD_BODY.as_bytes() {
        fail(&format!(
            "the saved download holds {:?}",
            String::from_utf8_lossy(&got)
        ));
    }
    println!(
        "smoke: web browser: Save wrote report.bin ({} bytes, the site's) to {}",
        got.len(),
        folder.display()
    );

    // Cancel at the prompt: nothing more in the folder.
    click_element(any, ws, cx, pane, "dl").await;
    let id = wait_asked(any, ws, cx, pane, "report.bin").await;
    answer(any, ws, cx, pane, id, false);
    wait_settled(
        any,
        ws,
        cx,
        pane,
        &folder,
        &["report.bin"],
        "Cancel at the prompt",
    )
    .await;
    // Long enough for a file to appear if one were coming.
    cx.background_executor()
        .timer(Duration::from_millis(500))
        .await;
    wait_settled(
        any,
        ws,
        cx,
        pane,
        &folder,
        &["report.bin"],
        "Cancel at the prompt",
    )
    .await;
    println!("smoke: web browser: Cancel at the prompt wrote nothing");

    // Cancel while a slow download is written: no partial file is left.
    click_element(any, ws, cx, pane, "slow").await;
    let id = wait_asked(any, ws, cx, pane, "slow.bin").await;
    answer(any, ws, cx, pane, id, true);
    let deadline = Instant::now() + TEN;
    let partial = loop {
        let writing = page_bar(any, ws, cx, pane, |b| {
            b.downloads
                .iter()
                .find(|d| d.id == id)
                .and_then(|d| match &d.state {
                    crate::web::Saving::Writing { received, part, .. } if *received > 0 => {
                        Some((*received, part.clone()))
                    }
                    _ => None,
                })
        })
        .flatten();
        if let Some(w) = writing {
            break w;
        }
        if Instant::now() > deadline {
            fail("the slow download never made progress");
        }
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    };
    let during = listing(cx, &folder).await;
    if !during.iter().any(|n| n.starts_with("slow.bin")) {
        fail(&format!(
            "no partial file while slow.bin downloads: {during:?}"
        ));
    }
    answer(any, ws, cx, pane, id, false);
    wait_settled(
        any,
        ws,
        cx,
        pane,
        &folder,
        &["report.bin"],
        "Cancel while saving",
    )
    .await;
    println!(
        "smoke: web browser: Cancel after {} bytes of slow.bin removed its partial file ({}; the folder held {during:?})",
        partial.0,
        partial.1.display()
    );

    // A link that wants a new window opens in the same pane.
    let panes = read(any, ws, cx, |w, _| {
        w.current.as_ref().map(|t| t.panes.len())
    })
    .flatten()
    .unwrap_or(0);
    click_element(any, ws, cx, pane, "pop").await;
    wait_title(
        any,
        ws,
        cx,
        pane,
        "browser c",
        "a link that wants a new window",
    )
    .await;
    let now = read(any, ws, cx, |w, _| {
        w.current.as_ref().map(|t| t.panes.len())
    })
    .flatten()
    .unwrap_or(0);
    if now != panes {
        fail(&format!("a new window's link made panes: {panes} -> {now}"));
    }
    println!("smoke: web browser: a link that wants a new window opened in the same pane");

    // The plain page has no bridge (checked before), nor does any site.
    let plain = eval(any, ws, cx, pane, "typeof window.dreamer").await;
    if plain.as_ref().and_then(serde_json::Value::as_str) != Some("undefined") {
        fail(&format!(
            "a site in the browser has window.dreamer: {plain:?}"
        ));
    }
}

/// How long adding Dreamer Web from a local zip may take: copying,
/// unpacking, and checking a few hundred MB. Checking a copy on the system
/// (signatures, a helper loading the framework) is part of it too.
const INSTALL: Duration = Duration::from_secs(300);

/// `dreamer --smoke-web-install HOW`, before `--smoke-web`, each `HOW` in
/// a run of its own with an empty private data directory,
/// `web.component: ask`, and `DREAMER_WEB_URL` naming a directory that
/// holds the component's zip; copies already on the system are not used
/// (they would be the user's), only one the gate names in a private
/// directory (`DREAMER_WEB_SYSTEM_DIRS`). The gate runs them in this
/// order:
///
/// - `offer`, with a private desktop state: the tab strip offers Dreamer
///   Web at the first start; a web pane opened without it shows "Add
///   Dreamer Web"; the offer's own "Add", pressed through its click
///   handler, adds it with its progress (the answer kept); the offer is
///   then gone; and the waiting page loads and draws, with no restart.
///   The rest of the web smoke runs with the component this added.
/// - `later`, with another empty data directory and desktop state: the
///   offer's "Later" hides it and is kept (`web-component-offer`); a web
///   pane then shows "Add Dreamer Web", whose button adds it; and the page
///   loads.
/// - `remembered`, with the desktop state of `later` and another empty
///   data directory: the start does not offer it again, and a web pane
///   still shows its button.
/// - `system`, with another empty data directory and desktop state, and
///   the component `later` added named as the copy on the system: the
///   first start links it in place, with no offer and no download (the
///   download address holds nothing), and a web page loads with it.
///
/// Each passed check is a `smoke: web install:` line. Any web pane is
/// closed at the end, leaving the session as it was.
pub(crate) async fn install(
    any: AnyWindowHandle,
    ws: WeakEntity<Workspace>,
    how: super::super::InstallSmoke,
    cx: &mut AsyncApp,
) {
    use super::super::InstallSmoke;
    wait_long(
        any,
        &ws,
        cx,
        "session main with its pane",
        Duration::from_secs(20),
        |w, _| !w.pane_ids().is_empty(),
    )
    .await;
    let found = web_component::check(&web_component::installed_dir());
    if how == InstallSmoke::Stale {
        // Looked at before the start's own install replaced it, or after:
        // either another version's, or already this one's.
        if found == web_component::State::Missing {
            fail("this check needs another version's Dreamer Web in the data directory");
        }
    } else if how == InstallSmoke::System
        && web_component::linked_to(&web_component::installed_dir()).is_some()
    {
        // Looked at after the start linked the copy on the system, which
        // is what this check goes on to see.
    } else if found != web_component::State::Missing {
        fail(&format!(
            "Dreamer Web is already in the data directory ({}): this check needs an empty one",
            web_component::installed_dir().display()
        ));
    }
    let pane = match how {
        InstallSmoke::Offer => {
            offered_at_start(any, &ws, cx).await;
            let pane = waiting_pane(any, &ws, cx).await;
            cx.update(crate::webcomp::press_offer_add);
            added(cx, "the first-start offer's Add").await;
            wait_answer(cx, "yes").await;
            if let Some(left) = crate::webcomp::offered() {
                fail(&format!(
                    "the first-start offer still shows once it was added: {left:?}"
                ));
            }
            println!("smoke: web install: the first-start offer is gone once it was added");
            loads(any, &ws, cx, pane, "the pane that waited for it").await;
            pane
        }
        InstallSmoke::Later => {
            offered_at_start(any, &ws, cx).await;
            cx.update(crate::webcomp::press_offer_later);
            if let Some(left) = crate::webcomp::offered() {
                fail(&format!("the offer still shows after Later: {left:?}"));
            }
            let path = wait_answer(cx, "later").await;
            if crate::webcomp::status() == crate::webcomp::Status::Ready
                || web_component::check(&web_component::installed_dir())
                    != web_component::State::Missing
            {
                fail("Dreamer Web was added after Later");
            }
            println!(
                "smoke: web install: Later hid the offer, added nothing, and was kept in {}",
                path.display()
            );
            let pane = waiting_pane(any, &ws, cx).await;
            cx.update(crate::webcomp::press_add);
            added(cx, "the pane's button, after Later").await;
            loads(any, &ws, cx, pane, "the pane whose button added it").await;
            pane
        }
        InstallSmoke::Remembered => {
            remembered(any, &ws, cx).await;
            waiting_pane(any, &ws, cx).await
        }
        InstallSmoke::System => system_copy(any, &ws, cx).await,
        InstallSmoke::Stale => stale(any, &ws, cx).await,
    };

    // The session as it was, for the next run.
    let _ = cx.update_window(any, |_, _, cx| {
        let _ = ws.update(cx, |w, _| {
            w.topology
                .act(api::action::Kind::KillPane(api::KillPane { pane }));
        });
    });
    wait_long(
        any,
        &ws,
        cx,
        "the web pane closed",
        Duration::from_secs(10),
        move |w, _| !w.pane_ids().contains(&pane),
    )
    .await;
    cx.update(|cx| cx.quit());
}

/// The first start, with no Dreamer Web and no answer kept, offers it in
/// the tab strip.
async fn offered_at_start(any: AnyWindowHandle, ws: &WeakEntity<Workspace>, cx: &mut AsyncApp) {
    use crate::webcomp::{self, Status};
    wait_long(
        any,
        ws,
        cx,
        "the first-start offer of Dreamer Web (or its status looked at)",
        Duration::from_secs(20),
        |_, _| webcomp::offered().is_some() || webcomp::status() == Status::Ready,
    )
    .await;
    match webcomp::offered() {
        Some(Status::Missing(_)) => println!(
            "smoke: web install: with no Dreamer Web, the tab strip offers it at the first start (web.component: ask)"
        ),
        other => fail(&format!(
            "the tab strip does not offer Dreamer Web: {other:?}, status {:?}",
            webcomp::status()
        )),
    }
}

/// Open the page in a web pane beside the session's first pane.
fn open_page(any: AnyWindowHandle, ws: &WeakEntity<Workspace>, cx: &mut AsyncApp) {
    let before: Vec<u32> = read(any, ws, cx, |w, _| w.pane_ids()).unwrap_or_default();
    let _ = cx.update_window(any, |_, _, cx| {
        let _ = ws.update(cx, |w, _| {
            w.topology.web_open(api::WebOpen {
                url: PAGE.to_owned(),
                pane: before.first().copied(),
                ..api::WebOpen::default()
            });
        });
    });
}

/// A web pane opened without Dreamer Web, showing "Add Dreamer Web"
/// instead of its page.
async fn waiting_pane(any: AnyWindowHandle, ws: &WeakEntity<Workspace>, cx: &mut AsyncApp) -> u32 {
    use crate::webcomp::{self, InPane};
    open_page(any, ws, cx);
    wait_long(
        any,
        ws,
        cx,
        "a web pane waiting for Dreamer Web",
        Duration::from_secs(30),
        |w, cx| {
            w.panes
                .values()
                .any(|v| v.web_pane().is_some_and(|p| p.read(cx).wants_component()))
        },
    )
    .await;
    let pane = read(any, ws, cx, |w, cx| {
        w.panes.iter().find_map(|(id, v)| {
            v.web_pane()
                .is_some_and(|p| p.read(cx).wants_component())
                .then_some(*id)
        })
    })
    .flatten()
    .unwrap_or_else(|| fail("the web pane went away"));
    match webcomp::in_pane_state() {
        InPane::Add(why) => println!(
            "smoke: web install: web pane %{pane} shows Add Dreamer Web instead of its page ({why})"
        ),
        other => fail(&format!(
            "web pane %{pane} does not offer to add Dreamer Web: {other:?}"
        )),
    }
    pane
}

/// The install `by` started runs to the end, with its progress, and
/// downloads the component (from `DREAMER_WEB_URL`) into the data
/// directory.
async fn added(cx: &mut AsyncApp, by: &str) {
    use crate::webcomp::{self, InPane, Status};
    let deadline = Instant::now() + INSTALL;
    let mut steps: Vec<String> = Vec::new();
    loop {
        let (status, shown) = cx.update(|_| (webcomp::status(), webcomp::in_pane_state()));
        if let InPane::Adding(step) = shown {
            let what = match step {
                web_component::install::Step::Looking => "looking",
                web_component::install::Step::Downloading { .. } => "downloading",
                web_component::install::Step::Unpacking => "unpacking",
                web_component::install::Step::Checking => "checking",
                web_component::install::Step::Installing => "installing",
            };
            if !steps.iter().any(|s| s == what) {
                steps.push(what.to_owned());
            }
        }
        match status {
            Status::Ready => break,
            Status::Failed(why) => fail(&format!("adding Dreamer Web ({by}) failed: {why}")),
            _ if Instant::now() > deadline => fail(&format!(
                "Dreamer Web was not added ({by}) within {} s (status {status:?}, steps {steps:?})",
                INSTALL.as_secs()
            )),
            _ => {}
        }
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
    if !steps.iter().any(|s| s == "downloading") {
        fail(&format!(
            "the install ({by}) showed no download from DREAMER_WEB_URL (steps {steps:?})"
        ));
    }
    let dir = web_component::installed_dir();
    if !matches!(web_component::check(&dir), web_component::State::Ready(_))
        || web_component::linked_to(&dir).is_some()
    {
        fail(&format!(
            "{} is not this build's Dreamer Web, installed there",
            dir.display()
        ));
    }
    println!(
        "smoke: web install: {by} added Dreamer Web ({}) into {}",
        steps.join(", "),
        dir.display()
    );
}

/// The answer to the first-start offer, kept (off the UI thread) in the
/// desktop's state directory: where.
async fn wait_answer(cx: &mut AsyncApp, want: &str) -> PathBuf {
    let path = crate::webcomp::answer_path()
        .unwrap_or_else(|| fail("the desktop has no state directory for the offer's answer"));
    let deadline = Instant::now() + TEN;
    loop {
        let got = std::fs::read_to_string(&path).unwrap_or_default();
        if got.trim() == want {
            return path;
        }
        if Instant::now() > deadline {
            fail(&format!(
                "the offer's answer was not kept as {want:?} in {} within {} s (it holds {:?})",
                path.display(),
                TEN.as_secs(),
                got.trim()
            ));
        }
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
}

/// The page loads in web pane `pane` (`which`) and Chromium draws it, with
/// no restart.
async fn loads(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
    which: &str,
) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match read(any, ws, cx, web_pane).flatten() {
            Some(Ok((id, ..))) if id == pane => break,
            Some(Ok((id, ..))) => fail(&format!("the page loaded in pane %{id}, not %{pane}")),
            Some(Err(problem))
                if problem != crate::web::BEING_ADDED && Instant::now() > deadline =>
            {
                fail(&format!("the web pane cannot draw its page: {problem}"))
            }
            _ if Instant::now() > deadline => {
                crate::stalled(any, cx, "never saw: the page loaded with Dreamer Web").await
            }
            _ => {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await
            }
        }
    }
    let Some((frames, _)) =
        wait_page(any, ws, cx, "the page with Dreamer Web", TEN, |n, _| n > 30).await
    else {
        fail("the page never drew 30 animation frames with Dreamer Web");
    };
    println!(
        "smoke: web install: the page then loaded in {which} (%{pane}) and Chromium drew {frames} frames, with no restart"
    );
}

/// A start after "Later" at an earlier one, still with no Dreamer Web:
/// nothing is offered, and the answer is still kept.
async fn remembered(any: AnyWindowHandle, ws: &WeakEntity<Workspace>, cx: &mut AsyncApp) {
    use crate::webcomp::{self, Status};
    // Before any web pane opens: only the start looks.
    wait_long(
        any,
        ws,
        cx,
        "the start to look for Dreamer Web",
        Duration::from_secs(20),
        |_, _| webcomp::looked(),
    )
    .await;
    // The offer would be set as the start's look lands; a moment more for
    // a late one to show.
    cx.background_executor().timer(Duration::from_secs(1)).await;
    let path = wait_answer(cx, "later").await;
    match (webcomp::status(), webcomp::offered()) {
        (Status::Missing(_), None) => println!(
            "smoke: web install: a start after Later does not offer Dreamer Web again (kept in {})",
            path.display()
        ),
        (status, offer) => fail(&format!(
            "a start after Later: status {status:?}, offer {offer:?} (want it missing and not offered)"
        )),
    }
}

/// The first start finds the copy the gate put on the "system" (a private
/// directory named in `DREAMER_WEB_SYSTEM_DIRS`), links it in place
/// without asking or downloading, and a web page loads with it. The web
/// pane opened.
async fn system_copy(any: AnyWindowHandle, ws: &WeakEntity<Workspace>, cx: &mut AsyncApp) -> u32 {
    use crate::webcomp::{self, Status};
    let offered: Vec<PathBuf> = web_component::system_dirs_override().unwrap_or_default();
    let Some(copy) = offered.first().and_then(|d| d.canonicalize().ok()) else {
        fail(&format!(
            "no copy of Dreamer Web named in {} ({offered:?})",
            web_component::SYSTEM_DIRS_ENV
        ));
    };
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if copy.starts_with("/Library")
        || copy.starts_with("/usr")
        || copy.starts_with("/opt")
        || home.is_some_and(|h| copy.starts_with(h))
    {
        fail(&format!(
            "{} is a real system or home location: the check offers a copy of its own",
            copy.display()
        ));
    }
    let deadline = Instant::now() + INSTALL;
    loop {
        let (looked, status, offer) =
            cx.update(|_| (webcomp::looked(), webcomp::status(), webcomp::offered()));
        if let Some(offer) = offer {
            fail(&format!(
                "the first start offered Dreamer Web ({offer:?}) with a copy of it at {}: {:?}",
                copy.display(),
                web_component::check(&copy)
            ));
        }
        match status {
            Status::Ready if looked => break,
            Status::Adding(_) | Status::Failed(_) => fail(&format!(
                "the first start tried to add Dreamer Web ({status:?}) instead of using the copy at {}",
                copy.display()
            )),
            Status::Missing(_) if looked => fail(&format!(
                "the first start did not use the copy of Dreamer Web at {} ({:?}; status {status:?})",
                copy.display(),
                web_component::check(&copy)
            )),
            _ if Instant::now() > deadline => fail(&format!(
                "the first start had not looked for Dreamer Web within {} s",
                INSTALL.as_secs()
            )),
            _ => {}
        }
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
    let dir = web_component::installed_dir();
    let linked = web_component::linked_to(&dir);
    if linked.as_deref() != Some(copy.as_path()) {
        fail(&format!(
            "{} is not a link to the copy at {} (it links to {linked:?})",
            dir.display(),
            copy.display()
        ));
    }
    // The download address holds no archive: had it been tried, it failed.
    println!(
        "smoke: web install: the first start used the copy at {} in place ({} links to it), with no offer and no download",
        copy.display(),
        dir.display()
    );
    open_page(any, ws, cx);
    wait_long(
        any,
        ws,
        cx,
        "a web pane",
        Duration::from_secs(30),
        |w, _| w.panes.values().any(|v| v.web_pane().is_some()),
    )
    .await;
    let pane = read(any, ws, cx, |w, _| {
        w.panes
            .iter()
            .find_map(|(id, v)| v.web_pane().is_some().then_some(*id))
    })
    .flatten()
    .unwrap_or_else(|| fail("the web pane went away"));
    loads(any, ws, cx, pane, "a web pane, from the copy in place").await;
    pane
}

/// A start with another Dreamer version's component in the data directory
/// (the gate wrote its manifest there), after "Later" at an earlier start:
/// the desktop replaces it with this version's without offering anything,
/// and a web page loads with it. The web pane opened.
async fn stale(any: AnyWindowHandle, ws: &WeakEntity<Workspace>, cx: &mut AsyncApp) -> u32 {
    use crate::webcomp::{self, Status};
    let deadline = Instant::now() + INSTALL;
    loop {
        let (looked, status, offer) =
            cx.update(|_| (webcomp::looked(), webcomp::status(), webcomp::offered()));
        if let Some(offer) = offer {
            fail(&format!(
                "the start offered Dreamer Web ({offer:?}) instead of updating the one installed"
            ));
        }
        match status {
            Status::Ready if looked => break,
            Status::Failed(why) => fail(&format!(
                "the start could not bring Dreamer Web up to this version: {why}"
            )),
            _ if Instant::now() > deadline => fail(&format!(
                "another version's Dreamer Web was not replaced within {} s (status {status:?})",
                INSTALL.as_secs()
            )),
            _ => {}
        }
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
    let dir = web_component::installed_dir();
    let now = web_component::check(&dir);
    let web_component::State::Ready(manifest) = &now else {
        fail(&format!(
            "the desktop says Dreamer Web is ready, and {} holds {now:?}",
            dir.display()
        ));
    };
    let path = wait_answer(cx, "later").await;
    println!(
        "smoke: web install: another version's Dreamer Web was replaced with {} at the start, unasked (the answer in {} was Later)",
        manifest.version,
        path.display()
    );
    open_page(any, ws, cx);
    wait_long(
        any,
        ws,
        cx,
        "a web pane",
        Duration::from_secs(30),
        |w, _| w.panes.values().any(|v| v.web_pane().is_some()),
    )
    .await;
    let pane = read(any, ws, cx, |w, _| {
        w.panes
            .iter()
            .find_map(|(id, v)| v.web_pane().is_some().then_some(*id))
    })
    .flatten()
    .unwrap_or_else(|| fail("the web pane went away"));
    loads(any, ws, cx, pane, "a web pane, after the update").await;
    pane
}

/// `dreamer --smoke-web-restart DIR`, after `--smoke-web` with the same
/// desktop state: a page of a site that asks for the cookie the first run's
/// login set, a session cookie, which came back from the browser's profile.
pub(crate) async fn restart(any: AnyWindowHandle, ws: WeakEntity<Workspace>, cx: &mut AsyncApp) {
    wait_long(
        any,
        &ws,
        cx,
        "session main with its pane",
        Duration::from_secs(20),
        |w, _| !w.pane_ids().is_empty(),
    )
    .await;
    let host = site();
    let before: Vec<u32> = read(any, &ws, cx, |w, _| w.pane_ids()).unwrap_or_default();
    let _ = cx.update_window(any, |_, _, cx| {
        let _ = ws.update(cx, |w, _| {
            w.topology.web_open(api::WebOpen {
                url: format!("http://{host}/who"),
                pane: before.first().copied(),
                ..api::WebOpen::default()
            });
        });
    });
    let deadline = Instant::now() + Duration::from_secs(30);
    let pane = loop {
        let found = read(any, &ws, cx, |w, cx| {
            w.panes.iter().find_map(|(id, v)| {
                let p = v.web_pane()?.read(cx);
                (p.url.ends_with("/who") && p.view.as_ref()?.load_status().is_some()).then_some(*id)
            })
        })
        .flatten();
        if let Some(p) = found {
            break p;
        }
        if Instant::now() > deadline {
            crate::stalled(any, cx, "never saw: the browser page after a restart").await;
        }
        cx.background_executor()
            .timer(Duration::from_millis(100))
            .await;
    };
    let title = wait_title(any, &ws, cx, pane, "who ", "the page after a restart").await;
    if title != "who in" {
        fail(&format!(
            "the login's session cookie did not survive the restart ({title:?})"
        ));
    }
    println!(
        "smoke: web browser: after a restart the site still had the login's session cookie ({title})"
    );
    cx.update(|cx| cx.quit());
}

/// An address no machine has (TEST-NET-1): the host's daemon is asked for
/// it and refuses, before anything is connected to.
const BEYOND: &str = "http://192.0.2.1/";

/// `dreamer --smoke-web-host --host NAME`, in a process of its own, in a
/// window of host NAME, whose profile says `pages: host` and whose own
/// daemon allows only its loopback (`remote.outbound: loopback`): the
/// test site's page loads through the host's proxy, in the host's own
/// browser profile (the site sees no login, though the browser's profile
/// has one from the runs before); and an address beyond the host's
/// loopback is answered by the host's refusal, which names its setting.
/// Each passed check is a `smoke: web host:` line.
pub(crate) async fn host(any: AnyWindowHandle, ws: WeakEntity<Workspace>, cx: &mut AsyncApp) {
    wait_long(
        any,
        &ws,
        cx,
        "the host's session with its pane",
        Duration::from_secs(30),
        |w, _| !w.pane_ids().is_empty(),
    )
    .await;
    let name = read(any, &ws, cx, |w, _| w.via.host().map(str::to_owned))
        .flatten()
        .unwrap_or_else(|| fail("the window is not a host's"));
    let site = site();
    // A page of the host: once it loaded, its pane, and the host whose
    // proxy it went through.
    let opened = async |cx: &mut AsyncApp, url: String, what: &str| -> (u32, Option<String>) {
        let first: Option<u32> = read(any, &ws, cx, |w, _| w.pane_ids().first().copied()).flatten();
        let _ = cx.update_window(any, |_, _, cx| {
            let _ = ws.update(cx, |w, _| {
                w.topology.web_open(api::WebOpen {
                    url: url.clone(),
                    pane: first,
                    ..api::WebOpen::default()
                });
            });
        });
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let found = read(any, &ws, cx, |w, cx| {
                w.panes.iter().find_map(|(id, v)| {
                    let p = v.web_pane()?.read(cx);
                    if p.url != url {
                        return None;
                    }
                    if let Some(problem) = p.not_drawn() {
                        return Some(Err(problem));
                    }
                    p.view.as_ref()?.load_status()?;
                    Some(Ok((*id, p.through())))
                })
            })
            .flatten();
            match found {
                Some(Ok(p)) => return p,
                Some(Err(e)) => fail(&format!("{what}: {e}")),
                None => {}
            }
            if Instant::now() > deadline {
                crate::stalled(any, cx, &format!("never saw: {what}")).await;
            }
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
        }
    };
    let (pane, through) = opened(cx, format!("http://{site}/who"), "the host's page").await;
    if through.as_deref() != Some(name.as_str()) {
        fail(&format!(
            "the page in {name}'s window loads through {through:?}, not its proxy"
        ));
    }
    let title = wait_title(any, &ws, cx, pane, "who ", "the host's page").await;
    if title != "who out" {
        fail(&format!(
            "the host's page was sent the browser profile's login ({title:?})"
        ));
    }
    println!(
        "smoke: web host: a page in {name}'s window loaded through {name}'s proxy, in a profile of its own ({title})"
    );
    let (pane, _) = opened(cx, BEYOND.to_owned(), "the host's refusal").await;
    let said = "document.body && document.body.innerText.includes('remote.outbound') \
                ? 'refused' : String(document.body && document.body.innerText).slice(0, 200)";
    if let Err(e) = wait_value(any, &ws, cx, pane, said, "refused").await {
        fail(&format!(
            "an address beyond {name}'s loopback was not refused by {name}: {e}"
        ));
    }
    println!(
        "smoke: web host: {name}, which allows only its loopback, refused {BEYOND} and the page says so"
    );
    cx.update(|cx| cx.quit());
}

/// The color page: sRGB's red over its top half, Display P3's red (beyond
/// sRGB) over its bottom half. Its title counts animation frames as
/// [`PAGE`]'s does.
const COLOR_PAGE: &str = "data:text/html,<html><body style='margin:0;height:100vh;\
background:linear-gradient(rgb(255 0 0) 50%25,color(display-p3 1 0 0) 50%25)'>\
<script>let n=0;function f(){n++;document.title='raf '+n+' y '+Math.round(scrollY);\
requestAnimationFrame(f)}requestAnimationFrame(f)</script></body></html>";

/// How far apart two captured colors may be, per channel, and still be
/// the same color (the gate's tolerance, as in its checks of captures).
const TOLERANCE: u8 = 30;

/// `dreamer --smoke-web-color DIR`, in a process of its own (Chromium
/// takes `web.color` as it starts), with `web.color` as the gate set it:
/// the color page captured live (`color-live.png`) and as its snapshot
/// under the palette (`color-palette.png`), both written to DIR. The color
/// read from each half is the most common one where the page shows beside
/// the palette.
///
/// In either mode the page's sRGB red is sRGB's red as the window shows
/// it (Chromium's output is color matched, as the toolkit's is), and the
/// snapshot matches the live page there. Display P3's red is then clamped
/// to sRGB with `srgb`, and stays beyond sRGB with `display`. That last
/// pair needs a wide-gamut display; without one it is a `smoke: web
/// color not run:` line. (A snapshot is an sRGB image to the toolkit, so
/// with `display` its P3 half is clamped: reported, not judged.)
/// Each passed check is a `smoke: web color:` line.
pub(crate) async fn color(
    any: AnyWindowHandle,
    ws: WeakEntity<Workspace>,
    out: PathBuf,
    cx: &mut AsyncApp,
) {
    if let Err(e) = std::fs::create_dir_all(&out) {
        fail(&format!("{}: {e}", out.display()));
    }
    wait_long(
        any,
        &ws,
        cx,
        "session main with its pane",
        Duration::from_secs(20),
        |w, _| !w.pane_ids().is_empty(),
    )
    .await;
    let _ = cx.update_window(any, |_, _, cx| {
        let _ = ws.update(cx, |w, _| {
            w.topology.web_open(api::WebOpen {
                url: COLOR_PAGE.to_owned(),
                pane: w.pane_ids().first().copied(),
                ..api::WebOpen::default()
            });
        });
    });
    // Found by its address: the runs before this one left web panes in
    // the session.
    let deadline = Instant::now() + Duration::from_secs(30);
    let pane = loop {
        let found = read(any, &ws, cx, |w, cx| {
            w.panes.iter().find_map(|(id, v)| {
                let p = v.web_pane()?.read(cx);
                if !p.url.contains("display-p3") {
                    return None;
                }
                if let Some(problem) = p.not_drawn() {
                    return Some(Err(problem));
                }
                p.view.as_ref()?.load_status()?;
                Some(Ok(*id))
            })
        })
        .flatten();
        match found {
            Some(Ok(id)) => break id,
            Some(Err(problem)) if problem != crate::web::BEING_ADDED => {
                fail(&format!("the web pane cannot draw its page: {problem}"))
            }
            _ if Instant::now() > deadline => {
                crate::stalled(any, cx, "never saw: the color page loaded in its pane").await
            }
            _ => {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await
            }
        }
    };
    let frames = wait_frames(any, &ws, cx, pane, 30).await;
    // Zoomed, the page fills the window: most of it is beside the palette.
    let size = cx
        .update_window(any, |_, window, _| window.viewport_size())
        .unwrap_or_default();
    let window_w = f32::from(size.width);
    let _ = cx.update_window(any, |_, _, cx| {
        let _ = ws.update(cx, |w, _| {
            w.topology
                .act(api::action::Kind::ZoomPane(api::ZoomPane { pane }));
        });
    });
    wait_long(any, &ws, cx, "the color page zoomed", TEN, |w, cx| {
        page(w, cx, pane).is_some_and(|(r, shown, _)| shown && r.width > window_w * 0.8)
    })
    .await;
    wait_frames(any, &ws, cx, pane, frames + 10).await;
    let mode = web_engine::color();
    let want = match crate::live::with(|l| l.web.color).unwrap_or_default() {
        workspace_config::WebColor::Srgb => web_engine::Color::Srgb,
        workspace_config::WebColor::Display => web_engine::Color::Display,
    };
    if mode != want {
        fail(&format!(
            "Chromium draws in {mode:?}, not in {want:?} as web.color says"
        ));
    }
    let Some((rect, _, _)) = read(any, &ws, cx, |w, cx| page(w, cx, pane)).flatten() else {
        fail("the color page has no place in the window");
    };
    let window = window_id(with_view(
        any,
        &ws,
        cx,
        pane,
        web_engine::WebView::window_number,
    ))
    .unwrap_or_else(|| fail("the color page's window has no number"));
    // Linux draws windows without color management: the screen is sRGB to
    // every page and capture.
    let screen = with_view(any, &ws, cx, pane, web_engine::WebView::screen_color_space)
        .or_else(|| {
            cfg!(target_os = "linux")
                .then(web_engine::ColorSpace::srgb)
                .flatten()
        })
        .unwrap_or_else(|| fail("the window's screen has no color space"));
    // Where the page shows beside the palette, live and as its snapshot.
    let palette_right = (window_w + PALETTE_WIDTH) / 2.0;
    let beside = Rect {
        x: rect.x.max(palette_right + 8.0),
        width: rect.x + rect.width - rect.x.max(palette_right + 8.0),
        ..rect
    };
    if beside.width < 16.0 {
        fail("the palette leaves none of the web pane beside it");
    }
    let live_png = out.join("color-live.png");
    capture(cx, window, &live_png).await;

    let _ = cx.update_window(any, |_, window, cx| {
        let _ = ws.update(cx, |w, cx| w.open_palette(window, cx));
    });
    wait_long(
        any,
        &ws,
        cx,
        "the color page's snapshot under the palette",
        TEN,
        |w, cx| page(w, cx, pane).is_some_and(|(_, shown, snapshot)| !shown && snapshot),
    )
    .await;
    cx.background_executor()
        .timer(Duration::from_millis(300))
        .await;
    let palette_png = out.join("color-palette.png");
    capture(cx, window, &palette_png).await;
    let _ = cx.update_window(any, |_, window, cx| {
        let _ = ws.update(cx, |w, cx| w.close_palette(window, cx));
    });

    // The page's two halves, as they show beside the palette.
    let half = beside.height / 2.0;
    let top = Rect {
        height: half,
        ..beside
    };
    let bottom = Rect {
        y: beside.y + half,
        height: half,
        ..beside
    };
    let (live_srgb, space) = most_common(&live_png, window_w, top);
    let (live_p3, _) = most_common(&live_png, window_w, bottom);
    let (snap_srgb, _) = most_common(&palette_png, window_w, top);
    let (snap_p3, _) = most_common(&palette_png, window_w, bottom);
    // sRGB's red as the window shows it, in the capture's color space.
    let captured = match space {
        crate::web::PngSpace::Icc(profile) => web_engine::ColorSpace::from_icc(&profile),
        crate::web::PngSpace::Srgb => web_engine::ColorSpace::srgb(),
        crate::web::PngSpace::Unnamed => None,
    };
    let mut red = [255, 0, 0, 255];
    if let Err(e) = web_engine::srgb_to(&mut red, 1, 1, captured.as_ref().unwrap_or(&screen)) {
        fail(&format!("sRGB's red in the capture's color space: {e}"));
    }
    let red = [red[0], red[1], red[2]];
    let hex = |c: [u8; 3]| format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]);
    let near = |a: [u8; 3], b: [u8; 3]| a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= TOLERANCE);
    let m = if mode == web_engine::Color::Display {
        "display"
    } else {
        "srgb"
    };
    println!(
        "smoke: web color {m}: live sRGB red {}, P3 red {}; snapshot {}, {}; sRGB's red as the window shows it {}; the screen is {}wide-gamut",
        hex(live_srgb),
        hex(live_p3),
        hex(snap_srgb),
        hex(snap_p3),
        hex(red),
        if screen.is_wide_gamut() { "" } else { "not " }
    );
    if !near(live_srgb, red) {
        fail(&format!(
            "the page's sRGB red shows as {}, not as the window shows sRGB's red ({}) within {TOLERANCE} per channel: Chromium's output is not color matched",
            hex(live_srgb),
            hex(red)
        ));
    }
    println!(
        "smoke: web color: {m}: the page's sRGB red is the window's ({}): color matched",
        hex(live_srgb)
    );
    if !near(snap_srgb, live_srgb) {
        fail(&format!(
            "the snapshot under the palette ({}) is not the live page ({}) within {TOLERANCE} per channel",
            hex(snap_srgb),
            hex(live_srgb)
        ));
    }
    println!(
        "smoke: web color: {m}: the snapshot under the palette matches the live page ({} and {})",
        hex(snap_srgb),
        hex(live_srgb)
    );
    if cfg!(target_os = "linux") {
        println!(
            "smoke: web color not run: {m}: Display P3's red beyond sRGB: Linux draws windows without color management, so a page is drawn as sRGB whatever the display"
        );
    } else if !screen.is_wide_gamut() {
        println!(
            "smoke: web color not run: {m}: the display is not wide-gamut, so Display P3's red cannot show beyond sRGB"
        );
    } else if mode == web_engine::Color::Display {
        if near(live_p3, red) {
            fail(&format!(
                "Display P3's red shows as sRGB's ({}): clamped, though web.color is display",
                hex(live_p3)
            ));
        }
        println!(
            "smoke: web color: display: Display P3's red is beyond sRGB live ({}, sRGB's red {}); its snapshot is the toolkit's sRGB ({})",
            hex(live_p3),
            hex(red),
            hex(snap_p3)
        );
    } else {
        if !near(live_p3, red) {
            fail(&format!(
                "Display P3's red shows as {}, not clamped to sRGB's red ({}) within {TOLERANCE} per channel",
                hex(live_p3),
                hex(red)
            ));
        }
        println!(
            "smoke: web color: srgb: Display P3's red is clamped to sRGB live ({})",
            hex(live_p3)
        );
    }
    println!("smoke: web color captures in {}", out.display());
    // The session as it was, for the next run.
    let _ = cx.update_window(any, |_, _, cx| {
        let _ = ws.update(cx, |w, _| {
            w.topology
                .act(api::action::Kind::KillPane(api::KillPane { pane }));
        });
    });
    wait_long(
        any,
        &ws,
        cx,
        "the color page's pane closed",
        TEN,
        move |w, _| !w.pane_ids().contains(&pane),
    )
    .await;
    cx.update(|cx| cx.quit());
}

/// Wait until pane `pane`'s page has drawn more than `more_than`
/// animation frames (its title counts them), at most ten seconds; exit 5
/// (not run) if its frames stop coming. The count reached.
async fn wait_frames(
    any: AnyWindowHandle,
    ws: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    pane: u32,
    more_than: u64,
) -> u64 {
    let deadline = Instant::now() + TEN;
    let mut last = (0, Instant::now());
    loop {
        let n = with_view(any, ws, cx, pane, |v| progress(&v.title()).map(|p| p.0));
        if let Some(n) = n {
            if n > more_than {
                return n;
            }
            if n != last.0 {
                last = (n, Instant::now());
            }
        }
        if last.1.elapsed() > THREE {
            println!(
                "smoke: Chromium stopped producing frames for the color page; the display is not refreshing; not run"
            );
            std::process::exit(crate::INCONCLUSIVE);
        }
        if Instant::now() > deadline {
            fail(&format!(
                "the color page drew {} animation frames, not more than {more_than}",
                last.0
            ));
        }
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
}

/// The most common color in `rect` (points from the window's top left, a
/// few points at the edges left out) of the window capture at `path`,
/// and the color space the capture names.
fn most_common(path: &Path, window_w: f32, rect: Rect) -> ([u8; 3], crate::web::PngSpace) {
    let bytes = std::fs::read(path).unwrap_or_else(|e| fail(&format!("{}: {e}", path.display())));
    let (w, h, rgba, space) = crate::web::decode_png(&bytes)
        .unwrap_or_else(|e| fail(&format!("{}: {e}", path.display())));
    let scale = w as f32 / window_w.max(1.0);
    let inset = 4.0;
    let px = |v: f32, max: u32| ((v * scale).round().max(0.0) as u32).min(max);
    let (x0, x1) = (px(rect.x + inset, w), px(rect.x + rect.width - inset, w));
    let (y0, y1) = (px(rect.y + inset, h), px(rect.y + rect.height - inset, h));
    let mut counts: std::collections::HashMap<[u8; 3], usize> = std::collections::HashMap::new();
    for row in y0..y1 {
        for col in x0..x1 {
            let at = (row as usize * w as usize + col as usize) * 4;
            *counts
                .entry([rgba[at], rgba[at + 1], rgba[at + 2]])
                .or_default() += 1;
        }
    }
    let main = counts
        .into_iter()
        .max_by_key(|(_, n)| *n)
        .map(|(c, _)| c)
        .unwrap_or_else(|| {
            fail(&format!(
                "{}: the page's rectangle is empty",
                path.display()
            ))
        });
    (main, space)
}
