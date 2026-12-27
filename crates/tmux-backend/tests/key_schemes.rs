//! What a key scheme changes on a tmux server is recorded and put back
//! exactly (baseline 3.8): key tables with their notes, server, session
//! and window options, hooks, and the names in the environment. Every
//! server here is isolated; nothing touches the user's tmux.

use std::collections::BTreeMap;
use std::path::PathBuf;

use tmux_backend::keys::scheme::{self, Dirs};
use tmux_backend::keys::{Step, Target, differences};
use tmux_backend::server::tmux_program;
use tmux_backend::{Socket, TmuxServer};

fn target(server: &TmuxServer) -> Target {
    Target {
        program: tmux_program(),
        socket: Socket::Name(server.socket().to_owned()),
    }
}

/// A folder for one test, removed when it ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        let dir = PathBuf::from(format!("/tmp/drm-keyschemes-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch");
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Everything a scheme may change, as tmux prints it; of the environment
/// the names only.
fn dump(server: &TmuxServer) -> String {
    let run = |args: &[&str]| server.run_checked(args).expect("tmux");
    let mut out = String::new();
    let mut section = |title: &str, text: String| {
        out.push_str(&format!("## {title}\n{text}\n"));
    };
    section("keys", run(&["list-keys"]));
    for table in ["root", "prefix"] {
        section(
            &format!("notes {table}"),
            run(&["list-keys", "-N", "-P", "", "-T", table]),
        );
    }
    section("server", run(&["show-options", "-s"]));
    section("sessions", run(&["show-options", "-g"]));
    section("windows", run(&["show-options", "-gw"]));
    section("session hooks", run(&["show-hooks", "-g"]));
    section("window hooks", run(&["show-hooks", "-gw"]));
    for s in run(&["list-sessions", "-F", "#{session_id}"]).lines() {
        section(&format!("session {s}"), run(&["show-options", "-t", s]));
        section(&format!("session {s} hooks"), run(&["show-hooks", "-t", s]));
    }
    for w in run(&["list-windows", "-a", "-F", "#{window_id}"]).lines() {
        section(
            &format!("window {w}"),
            run(&["show-options", "-w", "-t", w]),
        );
    }
    for p in run(&["list-panes", "-a", "-F", "#{pane_id}"]).lines() {
        section(&format!("pane {p}"), run(&["show-options", "-p", "-t", p]));
    }
    let names: Vec<String> = run(&["show-environment", "-g"])
        .lines()
        .filter_map(|l| l.split_once('=').map(|(n, _)| n.to_owned()))
        .collect();
    section("environment", names.join("\n"));
    out
}

/// A person's own configuration: another prefix, bindings of their own
/// (with a note, repeating, in a table of their own, with text tmux has to
/// quote), options, an array, hooks, and a session's own option.
fn configure(server: &TmuxServer) {
    let conf = r##"
set -g prefix C-a
set -g prefix2 F12
unbind C-b
bind C-a send-prefix
bind -N "Split beside, in the same folder" | split-window -h -c "#{pane_current_path}"
bind -r M-h resize-pane -L 3
bind -n M-\; display-message "it's a \"quoted\" $HOME ~ #{pane_id} \\ end"
bind -T mine x display-message mine \; switch-client -T mine
bind c new-window -c "#{pane_current_path}"
unbind %
set -g status-left "[#S] #{?client_prefix,P,} "
set -g @mine "a b\tc 'd'"
set -s escape-time 7
set -gw mode-keys vi
set -ga terminal-overrides ",xterm*:Tc"
set -g status-format[1] "second #{session_name}"
set-hook -g after-new-window 'display-message "new window" ; if -F "#{x}" { display "q;r" }'
set-hook -ga after-new-window 'display-message again'
set-hook -gw pane-died 'display-message died'
set -t main display-time 1234
set-environment -g MINE "kept value"
"##;
    let file = std::env::temp_dir().join(format!(
        "drm-keyschemes-conf-{}-{}",
        std::process::id(),
        server.socket()
    ));
    std::fs::write(&file, conf).expect("conf");
    let sourced = server.run_checked(&["source-file", &file.display().to_string()]);
    let _ = std::fs::remove_file(&file);
    sourced.expect("the person's configuration");
}

/// A scheme that changes one of everything a record holds.
const SCHEME: &str = r##"
set -g prefix C-g
set -gu prefix2
unbind C-a
bind C-g send-prefix
bind | display-message "theirs"
unbind M-h
unbind -n M-\;
unbind -T mine x
bind -T theirs h select-pane -L \; switch-client -T theirs
bind -n C-p switch-client -T theirs
bind -r c new-window
bind % split-window -h
set -g status-left "theirs"
set -g status-right "#{@theirs}"
set -gu @mine
set -g @theirs "x"
set -s escape-time 0
set -gw mode-keys emacs
set -g terminal-overrides "theirs*:Tc"
set -g status 2
set -g status-format[1] "theirs"
set-hook -g after-new-window 'display-message theirs'
set-hook -gu pane-died
set-hook -g client-attached 'display-message attached'
set -t main display-time 1
set -t main status-interval 3
set-environment -g THEIRS 1
set-environment -g MINE "their value"
"##;

#[test]
fn a_record_is_put_back_exactly_over_a_scheme_that_changed_one_of_everything() {
    let server = TmuxServer::start(80, 24, "sh").expect("tmux");
    let scratch = Scratch::new("exact");
    let t = target(&server);
    configure(&server);
    let before = dump(&server);
    let record = t.record().expect("record");
    let environment = t.environment().expect("environment");
    assert_eq!(
        environment.get("MINE").map(String::as_str),
        Some("kept value")
    );
    // A record names the environment's variables and has no value.
    let written = serde_json::to_string(&record).expect("json");
    assert!(written.contains("\"MINE\""), "{written}");
    assert!(!written.contains("kept value"), "{written}");
    // What the person had is in it as tmux names it.
    let split = record
        .keys
        .iter()
        .find(|b| b.table == "prefix" && b.key == "|")
        .expect("their binding");
    assert_eq!(
        split.note.as_deref(),
        Some("Split beside, in the same folder")
    );
    assert!(
        record
            .keys
            .iter()
            .any(|b| b.table == "root" && b.key == "M-;")
    );

    let scheme = scratch.0.join("scheme.conf");
    std::fs::write(&scheme, SCHEME).expect("scheme");
    t.apply(&[
        Step::Environment {
            name: "THEIR_CONF".into(),
            value: scheme.display().to_string(),
        },
        Step::Source(scheme),
    ])
    .expect("apply");
    let during = t.record().expect("record");
    assert!(
        differences(&record, &during).len() > 20,
        "the scheme changed little: {:?}",
        differences(&record, &during)
    );
    assert_ne!(dump(&server), before);

    // The value of the variable the scheme changed, as the daemon keeps it.
    let earlier: BTreeMap<String, String> = [("MINE".to_owned(), "kept value".to_owned())].into();
    let refused = t
        .restore(&record, &earlier, &scratch.0.join("restore.tmux"))
        .expect("restore");
    assert_eq!(refused, Vec::<String>::new());
    assert_eq!(
        differences(&record, &t.record().expect("record")),
        Vec::<String>::new()
    );
    assert_eq!(dump(&server), before);
    assert_eq!(
        t.environment()
            .expect("environment")
            .get("MINE")
            .map(String::as_str),
        Some("kept value")
    );
    // Nothing more to put back: no command is run.
    assert_eq!(
        t.restore(&record, &earlier, &scratch.0.join("restore.tmux"))
            .expect("again"),
        Vec::<String>::new()
    );
    assert!(!scratch.0.join("restore.tmux").exists());
}

#[test]
fn the_shipped_scheme_adds_modes_and_goes_back_exactly() {
    let server = TmuxServer::start(80, 24, "sh").expect("tmux");
    let scratch = Scratch::new("zellij");
    let t = target(&server);
    configure(&server);
    let before = dump(&server);
    let record = t.record().expect("record");
    let dirs = Dirs::new(&scratch.0.join("state"), &scratch.0.join("data"));
    let zellij = scheme::find(scheme::ZELLIJ).expect("zellij");
    let steps = scheme::steps(zellij, &dirs, &tmux_program(), None).expect("steps");
    t.apply(&steps).expect("apply");

    let keys = server.run_checked(&["list-keys"]).expect("keys");
    let bound = |table: &str, key: &str| {
        keys.lines().any(|l| {
            let mut w = l.split_whitespace().skip_while(|w| *w != "-T").skip(1);
            w.next() == Some(table) && w.next() == Some(key)
        })
    };
    // A key without a prefix enters each mode, and each mode has its keys.
    for (key, table) in [
        ("C-p", "zellij-pane"),
        ("C-t", "zellij-tab"),
        ("C-n", "zellij-resize"),
        ("C-h", "zellij-move"),
        ("C-o", "zellij-session"),
    ] {
        assert!(
            keys.lines().any(|l| l.contains("-T root")
                && l.contains(key)
                && l.ends_with(&format!("switch-client -T {table}"))),
            "{key} does not enter {table}:\n{keys}"
        );
        assert!(bound(table, "Escape"), "{table} has no way out");
    }
    assert!(bound("zellij-pane", "h") && bound("zellij-tab", "n") && bound("zellij-locked", "C-g"));
    // The person's prefix and the keys behind it are as they were.
    assert_eq!(
        server
            .run_checked(&["show-options", "-gv", "prefix"])
            .expect("prefix")
            .trim(),
        "C-a"
    );
    assert!(bound("prefix", "|") && bound("mine", "x"));

    let refused = t
        .restore(&record, &BTreeMap::new(), &scratch.0.join("restore.tmux"))
        .expect("restore");
    assert_eq!(refused, Vec::<String>::new());
    assert_eq!(dump(&server), before);
}

#[test]
fn a_plugin_s_script_reaches_this_server_and_no_other() {
    let server = TmuxServer::start(80, 24, "sh").expect("tmux");
    let other = TmuxServer::start(80, 24, "sh").expect("another tmux");
    let scratch = Scratch::new("script");
    let t = target(&server);
    let script = scratch.0.join("plugin.tmux");
    // As a tpm plugin does: plain `tmux`, which finds its server in TMUX.
    std::fs::write(
        &script,
        "#!/bin/sh\ntmux set-option -g @plugin_ran \"$(tmux display-message -p '#{socket_path}')\"\ntmux bind-key Z display-message plugin\n",
    )
    .expect("script");
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("mode");
    }
    // The `tmux` the script calls is the one under test.
    let mut env = Vec::new();
    let program = tmux_program();
    if program.components().count() > 1 {
        let bin = scratch.0.join("bin");
        std::fs::create_dir_all(&bin).expect("bin");
        std::os::unix::fs::symlink(&program, bin.join("tmux")).expect("link");
        let path = std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        )))
        .expect("path");
        env.push(("PATH".to_owned(), path));
    }
    let before_other = dump(&other);
    t.apply(&[Step::Script {
        path: script.clone(),
        env,
    }])
    .expect("apply");
    let ran = server
        .run_checked(&["show-options", "-gv", "@plugin_ran"])
        .expect("option");
    assert_eq!(ran.trim(), t.socket_path().expect("socket"));
    assert_eq!(dump(&other), before_other);

    // A script that fails says so, with what it printed.
    std::fs::write(&script, "#!/bin/sh\necho broken >&2\nexit 3\n").expect("script");
    let said = t
        .apply(&[Step::Script {
            path: script,
            env: Vec::new(),
        }])
        .expect_err("failed");
    assert!(said.contains("broken"), "{said}");
}
