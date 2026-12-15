//! Pinned panes through a real daemon and an isolated tmux: a pin is
//! added across its side of every window created after it came into
//! force, without moving focus; windows that were open are left alone
//! unless the pin says `existing: true`; a pin closed in one window stays
//! closed there and nowhere else; `pins.show` and `pins.hide` work one
//! window; editing `pinned:` applies live.

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use api::{Request, Response};
use client::Client;
use tmux_backend::TmuxServer;
use tmux_backend::server::tmux_program;

const EXE: &str = env!("CARGO_BIN_EXE_dreamerd");

const BASE: &str = "tiers:
  cold_after: never
  warm_limit: none
  warm_memory: none
";

struct Setup {
    root: PathBuf,
    tmux: TmuxServer,
    daemon: Child,
}

impl Setup {
    fn new(settings: &str) -> Setup {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let root = PathBuf::from(format!(
            "/tmp/drm-pins-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("config")).expect("root");
        // `{ROOT}` in the settings is this test's own directory.
        let settings = settings.replace("{ROOT}", &root.display().to_string());
        std::fs::write(root.join("config/dreamer.yaml"), settings).expect("settings");
        let tmux = TmuxServer::start(100, 30, "/bin/sh").expect("tmux");
        let daemon = Command::new(EXE)
            .args(["--background", "--tmux-socket", tmux.socket(), "--tmux"])
            .arg(tmux_program())
            .env("DREAMER_RUNTIME_DIR", root.join("rt"))
            .env("DREAMER_STATE_DIR", root.join("st"))
            .env("DREAMER_DATA_DIR", root.join("data"))
            .env("DREAMER_CONFIG_DIR", root.join("config"))
            .env("DREAMER_FORBID_DEFAULT_TMUX", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("dreamerd");
        Setup { root, tmux, daemon }
    }

    fn settings(&self, text: &str) {
        std::fs::write(self.root.join("config/dreamer.yaml"), text).expect("settings");
    }

    async fn client(&self) -> Client {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match Client::connect(&self.root.join("rt/dreamerd.sock"), "test").await {
                Ok(c) => return c,
                Err(_) if Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(50)).await
                }
                Err(e) => panic!("daemon never answered: {e}"),
            }
        }
    }

    /// A new window in session `main`, named `name`; returns its id.
    fn window(&self, name: &str) -> u32 {
        let id = self
            .tmux
            .run_checked(&[
                "new-window",
                "-t",
                "main:",
                "-n",
                name,
                "-P",
                "-F",
                "#{window_id}",
                "/bin/sh",
            ])
            .expect("new window");
        id.trim()
            .trim_start_matches('@')
            .parse()
            .expect("window id")
    }

    fn kill(&self, pane: u32) {
        self.tmux
            .run_checked(&["kill-pane", "-t", &format!("%{pane}")])
            .expect("kill");
    }
}

impl Drop for Setup {
    fn drop(&mut self) {
        if let Some(pid) = std::fs::read_to_string(self.root.join("rt/dreamerd.lock"))
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .filter(|p| platform::process_alive(*p))
        {
            let _ = Command::new("kill").arg(pid.to_string()).status();
        }
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

async fn topology(c: &Client) -> api::Topology {
    match c
        .call(Request::TmuxTopology(api::TopologyParams::default()))
        .await
    {
        Ok(Response::TmuxTopology(t)) => t,
        other => panic!("topology: {other:?}"),
    }
}

/// The pinned panes named `pin` in window `w`.
fn pinned<'a>(t: &'a api::Topology, w: u32, pin: &str) -> Vec<&'a api::Pane> {
    t.panes
        .iter()
        .filter(|p| p.window == w && p.pin.as_deref() == Some(pin))
        .collect()
}

/// Wait until `done` holds for the topology; return it.
async fn until(c: &Client, what: &str, done: impl Fn(&api::Topology) -> bool) -> api::Topology {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let t = topology(c).await;
        if done(&t) {
            return t;
        }
        assert!(Instant::now() < deadline, "never {what}: {t:#?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Nothing changes for a while: `held` keeps holding.
async fn stays(c: &Client, what: &str, held: impl Fn(&api::Topology) -> bool) {
    let deadline = Instant::now() + Duration::from_millis(800);
    while Instant::now() < deadline {
        let t = topology(c).await;
        assert!(held(&t), "{what}: {t:#?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn window(t: &api::Topology, w: u32) -> &api::Window {
    t.windows
        .iter()
        .find(|x| x.id == w)
        .unwrap_or_else(|| panic!("no window @{w}"))
}

async fn pins(c: &Client, req: api::PinsRequest, show: bool) -> api::PinChange {
    let r = if show {
        c.call(Request::PinsShow(req)).await
    } else {
        c.call(Request::PinsHide(req)).await
    };
    match r {
        Ok(Response::PinsShow(ch) | Response::PinsHide(ch)) => ch,
        other => panic!("pins: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pin_goes_into_each_new_window_and_leaves_open_ones_alone() {
    let s = Setup::new(&format!(
        "{BASE}pinned:
  - {{exec: [sleep, '600'], side: right, name: side}}
  - {{web: 'http://localhost:9/board', side: bottom, size: 6, windows: {{except: [scratch]}}}}
"
    ));
    let c = s.client().await;
    let t = topology(&c).await;
    let first = t.windows[0].id;

    // A new window: both pins, across their sides; focus unchanged.
    let w = s.window("work");
    let t = until(&c, "pinned the new window", |t| {
        pinned(t, w, "side").len() == 1 && pinned(t, w, "localhost").len() == 1
    })
    .await;
    let win = window(&t, w);
    let side = pinned(&t, w, "side")[0];
    assert_eq!(side.left + side.width, win.width, "at the right");
    assert_eq!(side.top, 0);
    let board = pinned(&t, w, "localhost")[0];
    assert_eq!(board.top + board.height, win.height, "at the bottom");
    assert_eq!(board.height, 6, "a fixed size");
    assert_eq!(
        board.web.as_deref(),
        Some("http://localhost:9/board"),
        "a web pane"
    );
    assert!(
        side.height >= win.height - board.height - 1,
        "full height above the bottom pin: {side:?}"
    );
    let own = win
        .panes
        .iter()
        .find(|p| t.panes.iter().any(|x| x.id == **p && x.pin.is_none()))
        .copied();
    assert_eq!(win.active_pane, own, "focus stays on the window's own pane");

    // The window that was open before stays as it was.
    stays(&c, "the open window got no pin", |t| {
        window(t, first).panes.len() == 1
    })
    .await;

    // A window named in `except` gets only the other pin.
    let scratch = s.window("scratch");
    let t = until(&c, "pinned scratch", |t| {
        pinned(t, scratch, "side").len() == 1
    })
    .await;
    assert!(pinned(&t, scratch, "localhost").is_empty());

    // `existing: true`, added live, reaches the open windows too.
    s.settings(&format!(
        "{BASE}pinned:
  - {{exec: [sleep, '600'], side: right, name: side}}
  - {{exec: [sleep, '601'], side: left, size: 20%, name: notes, existing: true}}
"
    ));
    let t = until(&c, "pinned every window with notes", |t| {
        [first, w, scratch]
            .iter()
            .all(|w| pinned(t, *w, "notes").len() == 1)
    })
    .await;
    let notes = pinned(&t, first, "notes")[0];
    assert_eq!((notes.left, notes.top), (0, 0), "at the left");
    assert!(
        pinned(&t, w, "localhost").is_empty(),
        "a removed pin's panes close"
    );
    assert!(
        pinned(&t, first, "side").is_empty(),
        "a pin without `existing` still leaves the first window alone"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pin_closed_in_one_window_stays_closed_there_until_shown() {
    let s = Setup::new(&format!(
        "{BASE}pinned:\n  - {{exec: [sleep, '600'], name: meter}}\n"
    ));
    let c = s.client().await;
    // The daemon connects to tmux on first use; windows made before that
    // were open when the pin came into force.
    topology(&c).await;
    let a = s.window("a");
    let b = s.window("b");
    let t = until(&c, "pinned both windows", |t| {
        pinned(t, a, "meter").len() == 1 && pinned(t, b, "meter").len() == 1
    })
    .await;

    // Closed in a: it stays closed there; b keeps its own.
    s.kill(pinned(&t, a, "meter")[0].id);
    until(&c, "closed in a", |t| pinned(t, a, "meter").is_empty()).await;
    stays(&c, "a stays without it and b keeps it", |t| {
        pinned(t, a, "meter").is_empty() && pinned(t, b, "meter").len() == 1
    })
    .await;
    let listed = match c.call(Request::PinsList(api::PinsRequest::default())).await {
        Ok(Response::PinsList(l)) => l,
        other => panic!("list: {other:?}"),
    };
    assert_eq!(listed.pins[0].name, "meter");
    assert_eq!(listed.pins[0].windows, vec![b]);
    assert_eq!(listed.pins[0].hidden, vec![a]);

    // Shown again in a, by name or as the only pin.
    let ch = pins(
        &c,
        api::PinsRequest {
            window: Some(a),
            ..api::PinsRequest::default()
        },
        true,
    )
    .await;
    let pane = ch.pane.expect("shown");
    let t = until(&c, "back in a", |t| pinned(t, a, "meter").len() == 1).await;
    assert_eq!(pinned(&t, a, "meter")[0].id, pane);

    // Hidden in b through the API: closed there, and not added back.
    let ch = pins(
        &c,
        api::PinsRequest {
            name: Some("meter".into()),
            window: Some(b),
            ..api::PinsRequest::default()
        },
        false,
    )
    .await;
    assert_eq!(ch.pane, None);
    stays(&c, "hidden in b", |t| pinned(t, b, "meter").is_empty()).await;

    // An unknown pin is refused with its name.
    let err = c
        .call(Request::PinsShow(api::PinsRequest {
            name: Some("nope".into()),
            window: Some(a),
            ..api::PinsRequest::default()
        }))
        .await
        .expect_err("unknown pin");
    assert!(err.to_string().contains("nope"), "{err}");

    // Removing the pin closes its panes everywhere.
    s.settings(BASE);
    until(&c, "every meter closed", |t| {
        t.panes.iter().all(|p| p.pin.is_none())
    })
    .await;
}

impl Setup {
    fn resize_window(&self, w: u32, cols: u32) {
        self.tmux
            .run_checked(&[
                "resize-window",
                "-t",
                &format!("@{w}"),
                "-x",
                &cols.to_string(),
            ])
            .expect("resize window");
    }

    fn resize_pane(&self, pane: u32, cols: u32) {
        self.tmux
            .run_checked(&[
                "resize-pane",
                "-t",
                &format!("%{pane}"),
                "-x",
                &cols.to_string(),
            ])
            .expect("resize pane");
    }
}

fn width_of(t: &api::Topology, w: u32, pin: &str) -> Option<u32> {
    pinned(t, w, pin).first().map(|p| p.width)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fixed_pin_keeps_its_size_a_share_scales_and_the_users_size_stays() {
    let s = Setup::new(&format!(
        "{BASE}pinned:
  - {{exec: [sleep, '600'], side: right, size: 30, name: fixed}}
  - {{exec: [sleep, '601'], side: left, size: 20%, name: share}}
"
    ));
    let c = s.client().await;
    topology(&c).await;
    let a = s.window("a");
    let b = s.window("b");
    for w in [a, b] {
        until(&c, "both pins at their sizes", |t| {
            width_of(t, w, "fixed") == Some(30) && width_of(t, w, "share") == Some(20)
        })
        .await;
    }

    // The window narrows: tmux would take it all from the last pane; the
    // fixed pin keeps 30 and the share becomes a fifth of 70.
    s.resize_window(a, 70);
    until(&c, "sizes kept after the window narrowed", |t| {
        width_of(t, a, "fixed") == Some(30) && width_of(t, a, "share") == Some(14)
    })
    .await;
    s.resize_window(a, 100);
    until(&c, "sizes kept after the window widened", |t| {
        width_of(t, a, "fixed") == Some(30) && width_of(t, a, "share") == Some(20)
    })
    .await;

    // The user widens the fixed pin in b: that size stays, through a
    // window resize, and a is unaffected.
    let t = topology(&c).await;
    s.resize_pane(pinned(&t, b, "fixed")[0].id, 45);
    until(&c, "the user's size", |t| {
        width_of(t, b, "fixed") == Some(45)
    })
    .await;
    stays(&c, "the user's size stays", |t| {
        width_of(t, b, "fixed") == Some(45) && width_of(t, a, "fixed") == Some(30)
    })
    .await;

    // A new configured size reaches the pins the user did not size.
    s.settings(&format!(
        "{BASE}pinned:
  - {{exec: [sleep, '600'], side: right, size: 36, name: fixed}}
  - {{exec: [sleep, '601'], side: left, size: 20%, name: share}}
"
    ));
    until(&c, "the new size in a", |t| {
        width_of(t, a, "fixed") == Some(36)
    })
    .await;
    stays(&c, "b keeps the user's size", |t| {
        width_of(t, b, "fixed") == Some(45)
    })
    .await;
}

/// `run:` types the command into the pane's shell and nothing else: the
/// shell runs exactly what the pin says.
#[tokio::test(flavor = "multi_thread")]
async fn a_pinned_run_command_is_typed_as_written() {
    let s = Setup::new(&format!(
        "{BASE}pinned:\n  - {{run: 'echo -l pinned > {{ROOT}}/ran', name: typed}}\n"
    ));
    let ran = s.root.join("ran");
    let c = s.client().await;
    // The daemon has seen the windows that were open before this one.
    topology(&c).await;
    let w = s.window("work");
    until(&c, "pinned the new window", |t| {
        pinned(t, w, "typed").len() == 1
    })
    .await;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        // The shell makes the file before `echo` writes to it.
        if std::fs::read_to_string(&ran).is_ok_and(|t| t == "-l pinned\n") {
            break;
        }
        assert!(Instant::now() < deadline, "the pinned command never ran");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Hiding a pin and showing it again leaves the window's other panes the
/// sizes they had: closing the pin's pane gives its room to a neighbour,
/// and adding it back would take room from wherever tmux finds it.
#[tokio::test(flavor = "multi_thread")]
async fn hiding_and_showing_a_pin_keeps_the_other_panes_sizes() {
    let s = Setup::new(&format!(
        "{BASE}pinned:\n  - {{exec: [sleep, '600'], name: meter, side: right, size: 20}}\n"
    ));
    let c = s.client().await;
    topology(&c).await;
    let w = s.window("work");
    s.resize_window(w, 160);
    let t = until(&c, "the pin in the window", |t| {
        pinned(t, w, "meter").len() == 1
    })
    .await;
    // Two panes of the user's, the first made narrow.
    let first = t
        .panes
        .iter()
        .find(|p| p.window == w && p.pin.is_none())
        .expect("a pane")
        .id;
    s.tmux
        .run_checked(&[
            "split-window",
            "-h",
            "-d",
            "-t",
            &format!("%{first}"),
            "/bin/sh",
        ])
        .expect("split");
    s.resize_pane(first, 31);
    let widths = |t: &api::Topology| -> Vec<(u32, u32)> {
        let mut v: Vec<(u32, u32)> = t
            .panes
            .iter()
            .filter(|p| p.window == w && p.pin.is_none())
            .map(|p| (p.id, p.width))
            .collect();
        v.sort_unstable();
        v
    };
    // The sizes to compare with are the settled ones: the window was
    // widened after the pin went in, and the daemon gives the pin its 20
    // columns again a moment after tmux reports the new width. Until then
    // the second pane is narrower than it is about to be.
    let t = until(&c, "the narrow pane beside the pin at its size", |t| {
        widths(t).len() == 2
            && widths(t)[0].1 == 31
            && window(t, w).width == 160
            && width_of(t, w, "meter") == Some(20)
    })
    .await;
    let before = widths(&t);

    let request = || api::PinsRequest {
        name: Some("meter".into()),
        window: Some(w),
        ..api::PinsRequest::default()
    };
    pins(&c, request(), false).await;
    until(&c, "the pin hidden", |t| pinned(t, w, "meter").is_empty()).await;
    pins(&c, request(), true).await;
    let what = format!("the pin back with the sizes as they were ({before:?})");
    let t = until(&c, &what, |t| {
        pinned(t, w, "meter").len() == 1 && widths(t) == before
    })
    .await;
    assert_eq!(widths(&t), before);
}

/// Several pins on one side each keep the size they were given, a number
/// of cells exactly and a share as a share of the window; and hiding and
/// showing them leaves every pane as wide as it was.
#[tokio::test(flavor = "multi_thread")]
async fn several_pins_on_a_side_keep_their_sizes_through_hide_and_show() {
    let s = Setup::new(&format!(
        "{BASE}pinned:
  - {{exec: [sleep, '600'], side: left, size: 20, name: cells}}
  - {{exec: [sleep, '601'], side: left, size: 10%, name: share}}
  - {{exec: [sleep, '602'], side: right, size: 15, name: far}}
"
    ));
    let c = s.client().await;
    topology(&c).await;
    let w = s.window("work");
    s.resize_window(w, 200);
    let sized = |t: &api::Topology| {
        window(t, w).width == 200
            && width_of(t, w, "cells") == Some(20)
            && width_of(t, w, "share") == Some(20)
            && width_of(t, w, "far") == Some(15)
    };
    let t = until(&c, "the three pins at their sizes", sized).await;
    let shell = |t: &api::Topology| -> Vec<u32> {
        t.panes
            .iter()
            .filter(|p| p.window == w && p.pin.is_none())
            .map(|p| p.width)
            .collect()
    };
    // 200 columns less the pins and the three lines between the panes.
    assert_eq!(shell(&t), [142], "{t:?}");
    stays(&c, "the sizes stay", sized).await;

    let request = |name: &str| api::PinsRequest {
        name: Some(name.into()),
        window: Some(w),
        ..api::PinsRequest::default()
    };
    // One hidden: the others keep theirs, and its room goes to the shell.
    pins(&c, request("share"), false).await;
    let t = until(&c, "one pin hidden, the others as they were", |t| {
        pinned(t, w, "share").is_empty()
            && width_of(t, w, "cells") == Some(20)
            && width_of(t, w, "far") == Some(15)
    })
    .await;
    assert_eq!(shell(&t), [163], "{t:?}");
    pins(&c, request("cells"), false).await;
    until(&c, "two pins hidden", |t| {
        pinned(t, w, "cells").is_empty() && width_of(t, w, "far") == Some(15)
    })
    .await;
    pins(&c, request("share"), true).await;
    pins(&c, request("cells"), true).await;
    let t = until(&c, "the pins back at their sizes", sized).await;
    assert_eq!(shell(&t), [142], "{t:?}");
    stays(&c, "the sizes stay after showing them", sized).await;
}

/// A window goes when the last pane of the user's own in it closes: no
/// tab is left holding pinned panes alone. Other windows keep theirs.
#[tokio::test(flavor = "multi_thread")]
async fn a_window_left_with_pinned_panes_alone_closes() {
    let s = Setup::new(&format!(
        "{BASE}pinned:
  - {{exec: [sleep, '600'], side: right, size: 20, name: meter}}
  - {{exec: [sleep, '601'], side: bottom, size: 5, name: log}}
"
    ));
    let c = s.client().await;
    topology(&c).await;
    let (a, b) = (s.window("a"), s.window("b"));
    let t = until(&c, "both pins in both windows", |t| {
        [a, b]
            .iter()
            .all(|w| pinned(t, *w, "meter").len() == 1 && pinned(t, *w, "log").len() == 1)
    })
    .await;
    let own = |t: &api::Topology, w: u32| -> Vec<u32> {
        t.panes
            .iter()
            .filter(|p| p.window == w && p.pin.is_none())
            .map(|p| p.id)
            .collect()
    };
    s.kill(own(&t, a)[0]);
    let t = until(&c, "the window gone with its last own pane", |t| {
        !t.windows.iter().any(|w| w.id == a)
    })
    .await;
    assert!(!t.panes.iter().any(|p| p.window == a), "{t:?}");
    stays(&c, "the other window keeps its panes", |t| {
        own(t, b).len() == 1 && pinned(t, b, "meter").len() == 1 && pinned(t, b, "log").len() == 1
    })
    .await;
}
