//! A pane tmux has put in its view mode (to show that a hook's command
//! failed) gives its keys to the mode. Leaving that mode lets input reach
//! the pane's program again; a mode someone started is left alone. Every
//! server here is isolated; nothing touches the user's tmux.

use std::time::{Duration, Instant};

use domain::TmuxPaneId;
use tmux_backend::ops;
use tmux_backend::server::tmux_program;
use tmux_backend::{Connection, ConnectionConfig, Socket, TmuxServer};

async fn connect(server: &TmuxServer) -> Connection {
    let mut c = ConnectionConfig::new(
        tmux_program(),
        Socket::Name(server.socket().to_owned()),
        "main",
    );
    c.config_file = Some("/dev/null".into());
    let (conn, mut events) = Connection::spawn(c).await.expect("attach");
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    conn
}

fn pane_id(server: &TmuxServer) -> TmuxPaneId {
    TmuxPaneId(
        server
            .format("main:", "#{pane_id}")
            .expect("pane")
            .trim_start_matches('%')
            .parse()
            .expect("pane id"),
    )
}

fn mode(server: &TmuxServer) -> String {
    server.format("main:", "#{pane_mode}").expect("mode")
}

fn wait_for(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < deadline, "never: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn screen(server: &TmuxServer) -> String {
    server
        .run_checked(&["capture-pane", "-p", "-t", "main"])
        .expect("capture")
}

#[tokio::test(flavor = "multi_thread")]
async fn input_reaches_the_program_of_a_pane_a_failed_hook_left_in_view_mode() {
    let server = TmuxServer::start(80, 24, "sh").expect("tmux");
    server.wait_prompt("main").expect("prompt");
    let pane = pane_id(&server);
    let conn = connect(&server).await;
    // As in the report: a hook's command fails, and tmux shows that in the
    // window's active pane, in view mode.
    server
        .run_checked(&[
            "set-hook",
            "-g",
            "window-renamed",
            "run-shell -b 'echo relayout; exit 1'",
        ])
        .expect("hook");
    server
        .run_checked(&["rename-window", "-t", "main:", "renamed"])
        .expect("rename");
    wait_for("view mode", || mode(&server) == "view-mode");

    // tmux would give the pane's keys to the mode now (and a key such as
    // `T` opens a prompt of the mode's on the client that sent it).
    let shown = ops::leave_view_mode(&conn, pane)
        .await
        .expect("leave")
        .expect("the pane was in view mode");
    assert!(
        shown.iter().any(|l| l.ends_with("returned 1")),
        "what tmux was showing: {shown:?}"
    );
    assert_eq!(mode(&server), "");
    ops::send_bytes(&conn, pane, b"echo TY''PED\n")
        .await
        .expect("send");
    wait_for("the typed line's output", || {
        screen(&server).lines().any(|l| l.trim_end() == "TYPED")
    });

    // Not in a mode: nothing to leave, and nothing changes.
    assert_eq!(
        ops::leave_view_mode(&conn, pane).await.expect("leave"),
        None
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pane_in_copy_mode_is_not_taken_out_of_it() {
    let server = TmuxServer::start(80, 24, "sh").expect("tmux");
    server.wait_prompt("main").expect("prompt");
    let pane = pane_id(&server);
    let conn = connect(&server).await;
    server
        .run_checked(&["copy-mode", "-t", "main:"])
        .expect("copy mode");
    assert_eq!(mode(&server), "copy-mode");
    assert_eq!(
        ops::leave_view_mode(&conn, pane).await.expect("leave"),
        None
    );
    assert_eq!(mode(&server), "copy-mode");

    // A command fails while the pane is in copy mode: tmux puts its view
    // mode on top. Leaving that uncovers the copy mode, which stays.
    let _ = server.run(&["run-shell", "-t", "main:", "exit 1"]);
    wait_for("view mode", || mode(&server) == "view-mode");
    assert!(
        ops::leave_view_mode(&conn, pane)
            .await
            .expect("leave")
            .is_some()
    );
    assert_eq!(mode(&server), "copy-mode");
}

#[tokio::test(flavor = "multi_thread")]
async fn what_tmux_shows_in_view_mode_is_read_for_the_panes_in_it_only() {
    let server = TmuxServer::start(80, 24, "sh").expect("tmux");
    server.wait_prompt("main").expect("prompt");
    let pane = pane_id(&server);
    let conn = connect(&server).await;
    // Not in a mode: the program's screen is not taken for a mode's.
    assert_eq!(
        ops::view_mode_text(&conn, &[pane]).await.expect("read"),
        [None]
    );
    assert_eq!(
        ops::view_mode_text(&conn, &[]).await.expect("read"),
        Vec::<Option<Vec<String>>>::new()
    );
    // Copy mode is a mode someone works in, not a message.
    server
        .run_checked(&["copy-mode", "-t", "main:"])
        .expect("copy mode");
    assert_eq!(
        ops::view_mode_text(&conn, &[pane]).await.expect("read"),
        [None]
    );
    server
        .run_checked(&["send-keys", "-X", "-t", "main:", "cancel"])
        .expect("cancel");

    let _ = server.run(&["run-shell", "-b", "-t", "main:", "echo relayout; exit 1"]);
    wait_for("view mode", || mode(&server) == "view-mode");
    let shown = ops::view_mode_text(&conn, &[pane])
        .await
        .expect("read")
        .remove(0)
        .expect("the pane is in view mode");
    assert_eq!(shown.len(), 2, "{shown:?}");
    assert_eq!(shown[0], "relayout");
    assert!(shown[1].ends_with("returned 1"), "{shown:?}");
    // Reading it leaves the mode as it is.
    assert_eq!(mode(&server), "view-mode");
    assert_eq!(
        ops::view_mode_text(&conn, &[TmuxPaneId(999), pane])
            .await
            .expect("read"),
        [None, None],
        "a pane that closed meanwhile: nothing read, and no error"
    );
}
