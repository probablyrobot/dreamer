//! Panes created to stay after their program exits, against real tmux
//! (baseline 3.8) on isolated servers: the pane is already set to stay
//! when the program starts, so a program that ends at once leaves its
//! output behind.

use std::time::{Duration, Instant};

use domain::{TmuxPaneId, TmuxSessionId};
use tmux_backend::ops::{self, KeptError, Launch, Split};
use tmux_backend::server::tmux_program;
use tmux_backend::{Connection, ConnectionConfig, Socket, TmuxServer};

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

/// A program that asks tmux, as its first act, whether its own pane is set
/// to stay, says what it was told, and ends at once.
fn asks_whether_it_stays() -> Launch {
    Launch {
        argv: vec![
            "/bin/sh".into(),
            "-c".into(),
            r#"echo "stays=$("$ASK" show-options -pv -t "$TMUX_PANE" remain-on-exit) in=$PWD""#
                .into(),
        ],
        cwd: Some("/".into()),
        env: vec![("ASK".into(), tmux_program().display().to_string())],
        background: true,
    }
}

fn field(server: &TmuxServer, pane: TmuxPaneId, format: &str) -> String {
    server
        .run_checked(&[
            "display-message",
            "-p",
            "-t",
            &format!("%{}", pane.0),
            format,
        ])
        .expect("display")
        .trim()
        .to_owned()
}

/// The pane's text, scrollback included (tmux scrolls a line off to say
/// the pane is dead), once its program has ended.
fn text_of_the_ended(server: &TmuxServer, pane: TmuxPaneId) -> String {
    let until = Instant::now() + Duration::from_secs(10);
    while field(server, pane, "#{pane_dead}") != "1" {
        assert!(Instant::now() < until, "the program never ended");
        std::thread::sleep(Duration::from_millis(20));
    }
    server
        .run_checked(&[
            "capture-pane",
            "-p",
            "-S",
            "-",
            "-t",
            &format!("%{}", pane.0),
        ])
        .expect("capture")
}

fn panes(server: &TmuxServer) -> Vec<String> {
    server
        .run_checked(&["list-panes", "-a", "-F", "#{pane_id}"])
        .expect("panes")
        .lines()
        .map(str::to_owned)
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_kept_pane_already_stays_when_its_program_starts() {
    let server = TmuxServer::start(100, 30, "sleep 600").expect("tmux");
    let (conn, _events) = Connection::spawn(config(&server)).await.expect("connect");
    let session = TmuxSessionId(
        field(&server, TmuxPaneId(0), "#{session_id}")
            .trim_start_matches('$')
            .parse()
            .expect("session"),
    );
    let focused = field(&server, TmuxPaneId(0), "#{window_id}");

    // More than once: the order is the same every time, not a race won.
    for _ in 0..5 {
        let pane = ops::new_window_kept(&conn, session, Some("job"), &asks_whether_it_stays())
            .await
            .expect("window");
        let text = text_of_the_ended(&server, pane);
        assert!(text.contains("stays=on in=/"), "window: {text:?}");
        assert_eq!(field(&server, pane, "#{window_name}"), "job");

        let pane = ops::split_pane_kept(
            &conn,
            TmuxPaneId(0),
            Split::Vertical,
            None,
            &asks_whether_it_stays(),
        )
        .await
        .expect("split");
        let text = text_of_the_ended(&server, pane);
        assert!(text.contains("stays=on in=/"), "split: {text:?}");
        // An ended pane that stays is still a pane.
        assert_eq!(ops::pane_exists(&conn, pane).await.ok(), Some(true));
        ops::kill_pane(&conn, pane).await.expect("close");
        assert_eq!(ops::pane_exists(&conn, pane).await.ok(), Some(false));
    }
    // In the background: what the user was looking at is still current.
    assert_eq!(
        server
            .run_checked(&["display-message", "-p", "#{window_id}"])
            .expect("current")
            .trim(),
        focused
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_kept_pane_that_cannot_be_made_is_an_error_and_leaves_nothing() {
    let server = TmuxServer::start(100, 30, "sleep 600").expect("tmux");
    let (conn, _events) = Connection::spawn(config(&server)).await.expect("connect");
    let before = panes(&server);
    let e = ops::split_pane_kept(
        &conn,
        TmuxPaneId(4242),
        Split::Vertical,
        None,
        &asks_whether_it_stays(),
    )
    .await
    .expect_err("no such pane");
    assert!(matches!(e, KeptError::Create(_)), "{e:?}");
    assert_eq!(panes(&server), before);
}
