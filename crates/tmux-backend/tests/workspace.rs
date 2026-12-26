//! Applying workspace files to real tmux (baseline 3.8).

use std::time::Duration;

use tmux_backend::server::tmux_program;
use tmux_backend::workspace::{ApplyError, apply};
use tmux_backend::{Connection, ConnectionConfig, Socket, TmuxCommand, TmuxServer};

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
        ("SHELL".into(), "/bin/sh".into()),
    ]);
    c
}

fn lines(r: &tmux_protocol::Response) -> Vec<String> {
    r.body
        .iter()
        .map(|l| String::from_utf8_lossy(l).into_owned())
        .collect()
}

async fn capture(conn: &Connection, pane: &str) -> String {
    let r = conn
        .execute(
            TmuxCommand::new("capture-pane")
                .flag("-p")
                .flag("-J")
                .opt("-S", "-")
                .opt("-t", pane),
        )
        .await
        .expect("capture");
    lines(&r[0]).join("\n")
}

async fn wait_for_text(conn: &Connection, pane: &str, text: &str) -> String {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let shown = capture(conn, pane).await;
        if shown.contains(text) {
            return shown;
        }
        if tokio::time::Instant::now() >= deadline {
            // What the pane runs now, to tell a respawn that never ran
            // from output that never reached the grid (#236).
            let state = conn
                .execute(
                    TmuxCommand::new("display-message")
                        .flag("-p")
                        .opt("-t", pane)
                        .arg(
                            "dead=#{pane_dead} status=#{pane_dead_status} pid=#{pane_pid} \
                     command=#{pane_current_command} start=#{pane_start_command} \
                     history=#{history_size} cursor=#{cursor_x},#{cursor_y}",
                        ),
                )
                .await
                .map(|r| lines(&r[0]).join(" "))
                .unwrap_or_else(|e| format!("display-message failed: {e}"));
            panic!("pane {pane} never showed `{text}`: {state}\n{shown}");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_workspace_file_becomes_the_declared_session() {
    let server = TmuxServer::start(100, 30, "sleep 600").expect("tmux");
    server
        .run_checked(&["set-option", "-g", "default-shell", "/bin/sh"])
        .expect("shell");
    let (conn, _events) = Connection::spawn(config(&server)).await.expect("connect");

    let dir = std::env::temp_dir().join(format!("dreamer-ws-apply-{}", std::process::id()));
    let sub = dir.join("sub dir; $x");
    std::fs::create_dir_all(&sub).expect("dirs");
    let yaml = r#"
version: 1
name: "dev ~ $HOME"
env:
  WS_SHARED: from-workspace
windows:
  - name: "code; #{pane_id}"
    layout:
      split: horizontal
      panes:
        - size: 60%
          title: "editor 'quoted'"
          keep: true
          shell: 'printf "left:%s:%s\n" "$WS_SHARED" "$(pwd)"'
        - split: vertical
          panes:
            - title: right-top
              cwd: "sub dir; $x"
              env: { WS_PANE: "pane value with spaces" }
              keep: true
              shell: 'printf "rt:%s:%s\n" "$WS_PANE" "$(pwd)"'
            - title: right-bottom
              focus: true
              run: 'echo typed-into-shell'
  - name: second
    focus: true
    panes:
      - exec: [sleep]
        keep: true
      - exec: [sh, -c, 'echo exec-argv-ok; sleep 600']
    arrange: even-horizontal
"#;
    let path = dir.join("dev.yaml");
    std::fs::write(&path, yaml).expect("write");
    let plan = workspace_config::load(&path).expect("valid workspace");

    let applied = apply(&conn, &plan).await.expect("apply");
    assert_eq!(applied.windows.len(), 2);
    assert_eq!(applied.windows[0].1.len(), 3);
    assert_eq!(applied.windows[1].1.len(), 2);

    // Session and window names survive hostile characters.
    let sessions = conn
        .execute(TmuxCommand::new("list-sessions").opt_format("-F", "#{session_name}"))
        .await
        .expect("sessions");
    assert!(lines(&sessions[0]).contains(&"dev ~ $HOME".to_owned()));
    let session = applied.session.to_string();
    let windows = conn
        .execute(
            TmuxCommand::new("list-windows")
                .opt("-t", &session)
                .opt_format("-F", "#{window_name}|#{window_active}"),
        )
        .await
        .expect("windows");
    assert_eq!(
        lines(&windows[0]),
        ["code; #{pane_id}|0".to_owned(), "second|1".to_owned()]
    );

    // Geometry: the editor takes 60% of the 100 columns.
    let (code_window, code_panes) = &applied.windows[0];
    let panes = conn
        .execute(
            TmuxCommand::new("list-panes")
                .opt("-t", code_window.to_string())
                .opt_format(
                    "-F",
                    "#{pane_id}|#{pane_width}|#{pane_title}|#{pane_active}",
                ),
        )
        .await
        .expect("panes");
    let rows = lines(&panes[0]);
    let row = |id: &domain::TmuxPaneId| {
        rows.iter()
            .find(|r| r.starts_with(&format!("{id}|")))
            .cloned()
            .unwrap_or_default()
    };
    let width: u32 = lines(
        &conn
            .execute(
                TmuxCommand::new("display-message")
                    .flag("-p")
                    .opt("-t", code_window.to_string())
                    .format("#{window_width}"),
            )
            .await
            .expect("width")[0],
    )[0]
    .parse()
    .expect("number");
    let editor = row(&code_panes[0]);
    assert!(
        editor.contains(&format!("|{}|editor 'quoted'|", width * 60 / 100)),
        "{editor} (window width {width})"
    );
    assert!(row(&code_panes[1]).contains("|right-top|"), "{rows:?}");
    assert!(row(&code_panes[2]).contains("|right-bottom|1"), "{rows:?}");

    // Environment and working directories reached the processes.
    let left = wait_for_text(&conn, &code_panes[0].to_string(), "left:").await;
    assert!(left.contains("left:from-workspace:"), "{left}");
    let rt = wait_for_text(&conn, &code_panes[1].to_string(), "rt:").await;
    assert!(rt.contains("rt:pane value with spaces:"), "{rt}");
    assert!(rt.contains("sub dir; $x"), "{rt}");

    // `run` typed a command into a live shell.
    wait_for_text(&conn, &code_panes[2].to_string(), "typed-into-shell").await;

    // `exec` with a multi-word argv ran without a shell of its own.
    let second = &applied.windows[1].1;
    wait_for_text(&conn, &second[1].to_string(), "exec-argv-ok").await;

    // Applying again is refused and changes nothing.
    match apply(&conn, &plan).await {
        Err(ApplyError::SessionExists(name)) => assert_eq!(name, "dev ~ $HOME"),
        other => panic!("expected SessionExists, got {other:?}"),
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Splits whose children all have a percentage fill the window as
/// written, nested splits too, and cell sizes are exact beside them (#885).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fully_sized_splits_get_their_shares_in_tmux() {
    let server = TmuxServer::start(100, 30, "sleep 600").expect("tmux");
    server
        .run_checked(&["set-option", "-g", "default-shell", "/bin/sh"])
        .expect("shell");
    let (conn, _events) = Connection::spawn(config(&server)).await.expect("connect");

    let yaml = r"
version: 1
name: sized
windows:
  - name: percent
    layout:
      split: horizontal
      panes:
        - size: 70%
          title: left
        - size: 30%
          split: vertical
          panes:
            - size: 25%
              title: top
            - size: 75%
              title: bottom
  - name: mixed
    layout:
      split: horizontal
      panes:
        - size: 30%
          title: share
        - size: 12
          title: cells
        - title: rest
";
    let dir = std::env::temp_dir().join(format!("dreamer-ws-sized-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let path = dir.join("sized.yaml");
    std::fs::write(&path, yaml).expect("write");
    let plan = workspace_config::load(&path).expect("valid workspace");
    let applied = apply(&conn, &plan).await.expect("apply");

    // Each window's size, then its panes as title → (width, height).
    let mut windows = Vec::new();
    for (window, _) in &applied.windows {
        let size = pane_format(
            &conn,
            &window.to_string(),
            "#{window_width} #{window_height}",
        )
        .await;
        let (width, height) = size.split_once(' ').expect("two numbers");
        let size: (u32, u32) = (
            width.parse().expect("width"),
            height.parse().expect("height"),
        );
        let panes = conn
            .execute(
                TmuxCommand::new("list-panes")
                    .opt("-t", window.to_string())
                    .opt_format("-F", "#{pane_title} #{pane_width} #{pane_height}"),
            )
            .await
            .expect("panes");
        let panes: std::collections::BTreeMap<String, (u32, u32)> = lines(&panes[0])
            .iter()
            .map(|row| {
                let mut fields = row.split(' ');
                let title = fields.next().expect("title").to_owned();
                let width = fields.next().expect("width").parse().expect("width");
                let height = fields.next().expect("height").parse().expect("height");
                (title, (width, height))
            })
            .collect();
        windows.push((size, panes));
    }

    // 70% and 30% of the columns, one of them being the line between.
    let ((width, height), panes) = &windows[0];
    assert_eq!(panes["left"], (width * 70 / 100, *height), "{panes:?}");
    let right = width - panes["left"].0 - 1;
    assert_eq!(panes["top"], (right, height * 25 / 100), "{panes:?}");
    assert_eq!(
        panes["bottom"],
        (right, height - panes["top"].1 - 1),
        "{panes:?}"
    );

    // 30% of the columns, exactly 12 cells, and the rest.
    let ((width, height), panes) = &windows[1];
    assert_eq!(panes["share"], (width * 30 / 100, *height), "{panes:?}");
    assert_eq!(panes["cells"], (12, *height), "{panes:?}");
    assert_eq!(
        panes["rest"],
        (width - panes["share"].0 - 12 - 2, *height),
        "{panes:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

async fn pane_format(conn: &Connection, pane: &str, format: &str) -> String {
    let r = conn
        .execute(
            TmuxCommand::new("display-message")
                .flag("-p")
                .opt("-t", pane)
                .format(format),
        )
        .await
        .expect("display-message");
    lines(&r[0]).join(" ")
}

/// A kept pane shows everything its program wrote and how it ended, even
/// when the program exits at once (#236), and still names the program
/// while it runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_kept_pane_shows_all_output_of_a_program_that_exits_at_once() {
    const SHORT: usize = 6;
    let server = TmuxServer::start(160, 50, "sleep 600").expect("tmux");
    server
        .run_checked(&["set-option", "-g", "default-shell", "/bin/sh"])
        .expect("shell");
    let (conn, _events) = Connection::spawn(config(&server)).await.expect("connect");

    let mut yaml =
        String::from("version: 1\nname: kept\nwindows:\n  - arrange: tiled\n    panes:\n");
    for i in 0..SHORT {
        yaml += &format!(
            "      - {{ keep: true, shell: 'printf \"kept-%s:%s\\n\" {i} \"$(pwd)\"; exit 3' }}\n"
        );
    }
    yaml += "      - { keep: true, exec: [sleep, '600'] }\n";
    let dir = std::env::temp_dir().join(format!("dreamer-ws-kept-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let path = dir.join("kept.yaml");
    std::fs::write(&path, yaml).expect("write");
    let plan = workspace_config::load(&path).expect("valid workspace");
    let applied = apply(&conn, &plan).await.expect("apply");
    let panes = &applied.windows[0].1;
    assert_eq!(panes.len(), SHORT + 1);

    for (i, pane) in panes[..SHORT].iter().enumerate() {
        let pane = pane.to_string();
        wait_for_text(&conn, &pane, &format!("kept-{i}")).await;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let state = pane_format(&conn, &pane, "#{pane_dead} #{pane_dead_status}").await;
            if state == "1 3" {
                break;
            }
            assert!(tokio::time::Instant::now() < deadline, "{pane}: {state}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    let sleeper = panes[SHORT].to_string();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let command = pane_format(&conn, &sleeper, "#{pane_current_command}").await;
        if command == "sleep" {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "{sleeper}: {command}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let _ = std::fs::remove_dir_all(&dir);
}
