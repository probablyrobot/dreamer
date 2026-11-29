//! The operations pinned panes are built from, against real tmux
//! (baseline 3.8) on isolated servers: a split across the whole window at
//! each side that leaves focus alone, and window and pane user options
//! that the inventory reads back.

use domain::{ServerKey, TmuxPaneId, TmuxWindowId};
use tmux_backend::ops::{self, Launch, Side, Size};
use tmux_backend::server::tmux_program;
use tmux_backend::{Connection, ConnectionConfig, Inventory, Socket, TmuxServer};

fn config(server: &TmuxServer) -> ConnectionConfig {
    let mut c = ConnectionConfig::new(
        tmux_program(),
        Socket::Name(server.socket().to_owned()),
        "main",
    );
    c.config_file = Some("/dev/null".into());
    c.env = Some(vec![
        (
            "PATH".into(),
            "/usr/bin:/bin:/usr/local/bin:/opt/homebrew/bin".into(),
        ),
        ("HOME".into(), std::env::temp_dir().display().to_string()),
        ("TERM".into(), "xterm-256color".into()),
    ]);
    c
}

/// `(left, top, width, height)` of a pane.
fn rect(server: &TmuxServer, pane: TmuxPaneId) -> (u16, u16, u16, u16) {
    let out = server
        .run_checked(&[
            "display-message",
            "-p",
            "-t",
            &format!("%{}", pane.0),
            "#{pane_left} #{pane_top} #{pane_width} #{pane_height}",
        ])
        .expect("display");
    let v: Vec<u16> = out
        .split_whitespace()
        .map(|n| n.parse().expect("number"))
        .collect();
    (v[0], v[1], v[2], v[3])
}

fn active(server: &TmuxServer) -> String {
    server
        .run_checked(&["display-message", "-p", "#{pane_id}"])
        .expect("active")
        .trim()
        .to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_full_split_spans_the_window_on_each_side_and_leaves_focus_alone() {
    let server = TmuxServer::start(120, 40, "sleep 600").expect("tmux");
    let (conn, _events) = Connection::spawn(config(&server)).await.expect("connect");
    // Two panes side by side, so a plain split would not span the window.
    server
        .run_checked(&["split-window", "-h", "sleep 600"])
        .expect("split");
    let focused = active(&server);
    let target = TmuxPaneId(0);
    let sleep = Launch {
        argv: vec!["sleep".into(), "600".into()],
        ..Launch::default()
    };

    let right = ops::split_full(&conn, target, Side::Right, Some(Size::Cells(30)), &sleep)
        .await
        .expect("right");
    let (left, top, width, height) = rect(&server, right);
    assert_eq!((left + width, top, width, height), (120, 0, 30, 40));

    let leftmost = ops::split_full(&conn, target, Side::Left, Some(Size::Percent(20)), &sleep)
        .await
        .expect("left");
    let (left, top, _, height) = rect(&server, leftmost);
    assert_eq!((left, top, height), (0, 0, 40));

    let bottom = ops::split_full(&conn, target, Side::Bottom, Some(Size::Cells(8)), &sleep)
        .await
        .expect("bottom");
    let (left, top, width, height) = rect(&server, bottom);
    assert_eq!((left, top + height, width, height), (0, 40, 120, 8));

    let topmost = ops::split_full(&conn, target, Side::Top, Some(Size::Cells(5)), &sleep)
        .await
        .expect("top");
    let (left, top, width, height) = rect(&server, topmost);
    assert_eq!((left, top, width, height), (0, 0, 120, 5));

    assert_eq!(active(&server), focused, "focus stays where it was");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pin_options_on_windows_and_panes_round_trip_and_reach_the_inventory() {
    let server = TmuxServer::start(80, 24, "sleep 600").expect("tmux");
    let (conn, _events) = Connection::spawn(config(&server)).await.expect("connect");
    let window = TmuxWindowId(0);
    let pane = TmuxPaneId(0);
    let value = "usage: hidden; notes 'two words' #{pane_id}";

    ops::set_window_option(&conn, window, ops::WINDOW_PINS, value)
        .await
        .expect("set window option");
    ops::set_pane_option(&conn, pane, ops::PIN, "usage")
        .await
        .expect("set pane option");
    assert_eq!(
        ops::window_option(&conn, window, ops::WINDOW_PINS)
            .await
            .expect("read"),
        value
    );

    let inv = Inventory::snapshot(&conn, ServerKey("test".into()), "isolated")
        .await
        .expect("snapshot");
    assert_eq!(inv.windows[&window].pins, value);
    assert_eq!(inv.panes[&pane].pin.as_deref(), Some("usage"));

    ops::set_window_option(&conn, window, ops::WINDOW_PINS, "")
        .await
        .expect("unset");
    let inv = Inventory::snapshot(&conn, ServerKey("test".into()), "isolated")
        .await
        .expect("snapshot");
    assert_eq!(inv.windows[&window].pins, "");
}
