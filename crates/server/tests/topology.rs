//! Topology push: after `tmux.watch`, a client follows every
//! change, including ones made by an ordinary tmux client, without polling.

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use api::{Request, Response};
use client::{Client, Pushed};
use prost::Message;
use replica::topology::SizeAnswer;
use tmux_backend::TmuxServer;
use tmux_backend::server::tmux_program;
use tokio::sync::mpsc::Receiver;

const EXE: &str = env!("CARGO_BIN_EXE_dreamerd");

struct Setup {
    root: PathBuf,
    tmux: TmuxServer,
    daemon: Child,
}

impl Setup {
    fn new() -> Setup {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let root = PathBuf::from(format!(
            "/tmp/drm-tp-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("root");
        let tmux = TmuxServer::start(100, 30, "/bin/sh").expect("tmux");
        tmux.run_checked(&["set-option", "-g", "default-shell", "/bin/sh"])
            .expect("shell");
        let daemon = Setup::daemon(&root, &tmux);
        Setup { root, tmux, daemon }
    }

    fn daemon(root: &std::path::Path, tmux: &TmuxServer) -> Child {
        Command::new(EXE)
            .args(["--background", "--tmux-socket", tmux.socket(), "--tmux"])
            .arg(tmux_program())
            .env("DREAMER_RUNTIME_DIR", root.join("rt"))
            .env("DREAMER_STATE_DIR", root.join("st"))
            // Its own configuration too: never the user's pins, settings or apps.
            .env("DREAMER_CONFIG_DIR", root.join("cfg"))
            .env("DREAMER_FORBID_DEFAULT_TMUX", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("dreamerd")
    }

    fn socket(&self) -> PathBuf {
        self.root.join("rt/dreamerd.sock")
    }

    /// Stop the daemon and start another on the same tmux server: what
    /// the first kept in memory (who sizes which window) is gone.
    async fn restart_daemon(&mut self) {
        let c = self.client().await;
        let _ = c.call(Request::DaemonShutdown(api::Empty {})).await;
        drop(c);
        let _ = self.daemon.wait();
        let deadline = Instant::now() + Duration::from_secs(5);
        while self.socket().exists() {
            assert!(Instant::now() < deadline, "the daemon did not stop");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        self.daemon = Setup::daemon(&self.root, &self.tmux);
    }

    async fn client(&self) -> Client {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match Client::connect(&self.socket(), "test").await {
                Ok(c) => return c,
                Err(_) if Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(50)).await
                }
                Err(e) => panic!("daemon never answered: {e}"),
            }
        }
    }

    /// An ordinary tmux client command (not through the daemon).
    fn tmux(&self, args: &[&str]) {
        self.tmux.run_checked(args).expect("tmux command");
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

/// The next `tmux.topology` event; `None` if none arrives within `wait`.
async fn next_update(rx: &mut Receiver<Pushed>, wait: Duration) -> Option<api::TopologyUpdate> {
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        match tokio::time::timeout_at(deadline, rx.recv()).await {
            Ok(Some(Pushed::Event { topic, payload, .. })) if topic == "tmux.topology" => {
                return api::TopologyUpdate::decode(payload.as_slice()).ok();
            }
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => return None,
        }
    }
}

/// Wait for an update satisfying `want`; returns it.
async fn until(
    rx: &mut Receiver<Pushed>,
    what: &str,
    want: impl Fn(&api::Topology) -> bool,
) -> api::TopologyUpdate {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let u = next_update(rx, left)
            .await
            .unwrap_or_else(|| panic!("no topology event for: {what}"));
        if u.topology.as_ref().is_some_and(&want) {
            return u;
        }
    }
}

#[tokio::test]
async fn watchers_follow_changes_made_by_another_tmux_client() {
    let s = Setup::new();
    let mut c = s.client().await;
    let mut rx = c.pushed().expect("pushed events");
    let Response::TmuxWatch(first) = c
        .call(Request::TmuxWatch(api::TopologyParams::default()))
        .await
        .expect("watch")
    else {
        panic!("watch")
    };
    let topo = first.topology.expect("topology");
    assert_eq!(topo.panes.len(), 1);
    let mut revision = first.revision;

    let mut step = |u: api::TopologyUpdate| {
        assert!(u.revision > revision, "revisions must increase");
        revision = u.revision;
        u.topology.expect("topology")
    };

    s.tmux(&["split-window", "-t", "main", "/bin/sh"]);
    let t = step(until(&mut rx, "split", |t| t.panes.len() == 2).await);
    assert_eq!(t.windows[0].panes.len(), 2);

    s.tmux(&["rename-window", "-t", "main", "renamed"]);
    step(
        until(&mut rx, "rename", |t| {
            t.windows.iter().any(|w| w.name == "renamed")
        })
        .await,
    );

    s.tmux(&["resize-pane", "-Z", "-t", "main"]);
    step(until(&mut rx, "zoom", |t| t.windows.iter().any(|w| w.zoomed)).await);

    s.tmux(&["new-window", "-t", "main", "-n", "second", "/bin/sh"]);
    let t = step(until(&mut rx, "new window", |t| t.windows.len() == 2).await);
    let second = t
        .windows
        .iter()
        .find(|w| w.name == "second")
        .expect("second")
        .id;
    let session = &t.sessions[0];
    assert_eq!(session.active_window, Some(second), "new-window selects it");

    s.tmux(&["select-window", "-t", "main:0"]);
    step(
        until(&mut rx, "window switch", |t| {
            t.sessions[0].active_window != Some(second)
        })
        .await,
    );

    let pane = t
        .panes
        .iter()
        .find(|p| p.window == second)
        .expect("pane")
        .id;
    let generation = t
        .panes
        .iter()
        .find(|p| p.id == pane)
        .expect("pane")
        .generation;
    s.tmux(&["respawn-pane", "-k", "-t", &format!("%{pane}"), "/bin/sh"]);
    step(
        until(&mut rx, "respawn", |t| {
            t.panes
                .iter()
                .any(|p| p.id == pane && p.generation > generation)
        })
        .await,
    );

    s.tmux(&["kill-window", "-t", "main:second"]);
    let t = step(until(&mut rx, "kill", |t| t.windows.len() == 1).await);

    // What was pushed is what the daemon reports.
    let Response::TmuxTopology(now) = c
        .call(Request::TmuxTopology(api::TopologyParams::default()))
        .await
        .expect("topology")
    else {
        panic!("topology")
    };
    assert_eq!(now, t);
}

#[tokio::test]
async fn a_burst_of_changes_coalesces_to_the_final_state() {
    let s = Setup::new();
    let mut c = s.client().await;
    let mut rx = c.pushed().expect("pushed events");
    let Response::TmuxWatch(_) = c
        .call(Request::TmuxWatch(api::TopologyParams::default()))
        .await
        .expect("watch")
    else {
        panic!("watch")
    };
    const N: usize = 30;
    for i in 0..N {
        s.tmux(&["rename-window", "-t", "main", &format!("w{i}")]);
    }
    let last = format!("w{}", N - 1);
    let mut events = 0;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let u = next_update(&mut rx, deadline.saturating_duration_since(Instant::now()))
            .await
            .expect("the final name never arrived");
        events += 1;
        if u.topology.is_some_and(|t| t.windows[0].name == last) {
            break;
        }
    }
    // Nothing older arrives after the final state.
    assert!(
        next_update(&mut rx, Duration::from_millis(300))
            .await
            .is_none()
    );
    assert!(events < N, "{events} events for {N} renames: not coalesced");
}

async fn size(c: &Client, window: u32, client: u64, cols: u32, rows: u32) -> api::SizeResult {
    match c
        .call(Request::TmuxSizeWindow(api::SizeWindow {
            window,
            cols,
            rows,
            client,
            ..api::SizeWindow::default()
        }))
        .await
        .expect("size")
    {
        Response::TmuxSizeWindow(r) => r,
        other => panic!("{other:?}"),
    }
}

/// The window's size as tmux reports it.
fn window_size(s: &Setup) -> (u32, u32) {
    size_of(s, "main:0")
}

/// The size of the window `target` names, as tmux reports it.
fn size_of(s: &Setup, target: &str) -> (u32, u32) {
    let out = s
        .tmux
        .run_checked(&[
            "display-message",
            "-p",
            "-t",
            target,
            "#{window_width}x#{window_height}",
        ])
        .expect("size");
    let (w, h) = out.trim().split_once('x').expect("WxH");
    (w.parse().expect("w"), h.parse().expect("h"))
}

async fn settle_to(s: &Setup, want: (u32, u32)) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while window_size(s) != want {
        assert!(
            Instant::now() < deadline,
            "window never became {want:?}: {:?}",
            window_size(s)
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn claim(c: &Client, window: u32, client: u64, cols: u32, rows: u32) -> api::SizeResult {
    match c
        .call(Request::TmuxSizeWindow(api::SizeWindow {
            window,
            cols,
            rows,
            client,
            claim: true,
            ..api::SizeWindow::default()
        }))
        .await
        .expect("size")
    {
        Response::TmuxSizeWindow(r) => r,
        other => panic!("{other:?}"),
    }
}

/// A window opened on a large screen and then on a small one: the desktop
/// a person turns to sizes it, so its panes fit the screen they are at.
#[tokio::test]
async fn the_desktop_a_person_turns_to_takes_a_window_s_size_over() {
    let s = Setup::new();
    s.tmux(&["set-option", "-g", "window-size", "latest"]);
    let mut a = s.client().await;
    let b = s.client().await;
    let Response::TmuxWatch(t) = a
        .call(Request::TmuxWatch(api::TopologyParams::default()))
        .await
        .expect("watch")
    else {
        panic!("watch")
    };
    let window = t.topology.expect("topology").windows[0].id;
    drop(a.pushed());

    // The large screen first.
    let r = size(&a, window, 1, 160, 50).await;
    assert!(r.owner && r.applied, "{r:?}");
    settle_to(&s, (160, 50)).await;

    // The small one, turned to: its size is the window's.
    let r = claim(&b, window, 2, 90, 28).await;
    assert!(r.owner && r.applied && r.owner_client == Some(2), "{r:?}");
    settle_to(&s, (90, 28)).await;

    // It goes on owning what it asks for, with no claim.
    let r = size(&b, window, 2, 92, 30).await;
    assert!(r.owner && r.applied, "{r:?}");
    settle_to(&s, (92, 30)).await;

    // The large screen, left open, changes nothing by asking.
    let r = size(&a, window, 1, 160, 50).await;
    assert!(!r.owner && !r.applied && r.owner_client == Some(2), "{r:?}");
    for _ in 0..10 {
        assert_eq!(window_size(&s), (92, 30));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // The small one closes: the large screen's size comes back.
    drop(b);
    settle_to(&s, (160, 50)).await;

    // Turned to again, it is the owner by its own claim.
    let r = claim(&a, window, 1, 150, 45).await;
    assert!(r.owner && r.applied, "{r:?}");
    settle_to(&s, (150, 45)).await;
}

#[tokio::test]
async fn one_client_owns_a_window_s_size_and_ownership_passes_on_disconnect() {
    let s = Setup::new();
    // The default sizing rule of a normal tmux setup.
    s.tmux(&["set-option", "-g", "window-size", "latest"]);
    let mut a = s.client().await;
    let b = s.client().await;
    let Response::TmuxWatch(t) = a
        .call(Request::TmuxWatch(api::TopologyParams::default()))
        .await
        .expect("watch")
    else {
        panic!("watch")
    };
    let window = t.topology.expect("topology").windows[0].id;
    drop(a.pushed());

    let r = size(&a, window, 1, 110, 33).await;
    assert!(r.owner && r.applied, "{r:?}");
    settle_to(&s, (110, 33)).await;

    // Another GUI of a different size is a follower: nothing changes.
    let r = size(&b, window, 2, 80, 24).await;
    assert!(!r.owner && !r.applied && r.owner_client == Some(1), "{r:?}");

    // No oscillation: the size holds while nothing asks for a change.
    for _ in 0..20 {
        assert_eq!(window_size(&s), (110, 33));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // Another tmux client of its own size attaches and is active. tmux's
    // `window-size latest` decides; Dreamer never answers by re-sizing, so
    // the window settles and then stays put.
    let mut other = std::process::Command::new(tmux_program())
        .args(["-L", s.tmux.socket(), "-C", "attach", "-t", "main"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("another tmux client");
    {
        use std::io::Write;
        let stdin = other.stdin.as_mut().expect("stdin");
        writeln!(stdin, "refresh-client -C 70x20").expect("size the other client");
        writeln!(stdin, "select-window -t main:0").expect("be active");
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    let settled = window_size(&s);
    for _ in 0..30 {
        assert_eq!(window_size(&s), settled, "the window size oscillates");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    println!("sizing: with another tmux client at 70x20 the window settled at {settled:?}");
    // The owner asking for its size again, as a desktop does when tmux
    // shows another, tells tmux nothing new: it changes nothing, so it
    // takes the window from no tmux client either.
    let r = size(&a, window, 1, 110, 33).await;
    assert!(r.owner && r.applied, "{r:?}");
    for _ in 0..20 {
        assert_eq!(window_size(&s), settled, "asking again moved the window");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let _ = other.kill();
    let _ = other.wait();

    // The owner goes away: the follower takes over with its last request.
    drop(a);
    settle_to(&s, (80, 24)).await;
    let r = size(&b, window, 2, 90, 28).await;
    assert!(r.owner && r.applied, "{r:?}");
    settle_to(&s, (90, 28)).await;
}

#[tokio::test]
async fn when_the_last_dreamer_window_goes_the_tmux_window_returns_to_the_terminal_s_size() {
    let s = Setup::new();
    s.tmux(&["set-option", "-g", "window-size", "latest"]);
    // The user's own terminal, attached to the same session at its size.
    let mut terminal = std::process::Command::new(tmux_program())
        .args(["-L", s.tmux.socket(), "-C", "attach", "-t", "main"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("the user's tmux client");
    {
        use std::io::Write;
        let stdin = terminal.stdin.as_mut().expect("stdin");
        writeln!(stdin, "refresh-client -C 70x20").expect("size the terminal");
        writeln!(stdin, "select-window -t main:0").expect("be active");
    }
    settle_to(&s, (70, 20)).await;

    // Dreamer opens a window on the session and sizes it.
    let mut a = s.client().await;
    let Response::TmuxWatch(t) = a
        .call(Request::TmuxWatch(api::TopologyParams::default()))
        .await
        .expect("watch")
    else {
        panic!("watch")
    };
    let window = t.topology.expect("topology").windows[0].id;
    drop(a.pushed());
    let r = size(&a, window, 1, 110, 33).await;
    assert!(r.owner && r.applied, "{r:?}");
    settle_to(&s, (110, 33)).await;

    // Dreamer's last window goes away (Cmd-Q): the daemon keeps running,
    // and the window goes back to the terminal's size.
    drop(a);
    settle_to(&s, (70, 20)).await;
    let _ = terminal.kill();
    let _ = terminal.wait();
}

/// With no terminal attached, nothing else can size the window: cleared,
/// tmux would shrink it to its `default-size` and squeeze the panes, and
/// the next Dreamer window would grow them back out of proportion.
#[tokio::test]
async fn when_the_last_dreamer_window_goes_and_no_terminal_is_attached_the_layout_is_kept() {
    let s = Setup::new();
    s.tmux(&["set-option", "-g", "window-size", "latest"]);
    let mut a = s.client().await;
    let Response::TmuxWatch(t) = a
        .call(Request::TmuxWatch(api::TopologyParams::default()))
        .await
        .expect("watch")
    else {
        panic!("watch")
    };
    let window = t.topology.expect("topology").windows[0].id;
    drop(a.pushed());
    let r = size(&a, window, 1, 200, 50).await;
    assert!(r.owner && r.applied, "{r:?}");
    settle_to(&s, (200, 50)).await;
    // A wide pane, a middle one, and a narrow one at the side.
    s.tmux(&["split-window", "-h", "-t", "main:0"]);
    s.tmux(&["split-window", "-h", "-t", "main:0"]);
    s.tmux(&["resize-pane", "-t", "main:0.0", "-x", "100"]);
    s.tmux(&["resize-pane", "-t", "main:0.2", "-x", "20"]);
    let widths = |s: &Setup| {
        s.tmux
            .run_checked(&["list-panes", "-t", "main:0", "-F", "#{pane_width}"])
            .expect("panes")
            .split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert_eq!(widths(&s), ["100", "78", "20"]);

    drop(a);
    // The daemon has let go of the window when its own client no longer
    // counts for sizes.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let flags = s
            .tmux
            .run_checked(&["list-clients", "-F", "#{client_flags}"])
            .expect("clients");
        if flags.lines().all(|f| f.contains("ignore-size")) {
            break;
        }
        assert!(Instant::now() < deadline, "{flags}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    for _ in 0..10 {
        assert_eq!(window_size(&s), (200, 50));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(widths(&s), ["100", "78", "20"]);
}

#[tokio::test]
async fn the_user_s_own_clients_hold_the_owner_grant() {
    let s = Setup::new();
    let c = s.client().await;
    let Response::GrantsCurrent(g) = c
        .call(Request::GrantsCurrent(api::Empty {}))
        .await
        .expect("grants.current")
    else {
        panic!("grant");
    };
    assert!(g.owner, "{g:?}");
    // And it can do what it always could.
    c.call(Request::TmuxTopology(api::TopologyParams::default()))
        .await
        .expect("topology");
}

/// The daemon's control clients on the test's tmux server, by name.
fn control_clients(s: &Setup) -> Vec<String> {
    s.tmux
        .run_checked(&["list-clients", "-F", "#{client_name}"])
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// The daemon's link to tmux drops and it attaches again. Its new
/// control client has no window sizes, and tmux leaves it out until it
/// sizes a window; from then on it counts for the session's other windows
/// too, at its default 80x24. So every window gets its owner's size back
/// from what the daemon kept, with no view asking for it.
#[tokio::test]
async fn windows_get_their_owner_s_size_back_when_the_daemon_attaches_to_tmux_again() {
    let s = Setup::new();
    s.tmux(&["set-option", "-g", "window-size", "latest"]);
    s.tmux(&["new-window", "-d", "-t", "main:1"]);
    let a = s.client().await;
    let b = s.client().await;
    let Response::TmuxTopology(t) = a
        .call(Request::TmuxTopology(api::TopologyParams::default()))
        .await
        .expect("topology")
    else {
        panic!("topology")
    };
    let (first, second) = (t.windows[0].id, t.windows[1].id);
    for w in [first, second] {
        let r = size(&a, w, 1, 110, 33).await;
        assert!(r.owner && r.applied, "{r:?}");
    }
    // A follower's size is kept too, and is not the one that comes back.
    assert!(!size(&b, first, 2, 90, 28).await.applied);
    settle_to(&s, (110, 33)).await;

    // tmux drops the daemon's clients, as when its link breaks.
    let before = control_clients(&s);
    assert!(!before.is_empty(), "the daemon has no tmux client");
    for c in &before {
        s.tmux(&["detach-client", "-t", c]);
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while !control_clients(&s).is_empty() {
        assert!(Instant::now() < deadline, "the clients never left");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    // The next request attaches again: the view sizes the second window
    // anew, and nobody asks for the first.
    let deadline = Instant::now() + Duration::from_secs(5);
    while control_clients(&s).is_empty() {
        assert!(Instant::now() < deadline, "the daemon never attached again");
        let _ = a
            .call(Request::TmuxTopology(api::TopologyParams::default()))
            .await;
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(size(&a, second, 1, 100, 30).await.applied);
    let deadline = Instant::now() + Duration::from_secs(10);
    while size_of(&s, "main:1") != (100, 30) {
        assert!(Instant::now() < deadline, "the second window was not sized");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    for _ in 0..10 {
        assert_eq!(window_size(&s), (110, 33), "the first window lost its size");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // Ownership is as it was: the follower still follows.
    let r = size(&b, first, 2, 90, 28).await;
    assert!(!r.applied && r.owner_client == Some(1), "{r:?}");
    assert_eq!(window_size(&s), (110, 33));
}

/// What became of the last size `feed` asked for `window`, once the
/// daemon has answered.
async fn answered(feed: &replica::topology::TopologyFeed, window: u32) -> SizeAnswer {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(a) = feed.size_answer(window) {
            return a;
        }
        assert!(Instant::now() < deadline, "no answer for window @{window}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The size the newest topology `feed` holds shows for `window`, once it
/// shows `want`; `shown` is what the view saw last.
async fn feed_shows(
    feed: &replica::topology::TopologyFeed,
    shown: &mut Option<(u32, u32)>,
    window: u32,
    want: impl Fn(Option<(u32, u32)>) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(t) = feed.take().and_then(|u| u.topology) {
            *shown = t
                .windows
                .iter()
                .find(|w| w.id == window)
                .map(|w| (w.width, w.height));
        }
        if want(*shown) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the view's topology shows {shown:?} for window @{window}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// A view's size request made while the daemon cannot reach tmux is
/// answered as failed, which is what has the view ask again; the same
/// request made again once tmux is back is applied, and the view's
/// topology shows the size.
#[tokio::test]
async fn a_view_s_size_request_that_fails_is_known_to_have_failed_and_succeeds_when_made_again() {
    let s = Setup::new();
    drop(s.client().await);
    let view = replica::topology::TopologyFeed::start(s.socket(), None).expect("feed");
    let mut shown = None;
    feed_shows(&view, &mut shown, 0, |w| w.is_some()).await;
    assert_ne!(shown, Some((90, 28)));

    // tmux is gone: the request goes nowhere, and the view is told so.
    s.tmux(&["kill-server"]);
    view.size_window(0, 90, 28, false);
    assert_eq!(answered(&view, 0).await, SizeAnswer::Failed);

    // A tmux server is there again (`kill-server` returns before the old
    // one has gone, so starting one is tried until it works).
    let deadline = Instant::now() + Duration::from_secs(10);
    while let Err(e) = s.tmux.run_checked(&[
        "new-session",
        "-d",
        "-s",
        "main",
        "-x",
        "100",
        "-y",
        "30",
        "/bin/sh",
    ]) {
        assert!(Instant::now() < deadline, "no new tmux server: {e}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    s.tmux(&["set-option", "-g", "window-size", "latest"]);
    assert_eq!(window_size(&s), (100, 30));

    // The request is made again as it was, and tmux shows the size.
    view.size_window(0, 90, 28, false);
    assert_eq!(
        view.size_answer(0),
        None,
        "the old answer outlived the new request"
    );
    assert_eq!(answered(&view, 0).await, SizeAnswer::Applied);
    settle_to(&s, (90, 28)).await;
    feed_shows(&view, &mut shown, 0, |w| w == Some((90, 28))).await;
}

/// A restarted daemon knows nothing of who sized what, and its control
/// client counts for a session's windows, at 80x24, from the first size
/// it is given. So when one view sizes its window, the window another
/// view owned loses its size. That view still holds the answer "applied"
/// and sees another size, which is when it asks again: the one request,
/// not a claim, gets the size back. A view that followed still holds
/// "follows" for the window, so it does not ask, and nothing sets the
/// two against each other.
#[tokio::test]
async fn after_a_daemon_restart_the_owner_asking_again_gets_the_window_s_size_back() {
    let mut s = Setup::new();
    s.tmux(&["set-option", "-g", "window-size", "latest"]);
    s.tmux(&["new-window", "-d", "-t", "main:1"]);
    drop(s.client().await);
    // One view owns the first window's size; the other follows there and
    // owns the second window's.
    let owner = replica::topology::TopologyFeed::start(s.socket(), None).expect("feed");
    let other = replica::topology::TopologyFeed::start(s.socket(), None).expect("feed");
    let (mut seen, mut seen_by_other) = (None, None);
    feed_shows(&owner, &mut seen, 0, |w| w.is_some()).await;
    owner.size_window(0, 110, 33, false);
    assert_eq!(answered(&owner, 0).await, SizeAnswer::Applied);
    other.size_window(0, 90, 28, false);
    assert_eq!(answered(&other, 0).await, SizeAnswer::Follows);
    other.size_window(1, 90, 28, false);
    assert_eq!(answered(&other, 1).await, SizeAnswer::Applied);
    feed_shows(&owner, &mut seen, 0, |w| w == Some((110, 33))).await;

    s.restart_daemon().await;
    // The other view's area changes, so it sizes its own window anew.
    feed_shows(&other, &mut seen_by_other, 1, |w| w.is_some()).await;
    other.size_window(1, 100, 30, false);
    assert_eq!(answered(&other, 1).await, SizeAnswer::Applied);
    // The first window is no longer at its owner's size, and each view
    // holds the answer it had.
    feed_shows(&owner, &mut seen, 0, |w| w.is_some_and(|w| w != (110, 33))).await;
    feed_shows(&other, &mut seen_by_other, 0, |w| {
        w.is_some_and(|w| w != (110, 33))
    })
    .await;
    assert_eq!(owner.size_answer(0), Some(SizeAnswer::Applied));
    assert_eq!(other.size_answer(0), Some(SizeAnswer::Follows));

    // The owner's one request is enough, and takes nothing from the other.
    owner.size_window(0, 110, 33, false);
    assert_eq!(answered(&owner, 0).await, SizeAnswer::Applied);
    feed_shows(&owner, &mut seen, 0, |w| w == Some((110, 33))).await;
    settle_to(&s, (110, 33)).await;
    assert_eq!(size_of(&s, "main:1"), (100, 30));
    // Had the follower asked all the same, it would change nothing.
    other.size_window(0, 90, 28, false);
    assert_eq!(answered(&other, 0).await, SizeAnswer::Follows);
    assert_eq!(window_size(&s), (110, 33));
}
