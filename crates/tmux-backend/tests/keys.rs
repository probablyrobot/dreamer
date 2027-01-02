//! The user's prefix and mode keys, read from tmux, and keys typed after
//! the prefix reaching tmux's own bindings (baseline 3.8). Every server
//! here is isolated; nothing touches the user's tmux.

use domain::TmuxPaneId;
use tmux_backend::ops::{self, KeyOptions, KeyTable, WindowKey};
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
        ("SHELL".into(), "/bin/sh".into()),
    ]);
    c
}

async fn connect(server: &TmuxServer) -> Connection {
    let (conn, mut events) = Connection::spawn(config(server)).await.expect("attach");
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    conn
}

#[tokio::test(flavor = "multi_thread")]
async fn the_users_prefix_and_mode_keys_are_read_and_left_alone() {
    let server = TmuxServer::start(80, 24, "sh").expect("tmux");
    server
        .run_checked(&["set-option", "-g", "prefix", "C-a"])
        .expect("prefix");
    server
        .run_checked(&["set-option", "-g", "prefix2", "F12"])
        .expect("prefix2");
    server
        .run_checked(&["set-option", "-gw", "mode-keys", "vi"])
        .expect("mode-keys");
    server
        .run_checked(&["set-option", "-gw", "mode-style", "bg=red,fg=white"])
        .expect("mode-style");
    let conn = connect(&server).await;
    let got = ops::key_options(&conn).await.expect("options");
    assert_eq!(
        got,
        KeyOptions {
            prefix: "C-a".into(),
            prefix2: "F12".into(),
            mode_keys: "vi".into(),
            mode_style: "bg=red,fg=white".into(),
            // The keys of tmux's default table that ask first.
            asking: ["$", "&", "'", ",", ".", "/", ":", "T", "f", "x"]
                .map(String::from)
                .to_vec(),
            // The everyday keys of tmux's default table.
            everyday: [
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
            ]
            .map(|(k, a)| (k.to_owned(), a))
            .to_vec(),
            // tmux's defaults bind only the mouse without a prefix: no
            // key is taken from the programs.
            root: Vec::new(),
            // The keys of tmux's default table that only select a window.
            windows: [
                ("0", WindowKey::Index(0)),
                ("1", WindowKey::Index(1)),
                ("2", WindowKey::Index(2)),
                ("3", WindowKey::Index(3)),
                ("4", WindowKey::Index(4)),
                ("5", WindowKey::Index(5)),
                ("6", WindowKey::Index(6)),
                ("7", WindowKey::Index(7)),
                ("8", WindowKey::Index(8)),
                ("9", WindowKey::Index(9)),
                ("n", WindowKey::Next),
                ("p", WindowKey::Previous),
            ]
            .map(|(k, w)| (k.to_owned(), w))
            .to_vec(),
            // Where tmux has its status line, and asks.
            status_position: "bottom".into(),
        }
    );
    // A key the user bound shows under the user's key, and a key the user
    // unbound is gone; nothing else in the table moves.
    for args in [
        &["bind-key", "|", "split-window", "-h"][..],
        &["unbind-key", "%"],
        &["bind-key", "h", "select-pane", "-L"],
        &["unbind-key", "z"],
    ] {
        server.run_checked(args).expect("binding");
    }
    let everyday = ops::key_options(&conn).await.expect("options").everyday;
    let keys_of = |action: &str| -> Vec<&str> {
        everyday
            .iter()
            .filter(|(_, a)| *a == action)
            .map(|(k, _)| k.as_str())
            .collect()
    };
    assert_eq!(keys_of("split-right"), ["|"]);
    assert_eq!(keys_of("pane-left"), ["h", "Left"]);
    assert_eq!(keys_of("zoom"), [""; 0]);
    assert_eq!(keys_of("split-down"), ["\""]);
    // A key the user binds without a prefix is listed, the mouse never.
    for bind in [
        ["bind-key", "-n", "M-n", "new-window"],
        ["bind-key", "-n", "C-MouseDown1Pane", "display-message"],
        ["bind-key", "-n", "Any", "display-message"],
    ] {
        server.run_checked(&bind).expect("bind");
    }
    assert_eq!(
        ops::key_options(&conn).await.expect("options").root,
        ["M-n"]
    );
    // Following a change: read again.
    server
        .run_checked(&["set-option", "-gw", "mode-keys", "emacs"])
        .expect("mode-keys");
    assert_eq!(
        ops::key_options(&conn).await.expect("options").mode_keys,
        "emacs"
    );
    assert_eq!(
        server
            .run_checked(&["show-options", "-gv", "prefix"])
            .expect("show")
            .trim(),
        "C-a"
    );
}

fn windows(server: &TmuxServer) -> Vec<String> {
    server
        .run_checked(&["list-windows", "-a", "-F", "#{session_name}:#{window_name}"])
        .expect("list")
        .lines()
        .map(str::to_owned)
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_after_a_custom_prefix_runs_the_users_binding_on_that_pane() {
    let server = TmuxServer::start(80, 24, "sh").expect("tmux");
    server
        .run_checked(&["new-session", "-d", "-s", "other", "sh"])
        .expect("session");
    server
        .run_checked(&["set-option", "-g", "prefix", "C-a"])
        .expect("prefix");
    // The user's own binding for prefix x.
    server
        .run_checked(&["bind-key", "-T", "prefix", "x", "new-window", "-n", "mine"])
        .expect("bind");
    let other: u32 = server
        .run_checked(&["display-message", "-p", "-t", "other:", "#{pane_id}"])
        .expect("pane")
        .trim()
        .trim_start_matches('%')
        .parse()
        .expect("pane id");
    let conn = connect(&server).await;
    let out = ops::prefix_key(&config(&server), TmuxPaneId(other), "x", None)
        .await
        .expect("prefix key");
    assert_eq!(out.mode_cancelled, None);
    // The binding ran on the pane's session, not the session the daemon's
    // own client is attached to.
    let w = windows(&server);
    assert!(w.contains(&"other:mine".to_owned()), "{w:?}");
    assert!(!w.contains(&"main:mine".to_owned()), "{w:?}");
    // A default binding (prefix c) works the same way.
    ops::prefix_key(&config(&server), TmuxPaneId(other), "c", None)
        .await
        .expect("prefix c");
    assert_eq!(
        windows(&server)
            .iter()
            .filter(|w| w.starts_with("other:"))
            .count(),
        3
    );
    // The prefix is untouched, and the short-lived client is gone.
    assert_eq!(
        ops::key_options(&conn).await.expect("options").prefix,
        "C-a"
    );
    let clients = server
        .run_checked(&["list-clients", "-F", "#{client_flags}"])
        .expect("clients");
    assert_eq!(clients.lines().count(), 1, "{clients}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_binding_that_opens_a_tmux_mode_is_cancelled_and_named() {
    let server = TmuxServer::start(80, 24, "sh").expect("tmux");
    let pane: u32 = server
        .run_checked(&["display-message", "-p", "-t", "main:", "#{pane_id}"])
        .expect("pane")
        .trim()
        .trim_start_matches('%')
        .parse()
        .expect("pane id");
    // prefix PageUp is `copy-mode -u` in tmux's defaults.
    let out = ops::prefix_key(&config(&server), TmuxPaneId(pane), "PPage", None)
        .await
        .expect("prefix key");
    assert_eq!(out.mode_cancelled.as_deref(), Some("copy-mode"));
    let in_mode = server
        .run_checked(&["display-message", "-p", "-t", "main:", "#{pane_in_mode}"])
        .expect("mode");
    assert_eq!(in_mode.trim(), "0");
}

#[tokio::test(flavor = "multi_thread")]
async fn paste_buffers_are_listed_newest_first() {
    let server = TmuxServer::start(80, 24, "sh").expect("tmux");
    server
        .run_checked(&["set-buffer", "first"])
        .expect("buffer");
    server
        .run_checked(&["set-buffer", "second one"])
        .expect("buffer");
    let conn = connect(&server).await;
    let got = ops::list_buffers(&conn).await.expect("list");
    let samples: Vec<(&str, u64)> = got.iter().map(|b| (b.sample.as_str(), b.size)).collect();
    assert_eq!(samples, vec![("second one", 10), ("first", 5)]);
}

fn pane_of(server: &TmuxServer, target: &str) -> u32 {
    server
        .run_checked(&["display-message", "-p", "-t", target, "#{pane_id}"])
        .expect("pane")
        .trim()
        .trim_start_matches('%')
        .parse()
        .expect("pane id")
}

fn panes(server: &TmuxServer) -> usize {
    server
        .run_checked(&["list-panes", "-a", "-F", "#{pane_id}"])
        .expect("panes")
        .lines()
        .count()
}

fn clients(server: &TmuxServer) -> usize {
    server
        .run_checked(&["list-clients", "-F", "#{client_name}"])
        .expect("clients")
        .lines()
        .count()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_binding_that_asks_returns_its_question_and_tmux_runs_it_with_the_answer() {
    use tmux_backend::ops::PromptKind;
    let server = TmuxServer::start(80, 24, "sh").expect("tmux");
    let cfg = config(&server);
    let pane = TmuxPaneId(pane_of(&server, "main:"));
    server
        .run_checked(&["rename-window", "-t", "main:", "first"])
        .expect("name");
    let key = |k: &'static str, answer: Option<&'static str>| {
        let cfg = cfg.clone();
        async move { ops::prefix_key(&cfg, pane, k, answer).await }
    };

    // prefix , asks for a name, starting from the window's. Nothing is
    // typed until there is an answer.
    let q = key(",", None)
        .await
        .expect("prefix ,")
        .prompt
        .expect("asks");
    assert_eq!(q.kind, PromptKind::Text);
    assert_eq!(
        (q.label.as_str(), q.initial.as_str()),
        ("(rename-window) ", "first")
    );
    assert_eq!(windows(&server), ["main:first"]);
    // The answer replaces the prompt's own text, whatever characters it has.
    let out = key(",", Some("logs \"1\"; #x %% -n"))
        .await
        .expect("answered");
    assert_eq!(out.prompt, None);
    assert_eq!(windows(&server), ["main:logs \"1\"; #x %% -n"]);

    // prefix : runs a command; tmux's words about it come back.
    key(":", Some("rename-window typed"))
        .await
        .expect("prefix :");
    assert_eq!(windows(&server), ["main:typed"]);
    let out = key(":", Some("display-message 'said so'"))
        .await
        .expect("said");
    assert_eq!(out.message.as_deref(), Some("said so"));
    let out = key(":", Some("no-such-command")).await.expect("refused");
    assert!(
        out.message
            .as_deref()
            .is_some_and(|m| m.contains("no-such-command")),
        "{out:?}"
    );

    // prefix x asks before it kills the pane; only y does it.
    server
        .run_checked(&["split-window", "-d", "-t", "main:", "sh"])
        .expect("split");
    let q = key("x", None)
        .await
        .expect("prefix x")
        .prompt
        .expect("asks");
    assert_eq!(q.kind, PromptKind::Confirm);
    assert!(
        q.label.starts_with("kill-pane ") && q.label.ends_with("(y/n)"),
        "{q:?}"
    );
    assert!(!q.label.contains('#'), "{q:?}");
    assert_eq!(panes(&server), 2);
    key("x", Some("n")).await.expect("declined");
    assert_eq!(panes(&server), 2);
    key("x", Some("y")).await.expect("confirmed");
    assert_eq!(panes(&server), 1);

    // prefix / asks for one key and describes it.
    let pane = TmuxPaneId(pane_of(&server, "main:"));
    let q = ops::prefix_key(&cfg, pane, "/", None)
        .await
        .expect("prefix /")
        .prompt
        .expect("asks");
    assert_eq!(q.kind, PromptKind::Key);
    let out = ops::prefix_key(&cfg, pane, "/", Some("c"))
        .await
        .expect("described");
    assert!(out.message.is_some(), "{out:?}");

    // A menu is tmux's own drawing: the key is not typed, and says why.
    let out = ops::prefix_key(&cfg, pane, "<", None).await.expect("menu");
    assert_eq!(out.unsupported.as_deref(), Some("a tmux menu"));
    // So is a floating pane (tmux 3.8, prefix *): none was made.
    let out = ops::prefix_key(&cfg, pane, "*", None).await.expect("float");
    assert_eq!(out.unsupported.as_deref(), Some("a floating pane"));
    assert_eq!(panes(&server), 1);

    // Every short-lived client is gone.
    assert_eq!(clients(&server), 0);
}

/// Every key of tmux's default prefix table, through `prefix_key` with
/// no answer: none fails or leaves tmux waiting.
#[tokio::test(flavor = "multi_thread")]
async fn no_default_prefix_key_fails_or_waits() {
    let server = TmuxServer::start(80, 24, "sh").expect("tmux");
    let cfg = config(&server);
    for _ in 0..3 {
        server
            .run_checked(&["new-window", "-d", "-t", "main:", "sh"])
            .expect("window");
        server
            .run_checked(&["split-window", "-d", "-t", "main:", "sh"])
            .expect("split");
    }
    let keys: Vec<String> = server
        .run_checked(&["list-keys", "-T", "prefix"])
        .expect("keys")
        .lines()
        .filter_map(|l| {
            let mut w = l.split_whitespace().skip_while(|w| *w != "prefix");
            w.nth(1).map(|k| match k.strip_prefix('\\') {
                Some(rest) if !rest.is_empty() => rest.to_owned(),
                _ => k.to_owned(),
            })
        })
        .collect();
    assert!(keys.len() > 60, "{keys:?}");
    let (mut asked, mut unsupported, mut modes) = (Vec::new(), Vec::new(), Vec::new());
    for k in &keys {
        let pane = TmuxPaneId(pane_of(&server, "main:"));
        let out = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            ops::prefix_key(&cfg, pane, k, None),
        )
        .await
        .unwrap_or_else(|_| panic!("prefix {k} never answered"))
        .unwrap_or_else(|e| panic!("prefix {k}: {e}"));
        if out.prompt.is_some() {
            asked.push(k.as_str());
        }
        if out.unsupported.is_some() {
            unsupported.push(k.as_str());
        }
        if out.mode_cancelled.is_some() {
            modes.push(k.as_str());
        }
    }
    println!("prefix keys: {} in all", keys.len());
    println!("  ask first: {asked:?}");
    println!("  not drawn: {unsupported:?}");
    for k in ["<", ">", "*", "Tab", "BTab", "@"] {
        assert!(unsupported.contains(&k), "prefix {k}: {unsupported:?}");
    }
    println!("  open a tmux mode, closed again: {modes:?}");
    for k in [":", ",", "$", ".", "'", "/", "f", "&", "x"] {
        assert!(asked.contains(&k), "prefix {k} should ask: {asked:?}");
    }
    assert_eq!(clients(&server), 0);
}

/// What the pane's program was sent, as its terminal echoed it.
fn typed(server: &TmuxServer) -> String {
    server
        .run_checked(&["capture-pane", "-p", "-t", "main:"])
        .expect("capture")
        .trim()
        .to_owned()
}

const ROOT: KeyTable<'static> = KeyTable {
    table: Some("root"),
    repeating: false,
};

#[tokio::test(flavor = "multi_thread")]
async fn a_key_bound_without_a_prefix_runs_and_any_other_key_is_the_programs() {
    let server = TmuxServer::start(80, 24, "cat").expect("tmux");
    let cfg = config(&server);
    let pane = TmuxPaneId(pane_of(&server, "main:"));
    server
        .run_checked(&["bind-key", "-n", "x", "new-window", "-d", "-n", "made"])
        .expect("bind");
    // The bound key runs its binding, and the program is not sent it.
    let out = ops::typed_key(&cfg, pane, "x", ROOT, None)
        .await
        .expect("x");
    assert!(!out.unbound && out.table.is_none(), "{out:?}");
    assert_eq!(windows(&server).len(), 2);
    // A key with no binding is not typed: it comes back as the
    // program's, and nothing ran.
    let out = ops::typed_key(&cfg, pane, "y", ROOT, None)
        .await
        .expect("y");
    assert!(out.unbound, "{out:?}");
    assert_eq!(windows(&server).len(), 2);
    assert_eq!(typed(&server), "");
    // The binding acted where the key was typed, and said where that
    // leaves the person.
    assert_eq!(out.active, None);
    server
        .run_checked(&["split-window", "-d", "-t", "main:", "cat"])
        .expect("split");
    server
        .run_checked(&["bind-key", "-n", "M-j", "select-pane", "-D"])
        .expect("bind");
    let out = ops::typed_key(&cfg, pane, "M-j", ROOT, None)
        .await
        .expect("M-j");
    let below = pane_of(&server, "main:");
    assert_ne!(below, pane.0);
    assert_eq!(out.active, Some(TmuxPaneId(below)));
    assert_eq!(clients(&server), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repeating_binding_repeats_without_the_prefix_for_its_time() {
    use std::time::Duration;
    let server = TmuxServer::start(80, 24, "cat").expect("tmux");
    let cfg = config(&server);
    let pane = TmuxPaneId(pane_of(&server, "main:"));
    let made = || windows(&server).len() - 1;
    server
        .run_checked(&["bind-key", "-r", "F5", "new-window", "-d"])
        .expect("bind");
    server
        .run_checked(&["bind-key", "F6", "new-window", "-d"])
        .expect("bind");
    server
        .run_checked(&["set-option", "-g", "repeat-time", "700"])
        .expect("repeat-time");
    // After the prefix: it runs, and says the table holds for a time.
    let out = ops::prefix_key(&cfg, pane, "F5", None).await.expect("F5");
    assert_eq!(
        (out.table.as_deref(), out.repeat),
        (Some("prefix"), Some(Duration::from_millis(700)))
    );
    assert_eq!(made(), 1);
    // Within that time the key alone runs again, and again.
    let again = KeyTable {
        table: Some("prefix"),
        repeating: true,
    };
    for n in 2..4 {
        let out = ops::typed_key(&cfg, pane, "F5", again, None)
            .await
            .expect("F5 again");
        assert_eq!(
            (out.table.as_deref(), out.repeat),
            (Some("prefix"), Some(Duration::from_millis(700)))
        );
        assert_eq!(made(), n);
    }
    // A key of the table that does not repeat ends it: it is looked up
    // without the prefix, where nothing binds it, so it is the program's.
    let out = ops::typed_key(&cfg, pane, "F6", again, None)
        .await
        .expect("F6");
    assert!(out.unbound && out.table.is_none(), "{out:?}");
    assert_eq!(made(), 3);
    // The prefix starts over.
    let out = ops::typed_key(&cfg, pane, "C-b", again, None)
        .await
        .expect("prefix");
    assert_eq!((out.table.as_deref(), out.repeat), (Some("prefix"), None));
    // A binding that does not repeat leaves no table behind.
    let out = ops::prefix_key(&cfg, pane, "F6", None).await.expect("F6");
    assert_eq!((out.table, out.repeat), (None, None));
    // `repeat-time 0` turns repeating off, as in tmux.
    server
        .run_checked(&["set-option", "-g", "repeat-time", "0"])
        .expect("repeat-time");
    let out = ops::prefix_key(&cfg, pane, "F5", None).await.expect("F5");
    assert_eq!((out.table, out.repeat), (None, None));
    assert_eq!(typed(&server), "");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mode_entered_by_a_key_holds_until_it_is_left() {
    let server = TmuxServer::start(80, 24, "cat").expect("tmux");
    let cfg = config(&server);
    let pane = TmuxPaneId(pane_of(&server, "main:"));
    for bind in [
        vec!["bind-key", "-n", "C-p", "switch-client", "-T", "panes"],
        // Acts and stays in the mode.
        vec![
            "bind-key",
            "-T",
            "panes",
            "n",
            "new-window",
            "-d",
            "\\;",
            "switch-client",
            "-T",
            "panes",
        ],
        // Acts and leaves it.
        vec![
            "bind-key",
            "-T",
            "panes",
            "x",
            "new-window",
            "-d",
            "-n",
            "last",
        ],
        vec![
            "bind-key",
            "-T",
            "panes",
            "Escape",
            "switch-client",
            "-T",
            "root",
        ],
        vec![
            "bind-key",
            "-T",
            "panes",
            "c",
            "command-prompt",
            "-p",
            "Name:",
            "rename-window '%%'",
        ],
    ] {
        server.run_checked(&bind).expect("bind");
    }
    let key = |k: &'static str, table: &'static str| {
        let cfg = cfg.clone();
        async move {
            let at = KeyTable {
                table: Some(table),
                repeating: false,
            };
            ops::typed_key(&cfg, pane, k, at, None).await.expect(k)
        }
    };
    // The key enters the mode: the next key is looked up in its table.
    assert_eq!(key("C-p", "root").await.table.as_deref(), Some("panes"));
    // A key of the mode runs and the mode holds, time after time.
    for n in 2..5 {
        assert_eq!(key("n", "panes").await.table.as_deref(), Some("panes"));
        assert_eq!(windows(&server).len(), n);
    }
    // Its exit key leaves it.
    assert_eq!(key("Escape", "panes").await.table, None);
    // So does a key that acts and does not come back.
    assert_eq!(key("x", "panes").await.table, None);
    assert!(windows(&server).contains(&"main:last".to_owned()));
    // And a key the mode does not bind: tmux drops it and leaves the
    // mode. It is not the program's.
    let out = key("q", "panes").await;
    assert!(out.table.is_none() && !out.unbound, "{out:?}");
    // One the mode does not bind and the root table does runs there.
    assert_eq!(key("C-p", "panes").await.table.as_deref(), Some("panes"));
    // The prefix comes before the mode.
    assert_eq!(key("C-b", "panes").await.table.as_deref(), Some("prefix"));
    // A binding of the mode that asks is asked, and runs with the answer.
    let q = key("c", "panes").await.prompt.expect("asks");
    assert_eq!(q.label, "Name: ");
    let at = KeyTable {
        table: Some("panes"),
        repeating: false,
    };
    ops::typed_key(&cfg, pane, "c", at, Some("named"))
        .await
        .expect("answered");
    assert!(windows(&server).contains(&"main:named".to_owned()));
    // None of the mode's keys reached the program.
    assert_eq!(typed(&server), "");
    assert_eq!(clients(&server), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_with_its_own_default_table_is_followed() {
    let server = TmuxServer::start(80, 24, "cat").expect("tmux");
    let cfg = config(&server);
    let pane = TmuxPaneId(pane_of(&server, "main:"));
    // A lock, as the zellij scheme has it: the session's table is
    // another until the same key again.
    for bind in [
        vec!["bind-key", "-n", "C-g", "set-option", "key-table", "locked"],
        vec![
            "bind-key",
            "-T",
            "locked",
            "C-g",
            "set-option",
            "-u",
            "key-table",
        ],
        vec!["bind-key", "-T", "locked", "F7", "new-window", "-d"],
        vec!["bind-key", "-n", "M-n", "new-window", "-d"],
    ] {
        server.run_checked(&bind).expect("bind");
    }
    let conn = connect(&server).await;
    let key = |k: &'static str| {
        let cfg = cfg.clone();
        async move { ops::typed_key(&cfg, pane, k, ROOT, None).await.expect(k) }
    };
    let bound = || async {
        let mut keys = ops::key_options(&conn).await.expect("options").root;
        keys.sort();
        keys
    };
    assert!(key("C-g").await.table.is_none());
    // Locked: a key of the root table is the program's again, and the
    // keys of the session's table are the ones bound without a prefix.
    assert!(key("M-n").await.unbound);
    assert_eq!(windows(&server).len(), 1);
    assert_eq!(bound().await, ["C-g", "F7"]);
    assert!(!key("F7").await.unbound);
    assert_eq!(windows(&server).len(), 2);
    // Unlocked by the same key.
    assert!(!key("C-g").await.unbound);
    assert!(!key("M-n").await.unbound);
    assert_eq!(windows(&server).len(), 3);
    assert_eq!(bound().await, ["C-g", "M-n"]);
}
