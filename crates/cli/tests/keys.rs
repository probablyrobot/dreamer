//! `dream keys`: a key scheme on Dreamer's own tmux server, and back to
//! the user's own keys, through the real `dream` and `dreamerd`.
//!
//! Every test has its own configuration, state, data and runtime
//! directories, its own home, and its own folder for tmux's sockets, so
//! "Dreamer's own server" (`tmux -L dreamer`) is a server of the test and
//! never the user's. Nothing is fetched from the network: the three
//! schemes that come from other projects are stood in for by small git
//! repositories made here, which `DREAMER_KEYS_URL` points `dream` at.
//!
//! Needs `dreamerd` built next to `dream` (a workspace build or test run
//! does that).

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use tmux_backend::TmuxServer;
use tmux_backend::server::tmux_program;

mod support;

const DREAM: &str = env!("CARGO_BIN_EXE_dream");

/// A person's own tmux configuration: another prefix, bindings of their
/// own (one with a note, one repeating, one without a prefix, one in a
/// table of their own, with text tmux has to quote), options and hooks.
const OWN_CONF: &str = r##"set -g prefix C-a
unbind C-b
bind C-a send-prefix
bind -N "Split beside, in the same folder" | split-window -h -c "#{pane_current_path}"
bind -r M-h resize-pane -L 3
bind -n M-\; display-message "it's a \"quoted\" $HOME ~ #{pane_id} \\ end"
bind -T mine x display-message mine \; switch-client -T mine
unbind %
set -g status-left "[#S] #{?client_prefix,P,} "
set -g @mine "a b\tc 'd'"
set -s escape-time 7
set -gw mode-keys vi
set -g status-format[1] "second #{session_name}"
set-hook -g after-new-window 'display-message "new window" ; if -F "#{x}" { display "q;r" }'
set-hook -gw pane-died 'display-message died'
"##;

struct Machine {
    root: PathBuf,
}

fn daemon() -> PathBuf {
    let p = PathBuf::from(DREAM).with_file_name("dreamerd");
    assert!(
        p.exists(),
        "{} is missing; build it with `cargo build -p dreamer-server`",
        p.display()
    );
    p
}

impl Machine {
    /// A machine with `dreamer.yaml` reading `yaml` and, when given, the
    /// person's own `tmux.conf` in Dreamer's configuration directory.
    fn new(yaml: &str, conf: Option<&str>) -> Machine {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // Short: Unix socket paths are limited to about 100 bytes.
        let root = PathBuf::from(format!("/tmp/drm-keys-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for d in ["cfg", "tx", "home", "fixtures"] {
            std::fs::create_dir_all(root.join(d)).expect("folder");
        }
        std::fs::set_permissions(root.join("tx"), std::fs::Permissions::from_mode(0o700))
            .expect("mode");
        std::fs::write(root.join("cfg/dreamer.yaml"), yaml).expect("settings");
        if let Some(conf) = conf {
            std::fs::write(root.join("cfg/tmux.conf"), conf).expect("tmux.conf");
        }
        Machine { root }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(DREAM);
        c.args(args)
            .env_remove("TMUX")
            .env_remove("TMUX_PANE")
            .env("DREAMER_RUNTIME_DIR", self.root.join("rt"))
            .env("DREAMER_STATE_DIR", self.root.join("st"))
            .env("DREAMER_DATA_DIR", self.root.join("data"))
            .env("DREAMER_CONFIG_DIR", self.root.join("cfg"))
            .env("DREAMER_FORBID_DEFAULT_TMUX", "1")
            .env("DREAMER_DAEMON", daemon())
            .env("DREAMER_TMUX", tmux_program())
            .env(
                "DREAMER_KEYS_URL",
                format!("file://{}", self.root.join("fixtures").display()),
            )
            .env("TMUX_TMPDIR", self.root.join("tx"))
            .env("HOME", self.root.join("home"))
            .env("SHELL", "/bin/sh")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdin(Stdio::null());
        c
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().expect("dream")
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(
            out.status.success(),
            "dream {args:?} failed ({:?}):\n{}{}\nthe daemon's log:\n{}",
            out.status,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr),
            self.daemon_log()
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// What a `dream` that fails says.
    fn refused(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(
            !out.status.success(),
            "dream {args:?} worked:\n{}",
            String::from_utf8_lossy(&out.stdout)
        );
        String::from_utf8_lossy(&out.stderr).into_owned()
    }

    fn daemon_log(&self) -> String {
        let log = std::fs::read_to_string(self.root.join("st/dreamerd.log")).unwrap_or_default();
        let lines: Vec<&str> = log.lines().collect();
        lines[lines.len().saturating_sub(40)..].join("\n")
    }

    /// `tmux -L dreamer` in this machine's socket folder.
    fn tmux_out(&self, args: &[&str]) -> Output {
        Command::new(tmux_program())
            .args(["-L", "dreamer"])
            .args(args)
            .env_remove("TMUX")
            .env_remove("TMUX_PANE")
            .env("TMUX_TMPDIR", self.root.join("tx"))
            .env("HOME", self.root.join("home"))
            .stdin(Stdio::null())
            .output()
            .expect("tmux")
    }

    fn tmux(&self, args: &[&str]) -> String {
        let out = self.tmux_out(args);
        assert!(
            out.status.success(),
            "tmux {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// Everything a scheme may change, as tmux prints it: key tables and
    /// their notes; server, session and window options, the global ones
    /// and each session's, window's and pane's own; hooks; and the names
    /// in the environment.
    fn dump(&self) -> String {
        let mut out = String::new();
        let mut section = |title: &str, text: String| {
            out.push_str(&format!("## {title}\n{text}\n"));
        };
        section("keys", self.tmux(&["list-keys"]));
        for table in ["root", "prefix"] {
            section(
                &format!("notes {table}"),
                self.tmux(&["list-keys", "-N", "-P", "", "-T", table]),
            );
        }
        section("server", self.tmux(&["show-options", "-s"]));
        section("sessions", self.tmux(&["show-options", "-g"]));
        section("windows", self.tmux(&["show-options", "-gw"]));
        section("session hooks", self.tmux(&["show-hooks", "-g"]));
        section("window hooks", self.tmux(&["show-hooks", "-gw"]));
        for s in self.tmux(&["list-sessions", "-F", "#{session_id}"]).lines() {
            section(
                &format!("session {s}"),
                self.tmux(&["show-options", "-t", s]),
            );
            section(
                &format!("session {s} hooks"),
                self.tmux(&["show-hooks", "-t", s]),
            );
        }
        for w in self
            .tmux(&["list-windows", "-a", "-F", "#{window_id}"])
            .lines()
        {
            section(
                &format!("window {w}"),
                self.tmux(&["show-options", "-w", "-t", w]),
            );
        }
        for p in self.tmux(&["list-panes", "-a", "-F", "#{pane_id}"]).lines() {
            section(
                &format!("pane {p}"),
                self.tmux(&["show-options", "-p", "-t", p]),
            );
        }
        let names: Vec<String> = self
            .tmux(&["show-environment", "-g"])
            .lines()
            .filter_map(|l| l.split_once('=').map(|(n, _)| n.to_owned()))
            .collect();
        section("environment", names.join("\n"));
        out
    }

    /// One call of the daemon's API, through `dream rpc`.
    fn rpc(&self, method: &str, params: serde_json::Value) -> serde_json::Value {
        use std::io::Write as _;
        let mut child = self
            .command(&["rpc"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("dream rpc");
        let request =
            serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let mut stdin = child.stdin.take().expect("stdin");
        writeln!(stdin, "{request}").expect("request");
        drop(stdin);
        let out = child.wait_with_output().expect("dream rpc");
        let said = String::from_utf8_lossy(&out.stdout);
        let answer: serde_json::Value = said
            .lines()
            .find_map(|l| serde_json::from_str(l).ok())
            .unwrap_or_else(|| {
                panic!(
                    "{method} was not answered: {said}{}",
                    String::from_utf8_lossy(&out.stderr)
                )
            });
        assert!(answer.get("error").is_none(), "{method} {params}: {answer}");
        answer["result"].clone()
    }

    /// Wait until the daemon knows `panes`. It hears of a pane tmux made
    /// a moment after tmux made it, and refuses a key for one it does not
    /// know yet.
    fn wait_for_panes(&self, panes: &[&str]) {
        wait_until("the daemon to know the panes", || {
            let known = self.rpc("tmux.topology", serde_json::json!({}));
            let ids: Vec<String> = known["panes"]
                .as_array()
                .map(|p| p.iter().map(|p| format!("%{}", p["id"])).collect())
                .unwrap_or_default();
            panes.iter().all(|want| ids.iter().any(|i| i == want))
        });
    }

    /// A key a window gives tmux: typed on `pane` and looked up in
    /// `table`, as the desktop does for a key bound without a prefix and
    /// for the keys of a mode. The table it leaves the person in.
    fn key(&self, pane: &str, table: &str, key: &str) -> Option<String> {
        let pane: u32 = pane.trim_start_matches('%').parse().expect("pane id");
        let r = self.rpc(
            "tmux.prefix_key",
            serde_json::json!({"pane": pane, "key": key, "table": table}),
        );
        assert_ne!(r["unbound"], true, "{key} is not bound in {table}: {r}");
        r["table"].as_str().map(str::to_owned)
    }

    /// The keys the server binds without a prefix, as the desktop reads
    /// them.
    fn keys_without_a_prefix(&self) -> Vec<String> {
        let r = self.rpc("tmux.key_options", serde_json::json!({}));
        r["root"]
            .as_array()
            .map(|keys| {
                keys.iter()
                    .filter_map(|k| k.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Whether `key` is bound in `table`, and to what.
    fn bound(&self, table: &str, key: &str) -> Option<String> {
        let out = self.tmux_out(&["list-keys", "-T", table, key]);
        let line = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        (out.status.success() && !line.is_empty()).then_some(line)
    }

    fn option(&self, flags: &str, name: &str) -> String {
        let out = self.tmux_out(&["show-options", flags, name]);
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    /// No binding of the server reads or writes the person's own tmux
    /// configuration (`~/.tmux.conf`, `~/.tmux`, `~/.config/tmux`).
    fn no_key_names_the_person_s_own_tmux_files(&self) {
        let home = self.root.join("home").display().to_string();
        let theirs: Vec<String> = ["~", "$HOME", "${HOME}", home.as_str()]
            .iter()
            .flat_map(|h| [format!("{h}/.tmux"), format!("{h}/.config/tmux")])
            .collect();
        for line in self.tmux(&["list-keys"]).lines() {
            assert!(
                !theirs.iter().any(|t| line.contains(t)),
                "a key names the person's own tmux files: {line}"
            );
        }
    }

    /// Wait until nothing a scheme started still runs: no process names
    /// this machine's scheme folder.
    fn wait_for_no_jobs(&self) {
        let folder = self.root.join("data/keys").display().to_string();
        wait_until("a scheme's commands to stop", || {
            let out = Command::new("ps")
                .args(["-axo", "command="])
                .output()
                .expect("ps");
            !String::from_utf8_lossy(&out.stdout)
                .lines()
                .any(|l| l.contains(&folder))
        });
    }

    /// A git repository standing in for `OWNER/NAME` on GitHub, with
    /// `files` (and whether each is executable), tagged `tag` when given.
    fn repository(&self, name: &str, files: &[(&str, &str, bool)], tag: Option<&str>) -> PathBuf {
        let dir = self.root.join("fixtures").join(name);
        let new = !dir.exists();
        std::fs::create_dir_all(&dir).expect("repository");
        if new {
            git(&dir, &["init", "--quiet"]);
        }
        for (file, text, executable) in files {
            let path = dir.join(file);
            std::fs::write(&path, text).expect("file");
            let mode = if *executable { 0o755 } else { 0o644 };
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).expect("mode");
        }
        git(&dir, &["add", "--all"]);
        git(
            &dir,
            &["commit", "--quiet", "--message", tag.unwrap_or("change")],
        );
        if let Some(tag) = tag {
            git(&dir, &["tag", tag]);
        }
        dir
    }

    /// The three repositories, as stand-ins written here.
    fn repositories(&self) {
        let tmux = tmux_program();
        let tmux = if tmux.components().count() > 1 {
            std::fs::canonicalize(&tmux).expect("tmux")
        } else {
            tmux
        };
        self.repository(
            "gpakosz/.tmux",
            &[
                (
                    ".tmux.conf",
                    &OH_MY_TMUX.replace("@TMUX@", &tmux.display().to_string()),
                    false,
                ),
                (
                    ".tmux.conf.local",
                    "set -g @omt_local yes\nbind e display-message local\n",
                    false,
                ),
            ],
            None,
        );
        self.repository(
            "tmux-plugins/tmux-sensible",
            &[("sensible.tmux", SENSIBLE_1, true)],
            Some("v1.0.0"),
        );
        self.repository(
            "tmux-plugins/tmux-sensible",
            &[("sensible.tmux", SENSIBLE_2, true)],
            Some("v2.0.0"),
        );
        self.repository(
            "tmux-plugins/tmux-pain-control",
            &[("pain_control.tmux", PAIN_CONTROL, true)],
            Some("v1.0.0"),
        );
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        let _ = self.run(&["shutdown"]);
        let _ = self.tmux_out(&["kill-server"]);
        if let Some(pid) = std::fs::read_to_string(self.root.join("rt/dreamerd.lock"))
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .filter(|p| platform::process_alive(*p))
        {
            let _ = Command::new("kill")
                .arg("-9")
                .arg(pid.to_string())
                .stderr(Stdio::null())
                .status();
        }
        support::remove_root(&self.root);
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
        .output()
        .expect("git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn wait_until(what: &str, mut ok: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !ok() {
        assert!(Instant::now() < deadline, "waited 20 s for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// In place of Oh my tmux: a configuration that finds itself and its
/// `.local` file through `TMUX_CONF` and `TMUX_CONF_LOCAL` in tmux's
/// environment, runs shell commands that call tmux back, sets a variable
/// in the environment, changes the prefix and keys with and without it,
/// and leaves a shell loop running that goes on setting an option.
const OH_MY_TMUX: &str = r##"set -g prefix C-x
bind C-x send-prefix
unbind C-a
set -g status-left "stand-in"
set -g status 2
set -s escape-time 10
bind -r H resize-pane -L 2
bind - split-window -v
bind | split-window -h
unbind -n M-\;
bind -n C-l send-keys C-l
set-hook -g after-split-window 'display-message split'
run 'test -n "$TMUX_CONF" && test -f "$TMUX_CONF_LOCAL"'
run '"@TMUX@" -S "#{socket_path}" set-environment -g TMUX_SOCKET "#{socket_path}"'
run '"@TMUX@" -S "#{socket_path}" source-file "$TMUX_CONF_LOCAL"'
run '"@TMUX@" -S "#{socket_path}" set-option -g @omt_conf "$TMUX_CONF"'
run -b 'while "@TMUX@" -S "#{socket_path}" set-option -g @omt_tick "$$" 2>/dev/null; do test -f "#{TMUX_CONF}"; sleep 0.2; done'
"##;

/// In place of tmux-sensible: a script that calls plain `tmux`, as a tpm
/// plugin does.
const SENSIBLE_1: &str = r##"#!/usr/bin/env bash
tmux set-option -s escape-time 0
tmux bind-key C-p previous-window
"##;

const SENSIBLE_2: &str = r##"#!/usr/bin/env bash
tmux set-option -s escape-time 0
tmux set-option -g display-time 4000
tmux set-window-option -g aggressive-resize on
tmux bind-key C-p previous-window
tmux bind-key C-n next-window
tmux bind-key R run-shell 'tmux source-file ~/.tmux.conf > /dev/null; tmux display-message "Sourced .tmux.conf!"'
"##;

const SENSIBLE_3: &str = r##"#!/usr/bin/env bash
tmux set-option -s escape-time 0
tmux set-option -g @sensible_three yes
tmux bind-key C-p previous-window
"##;

/// In place of tmux-pain-control.
const PAIN_CONTROL: &str = r##"#!/usr/bin/env bash
tmux bind-key "|" split-window -h -c "#{pane_current_path}"
tmux bind-key "-" split-window -v -c "#{pane_current_path}"
tmux bind-key -r H resize-pane -L 5
tmux bind-key h select-pane -L
tmux bind-key c new-window -c "#{pane_current_path}"
"##;

/// With each of the four, `dream keys use NAME` changes the keys of the
/// running server and `dream keys own` restores its key tables, options
/// and hooks exactly, over a configuration of the person's own that has
/// custom bindings and another prefix.
#[test]
fn each_scheme_changes_the_running_server_and_own_puts_everything_back_exactly() {
    let m = Machine::new("font:\n  size: 14\n", Some(OWN_CONF));
    m.repositories();
    m.ok(&["ls"]);
    assert_eq!(m.option("-gv", "prefix"), "C-a", "the person's prefix");
    let before = m.dump();
    let data = m.root.join("data/keys");

    // What each scheme must have changed while it is in use.
    let in_use = |name: &str| match name {
        "zellij" => {
            let enters = m.bound("root", "C-p").expect("C-p");
            assert!(enters.ends_with("switch-client -T zellij-pane"), "{enters}");
            assert!(m.bound("zellij-pane", "h").is_some());
            assert_eq!(m.option("-gv", "status"), "2");
            // The person's prefix and their keys behind it stay.
            assert_eq!(m.option("-gv", "prefix"), "C-a");
            assert!(m.bound("prefix", "|").is_some());
        }
        "sensible" => {
            assert!(m.bound("prefix", "C-n").is_some());
            assert_eq!(m.option("-sv", "escape-time"), "0");
            assert_eq!(m.option("-gv", "display-time"), "4000");
        }
        "pain-control" => {
            let split = m.bound("prefix", "-").expect("-");
            assert!(split.contains("split-window -v -c"), "{split}");
            assert!(m.bound("prefix", "H").expect("H").contains("-r"));
            assert!(m.bound("prefix", "h").is_some());
        }
        "oh-my-tmux" => {
            assert_eq!(m.option("-gv", "prefix"), "C-x");
            assert!(m.bound("prefix", "C-a").is_none());
            assert!(m.bound("root", "C-l").is_some());
            // Found where Dreamer keeps it, with its `.local` file as a
            // copy beside the fetched one.
            assert_eq!(
                m.option("-gv", "@omt_conf"),
                data.join("oh-my-tmux/repo/.tmux.conf")
                    .display()
                    .to_string()
            );
            assert_eq!(m.option("-gv", "@omt_local"), "yes");
            assert!(data.join("oh-my-tmux/tmux.conf.local").is_file());
            let environment = m.tmux(&["show-environment", "-g"]);
            assert!(environment.contains("TMUX_CONF_LOCAL="), "{environment}");
            assert!(environment.contains("TMUX_SOCKET="), "{environment}");
            // Its loop runs.
            wait_until("the loop's option", || {
                !m.option("-gv", "@omt_tick").is_empty()
            });
        }
        other => panic!("{other}"),
    };

    for name in ["oh-my-tmux", "sensible", "pain-control", "zellij"] {
        let said = m.ok(&["keys", "use", name]);
        assert!(
            said.contains("is applied to Dreamer's tmux server"),
            "{said}"
        );
        if name != "zellij" {
            // The first time: what is run, and from where.
            assert!(said.contains("is not part of Dreamer"), "{said}");
            assert!(
                said.contains(&format!("file://{}", m.root.join("fixtures").display())),
                "{said}"
            );
        }
        in_use(name);
        m.no_key_names_the_person_s_own_tmux_files();
        assert_ne!(m.dump(), before, "{name} changed nothing");
        let list = m.ok(&["keys", "list"]);
        assert!(list.contains(&format!("* {name}")), "{list}");
        assert!(list.contains(&format!("in use: {name}")), "{list}");

        let said = m.ok(&["keys", "own"]);
        assert!(said.contains("exactly as recorded"), "{said}");
        m.wait_for_no_jobs();
        assert_eq!(m.dump(), before, "after {name}");
        assert!(m.ok(&["keys", "list"]).contains("in use: your own keys"));
    }

    // Straight from one scheme to another: the first is undone first.
    m.ok(&["keys", "use", "oh-my-tmux"]);
    let said = m.ok(&["keys", "use", "sensible"]);
    // Downloaded already: nothing is fetched, and it says which commit.
    assert!(!said.contains("Fetching"), "{said}");
    assert!(said.contains("sensible: tag v2.0.0, commit "), "{said}");
    in_use("sensible");
    assert_eq!(m.option("-gv", "prefix"), "C-a", "Oh my tmux was undone");
    m.ok(&["keys", "use", "zellij"]);
    in_use("zellij");
    assert!(m.bound("prefix", "C-n").is_none(), "sensible was undone");

    // The person edits their tmux.conf while a scheme is in use: the
    // server reads it, the scheme stays over it, and going back keeps the
    // edit, which is theirs.
    let conf = m.root.join("cfg/tmux.conf");
    std::fs::write(&conf, format!("{OWN_CONF}set -g @edited yes\n")).expect("edit");
    wait_until("the edit", || m.option("-gv", "@edited") == "yes");
    wait_until("the scheme over the edit", || {
        m.bound("root", "C-p").is_some()
    });
    m.ok(&["keys", "own"]);
    assert_eq!(m.option("-gv", "@edited"), "yes");
    let after = m.dump();
    assert_eq!(
        after.replace("@edited yes\n", ""),
        before,
        "only the edit differs"
    );

    // A newer version of the scheme in use, fetched when asked: the
    // server gets it at once.
    m.ok(&["keys", "use", "sensible"]);
    m.repository(
        "tmux-plugins/tmux-sensible",
        &[("sensible.tmux", SENSIBLE_3, true)],
        Some("v3.0.0"),
    );
    assert_eq!(m.option("-gv", "@sensible_three"), "");
    let said = m.ok(&["keys", "update"]);
    assert!(said.contains("sensible: tag v3.0.0, commit "), "{said}");
    assert!(
        said.contains("is applied to Dreamer's tmux server"),
        "{said}"
    );
    assert_eq!(m.option("-gv", "@sensible_three"), "yes");
    assert!(m.bound("prefix", "C-n").is_none(), "version 2 was undone");
    m.ok(&["keys", "own"]);
    assert_eq!(m.dump(), after);
    // Nothing of the person's tmux was made or written.
    assert!(!m.root.join("home/.tmux.conf").exists());
    assert!(!m.root.join("home/.config").exists());
    assert!(!m.root.join("home/.tmux").exists());
    assert_eq!(
        std::fs::read_to_string(&conf).expect("tmux.conf"),
        format!("{OWN_CONF}set -g @edited yes\n")
    );
}

/// The choice is remembered: a server started later comes up with the
/// scheme in use, a daemon started later leaves it applied, and a choice
/// made while Dreamer is not running is applied when it starts.
#[test]
fn the_choice_is_kept_across_server_and_daemon_starts() {
    let m = Machine::new("font:\n  size: 14\n", Some(OWN_CONF));
    m.repositories();
    m.ok(&["ls"]);
    m.ok(&["keys", "use", "zellij"]);
    assert!(m.bound("root", "C-p").is_some());

    // The server ends, and Dreamer starts it again.
    m.tmux(&["kill-server"]);
    wait_until("Dreamer's server again", || m.run(&["ls"]).status.success());
    wait_until("the scheme on the new server", || {
        m.bound("root", "C-p").is_some()
    });
    assert_eq!(m.option("-gv", "prefix"), "C-a");
    let status = m.ok(&["keys", "status"]);
    assert!(status.contains("in use: zellij"), "{status}");

    // Another daemon: the scheme stays, and tmux.conf is not read over it.
    m.tmux(&["set-option", "-g", "@by_hand", "yes"]);
    m.ok(&["shutdown"]);
    wait_until("the daemon to stop", || {
        !m.root.join("rt/dreamerd.sock").exists()
    });
    m.ok(&["ls"]);
    assert!(m.bound("root", "C-p").is_some());
    assert_eq!(m.option("-gv", "status"), "2");

    // A choice made while Dreamer is not running.
    m.ok(&["shutdown"]);
    wait_until("the daemon to stop", || {
        !m.root.join("rt/dreamerd.sock").exists()
    });
    let said = m.ok(&["keys", "own"]);
    assert!(said.contains("Dreamer is not running"), "{said}");
    assert!(
        m.bound("root", "C-p").is_some(),
        "nothing changes without the daemon"
    );
    m.ok(&["ls"]);
    wait_until("the person's own keys", || m.bound("root", "C-p").is_none());
    assert!(m.bound("zellij-pane", "h").is_none());
    assert_eq!(m.option("-gv", "status"), "on");
    let status = m.ok(&["keys", "status"]);
    assert!(status.contains("in use: your own keys"), "{status}");
    assert!(status.contains("exactly as recorded"), "{status}");

    let said = m.ok(&["keys", "use", "pain-control"]);
    assert!(said.contains("is applied"), "{said}");
    m.ok(&["shutdown"]);
    wait_until("the daemon to stop", || {
        !m.root.join("rt/dreamerd.sock").exists()
    });
    let said = m.ok(&["keys", "use", "sensible"]);
    assert!(said.contains("Dreamer is not running"), "{said}");
    m.ok(&["ls"]);
    wait_until("sensible in place of pain-control", || {
        m.bound("prefix", "C-n").is_some() && m.bound("prefix", "H").is_none()
    });
}

/// In place of a tmux-pain-control that fails half way.
const PAIN_CONTROL_BROKEN: &str = r##"#!/usr/bin/env bash
tmux bind-key "|" split-window -h
tmux set-option -g @half_way yes
echo "no such thing" >&2
exit 3
"##;

/// Going back to the person's own keys is always possible. The record is
/// made once, before the first scheme, and no scheme's state is ever taken
/// for theirs; `dream keys own` works after another daemon started, after
/// the scheme's files were deleted, and after the server was started
/// again; a scheme that fails half way goes back by itself; and with the
/// record gone, the server is set from tmux's defaults and `tmux.conf`,
/// and says so.
#[test]
fn going_back_works_whatever_happened_since() {
    let m = Machine::new("font:\n  size: 14\n", Some(OWN_CONF));
    m.repositories();
    m.ok(&["ls"]);
    // The server as Dreamer starts it: tmux's defaults and tmux.conf.
    let fresh = m.dump();
    // Something the person did by hand, which no file has.
    m.tmux(&["bind-key", "F5", "display-message", "by hand"]);
    let before = m.dump();
    let file = m.root.join("st/keys/record.json");
    let record = || -> serde_json::Value {
        let text = std::fs::read_to_string(&file).expect("the record");
        let all: serde_json::Value = serde_json::from_str(&text).expect("json");
        all["record"].clone()
    };

    // One record, made before the first scheme and kept from scheme to
    // scheme.
    m.ok(&["keys", "use", "oh-my-tmux"]);
    let first = record();
    m.ok(&["keys", "use", "sensible"]);
    assert_eq!(record(), first, "the record was made again");
    m.ok(&["keys", "use", "zellij"]);
    assert_eq!(record(), first, "the record was made again");
    assert!(m.bound("prefix", "F5").is_some());

    // Another daemon, after one that stopped in the middle of applying
    // the scheme: the record is put back and the scheme applied again.
    let complete = || {
        std::fs::read_to_string(&file).is_ok_and(|t| {
            serde_json::from_str::<serde_json::Value>(&t)
                .is_ok_and(|v| v["complete"] == serde_json::Value::Bool(true))
        })
    };
    assert!(complete());
    m.ok(&["shutdown"]);
    wait_until("the daemon to stop", || {
        !m.root.join("rt/dreamerd.sock").exists()
    });
    let text = std::fs::read_to_string(&file).expect("the record");
    let mut all: serde_json::Value = serde_json::from_str(&text).expect("json");
    all["complete"] = serde_json::Value::Bool(false);
    std::fs::write(&file, all.to_string()).expect("the record");
    m.tmux(&["unbind-key", "-T", "root", "C-p"]);
    m.ok(&["ls"]);
    wait_until("the scheme applied to the end", || {
        complete() && m.bound("root", "C-p").is_some()
    });
    assert_eq!(record(), first, "the record was made again");
    let said = m.ok(&["keys", "own"]);
    assert!(said.contains("exactly as recorded"), "{said}");
    assert_eq!(m.dump(), before);
    assert!(!file.exists(), "on their own keys there is no record");

    // On their own keys the person changes something: the next record
    // has it.
    m.tmux(&["bind-key", "F6", "display-message", "later"]);
    let before = m.dump();
    m.ok(&["keys", "use", "pain-control"]);
    assert_ne!(record(), first);

    // The scheme's files are deleted while it is in use.
    std::fs::remove_dir_all(m.root.join("data/keys/pain-control")).expect("delete");
    let said = m.ok(&["keys", "own"]);
    assert!(said.contains("exactly as recorded"), "{said}");
    assert_eq!(m.dump(), before);

    // A scheme that fails half way goes back by itself.
    m.repository(
        "tmux-plugins/tmux-pain-control",
        &[("pain_control.tmux", PAIN_CONTROL_BROKEN, true)],
        Some("v2.0.0"),
    );
    let said = m.refused(&["keys", "use", "pain-control"]);
    assert!(said.contains("could not be applied"), "{said}");
    assert!(said.contains("no such thing"), "{said}");
    assert!(
        said.contains("your own keys again, exactly as recorded"),
        "{said}"
    );
    assert_eq!(m.dump(), before);
    assert!(!file.exists());
    let status = m.ok(&["keys", "status"]);
    assert!(status.contains("in use: your own keys"), "{status}");

    // The same from another scheme: that scheme is in use again as it
    // was, the choice is still that scheme, and the record is still the
    // person's own from before it.
    m.ok(&["keys", "use", "zellij"]);
    let kept = record();
    let zellij = m.dump();
    let said = m.refused(&["keys", "use", "pain-control"]);
    assert!(said.contains("could not be applied"), "{said}");
    assert!(said.contains("zellij is in use again"), "{said}");
    assert_eq!(m.dump(), zellij);
    assert_eq!(record(), kept);
    let status = m.ok(&["keys", "status"]);
    assert!(status.contains("in use: zellij"), "{status}");
    let said = m.ok(&["keys", "own"]);
    assert!(said.contains("exactly as recorded"), "{said}");
    assert_eq!(m.dump(), before);
    assert!(!file.exists());

    // Deleted, with another daemon: the scheme cannot be applied again,
    // and the server does not stay half in it.
    m.ok(&["keys", "use", "sensible"]);
    m.ok(&["shutdown"]);
    wait_until("the daemon to stop", || {
        !m.root.join("rt/dreamerd.sock").exists()
    });
    std::fs::remove_dir_all(m.root.join("data/keys/sensible")).expect("delete");
    m.ok(&["ls"]);
    wait_until("their own keys", || m.dump() == before);
    m.ok(&["keys", "own"]);
    assert_eq!(m.dump(), before);

    // The record is gone while a scheme is in use, one that left commands
    // running: tmux's defaults and tmux.conf, which is what a server
    // Dreamer starts has. What was done by hand is not back, and it says
    // so.
    m.ok(&["keys", "use", "oh-my-tmux"]);
    std::fs::remove_file(&file).expect("delete the record");
    let said = m.ok(&["keys", "own"]);
    assert!(said.contains("missing or could not be read"), "{said}");
    assert!(said.contains("tmux's defaults"), "{said}");
    m.wait_for_no_jobs();
    assert_eq!(m.dump(), fresh);
    let status = m.ok(&["keys", "status"]);
    assert!(status.contains("in use: your own keys"), "{status}");

    // A record that cannot be read, and another scheme chosen over it:
    // the same first, so what is recorded then is not the scheme's.
    m.ok(&["keys", "use", "zellij"]);
    std::fs::write(&file, "{ not a record").expect("spoil the record");
    m.ok(&["keys", "use", "sensible"]);
    assert!(m.bound("root", "C-p").is_none(), "zellij was undone");
    assert!(m.bound("prefix", "C-p").is_some());
    let said = m.ok(&["keys", "own"]);
    assert!(said.contains("exactly as recorded"), "{said}");
    assert_eq!(m.dump(), fresh);

    // The server is started again while a scheme is in use: the new one
    // gets the scheme, and going back gives what it started with.
    m.ok(&["keys", "use", "zellij"]);
    m.tmux(&["kill-server"]);
    wait_until("Dreamer's server again", || m.run(&["ls"]).status.success());
    wait_until("the scheme on the new server", || {
        m.bound("root", "C-p").is_some()
    });
    let said = m.ok(&["keys", "own"]);
    assert!(said.contains("exactly as recorded"), "{said}");
    assert_eq!(m.dump(), fresh);
}

/// A scheme's keys touch only Dreamer's own tmux settings. tmux-sensible
/// binds prefix R to read `~/.tmux.conf`, the person's own configuration;
/// on Dreamer's server that key reads Dreamer's `tmux.conf` and the scheme
/// again, and going back removes it with the rest.
#[test]
fn a_scheme_s_reload_key_reads_dreamer_s_configuration_not_the_person_s() {
    let m = Machine::new("font:\n  size: 14\n", Some(OWN_CONF));
    m.repositories();
    // Their own tmux configuration, which nothing here may read.
    std::fs::write(m.root.join("home/.tmux.conf"), "set -g @from_home yes\n").expect("home");
    m.ok(&["ls"]);
    let before = m.dump();
    m.ok(&["keys", "use", "sensible"]);
    m.no_key_names_the_person_s_own_tmux_files();
    let key = m.bound("prefix", "R").expect("R");
    let reload = m.root.join("data/keys/sensible/reload.tmux");
    assert!(
        key.contains(&format!("source-file {}", reload.display())),
        "{key}"
    );

    // What the key does: what tmux.conf sets is set again, the scheme is
    // over it again, and the key is still Dreamer's.
    m.tmux(&["set-option", "-g", "status-left", "by hand"]);
    m.tmux(&["unbind-key", "C-p"]);
    m.tmux(&["set-option", "-g", "display-time", "1"]);
    let out = m.tmux_out(&["source-file", &reload.display().to_string()]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        m.option("-gv", "status-left"),
        "[#S] #{?client_prefix,P,}",
        "tmux.conf was not read"
    );
    assert!(m.bound("prefix", "C-p").is_some());
    assert_eq!(m.option("-gv", "display-time"), "4000");
    assert_eq!(m.bound("prefix", "R").expect("R"), key);
    assert_eq!(m.option("-gv", "@from_home"), "");
    m.no_key_names_the_person_s_own_tmux_files();

    let said = m.ok(&["keys", "own"]);
    assert!(said.contains("exactly as recorded"), "{said}");
    assert_eq!(m.dump(), before);
    assert_eq!(
        std::fs::read_to_string(m.root.join("home/.tmux.conf")).expect("home"),
        "set -g @from_home yes\n"
    );
}

/// Only Dreamer's own tmux server: set to drive the user's, `dream keys
/// use` refuses before anything is fetched, written, or run; and a daemon
/// that drives another server refuses too and leaves that server alone.
#[test]
fn a_scheme_is_refused_for_a_server_that_is_not_dreamer_s_own() {
    let m = Machine::new("tmux:\n  server: default\n", None);
    m.repositories();
    for name in ["zellij", "sensible"] {
        let said = m.refused(&["keys", "use", name]);
        assert!(said.contains("your default tmux server"), "{said}");
        assert!(said.contains("Nothing was changed"), "{said}");
    }
    assert!(!m.root.join("st/keys").exists(), "a choice was written");
    assert!(!m.root.join("data/keys").exists(), "a scheme was fetched");
    assert!(
        !m.root.join("rt/dreamerd.sock").exists(),
        "a daemon started"
    );
    let sockets: Vec<_> = std::fs::read_dir(m.root.join("tx"))
        .expect("sockets")
        .flatten()
        .collect();
    assert!(sockets.is_empty(), "tmux ran: {sockets:?}");
    drop(m);

    // The settings say Dreamer's own, and the daemon was started on
    // another server (`-L`): it refuses, and that server is untouched.
    let other = TmuxServer::start(80, 24, "/bin/sh").expect("tmux");
    let m = Machine::new("font:\n  size: 14\n", None);
    let on_other = |args: &[&str]| {
        let mut c = m.command(args);
        // The other server's socket is where tmux puts sockets by default.
        c.env_remove("TMUX_TMPDIR");
        c.output().expect("dream")
    };
    let program = tmux_program().display().to_string();
    let started = on_other(&["ls", "-L", other.socket(), "--tmux", &program]);
    assert!(
        started.status.success(),
        "{}",
        String::from_utf8_lossy(&started.stderr)
    );
    let keys = other.run_checked(&["list-keys"]).expect("keys");
    let options = other.run_checked(&["show-options", "-g"]).expect("options");
    let out = on_other(&["keys", "use", "zellij"]);
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(!out.status.success(), "{said}");
    assert!(said.contains("which is not its own"), "{said}");
    assert_eq!(other.run_checked(&["list-keys"]).expect("keys"), keys);
    assert_eq!(
        other.run_checked(&["show-options", "-g"]).expect("options"),
        options
    );
    // The choice went back to the person's own keys.
    let list = String::from_utf8_lossy(&on_other(&["keys", "list"]).stdout).into_owned();
    assert!(list.contains("in use: your own keys"), "{list}");
    let _ = on_other(&["shutdown"]);
}

/// A scheme is fetched only when asked, at its newest version tag or the
/// default branch's head, and the commit is recorded and shown.
#[test]
fn a_scheme_is_fetched_when_asked_at_its_newest_tag_and_the_commit_is_shown() {
    let m = Machine::new("font:\n  size: 14\n", None);
    m.repositories();
    let sensible = m.root.join("fixtures/tmux-plugins/tmux-sensible");
    let list = m.ok(&["keys", "list"]);
    assert!(
        list.contains("sensible      not downloaded (github.com/tmux-plugins/tmux-sensible)"),
        "{list}"
    );
    assert!(list.contains("zellij        part of Dreamer"), "{list}");
    assert!(
        !m.root.join("data/keys").exists(),
        "listing fetched something"
    );

    // No daemon runs: the scheme is fetched and the choice kept.
    let said = m.ok(&["keys", "use", "sensible"]);
    assert!(said.contains("a bash script"), "{said}");
    assert!(said.contains("MIT license"), "{said}");
    assert!(said.contains("Dreamer is not running"), "{said}");
    let two = git(&sensible, &["rev-parse", "v2.0.0^{commit}"]);
    let list = m.ok(&["keys", "list"]);
    assert!(
        list.contains(&format!(
            "* sensible      downloaded: tag v2.0.0, commit {}",
            &two[..12]
        )),
        "{list}"
    );
    let source: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(m.root.join("data/keys/sensible/source.json")).expect("source"),
    )
    .expect("json");
    assert_eq!(source["commit"], two.as_str());
    assert_eq!(source["tag"], "v2.0.0");
    let checkout = m.root.join("data/keys/sensible/repo");
    assert_eq!(
        std::fs::read_to_string(checkout.join("sensible.tmux")).expect("script"),
        SENSIBLE_2
    );
    assert!(!checkout.join(".git").exists(), "it could update itself");

    // A newer tag upstream changes nothing until `update` is asked for.
    m.repository(
        "tmux-plugins/tmux-sensible",
        &[("sensible.tmux", SENSIBLE_3, true)],
        Some("v3.0.0"),
    );
    let three = git(&sensible, &["rev-parse", "v3.0.0^{commit}"]);
    assert!(m.ok(&["keys", "use", "sensible"]).contains("tag v2.0.0"));
    assert!(m.ok(&["keys", "list"]).contains("tag v2.0.0"));
    let said = m.ok(&["keys", "update", "sensible"]);
    assert!(
        said.contains(&format!(
            "sensible: tag v3.0.0, commit {} (was commit {})",
            &three[..12],
            &two[..12]
        )),
        "{said}"
    );
    let said = m.ok(&["keys", "update"]);
    assert!(
        said.contains("sensible: already the newest (tag v3.0.0"),
        "{said}"
    );

    // No tags: the default branch's head.
    let omt = m.root.join("fixtures/gpakosz/.tmux");
    let head = git(&omt, &["rev-parse", "HEAD"]);
    m.ok(&["keys", "use", "oh-my-tmux"]);
    assert!(m.ok(&["keys", "list"]).contains(&format!(
        "* oh-my-tmux    downloaded: the default branch, commit {}",
        &head[..12]
    )));

    // Over HTTPS only (or from a folder, as here).
    let mut plain = m.command(&["keys", "use", "pain-control"]);
    plain.env("DREAMER_KEYS_URL", "http://example.invalid");
    let out = plain.output().expect("dream");
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(!out.status.success() && said.contains("https://"), "{said}");
    assert!(!m.root.join("data/keys/pain-control").exists());

    let said = m.refused(&["keys", "update", "pain-control"]);
    assert!(said.contains("is not downloaded"), "{said}");
    assert!(
        m.ok(&["keys", "update", "zellij"])
            .contains("is part of Dreamer")
    );
    let said = m.refused(&["keys", "use", "vim"]);
    assert!(said.contains("is not a key scheme"), "{said}");
    assert!(
        !m.root.join("rt/dreamerd.sock").exists(),
        "a daemon started"
    );
}

/// With the shipped `zellij` scheme in use, a window's keys follow its
/// modes: the keys the desktop reads as bound without a prefix are the
/// scheme's, Ctrl-p enters the pane mode, its keys move the focus and
/// the mode holds, Escape and a key it does not bind leave it, and a
/// locked session takes none of them. Back on the person's own keys,
/// none is taken.
#[test]
fn the_zellij_scheme_s_modes_are_followed_key_by_key() {
    let m = Machine::new("font:\n  size: 14\n", None);
    m.ok(&["ls"]);
    assert_eq!(
        m.keys_without_a_prefix(),
        Vec::<String>::new(),
        "Dreamer's own tmux.conf binds no key without a prefix"
    );
    m.ok(&["keys", "use", "zellij"]);
    let taken = m.keys_without_a_prefix();
    for key in [
        "C-p", "C-t", "C-n", "C-h", "C-o", "C-s", "C-g", "C-q", "M-n", "M-Left",
    ] {
        assert!(taken.contains(&key.to_owned()), "{key}: {taken:?}");
    }
    assert!(!taken.iter().any(|k| k.contains("Mouse")), "{taken:?}");

    // Two panes side by side, the right one active.
    m.tmux(&["split-window", "-h"]);
    let panes = m.tmux(&["list-panes", "-F", "#{pane_id}"]);
    let panes: Vec<&str> = panes.lines().collect();
    let (left, right) = (panes[0], panes[1]);
    m.wait_for_panes(&[left, right]);
    let active = || {
        m.tmux(&["display-message", "-p", "#{pane_id}"])
            .trim()
            .to_owned()
    };
    assert_eq!(active(), right);

    // Ctrl-p enters the pane mode; `h` and `l` move the focus and stay.
    let pane = Some("zellij-pane".to_owned());
    assert_eq!(m.key(right, "root", "C-p"), pane);
    assert_eq!(m.key(right, "zellij-pane", "h"), pane);
    assert_eq!(active(), left);
    assert_eq!(m.key(left, "zellij-pane", "l"), pane);
    assert_eq!(active(), right);
    // Escape leaves it.
    assert_eq!(m.key(right, "zellij-pane", "Escape"), None);
    // So does a key the mode does not bind, and nothing else happens.
    assert_eq!(m.key(right, "root", "C-p"), pane);
    assert_eq!(m.key(right, "zellij-pane", "q"), None);
    assert_eq!(
        (active(), m.tmux(&["list-panes"]).lines().count()),
        (right.to_owned(), 2)
    );
    // A key that makes something acts and leaves the mode.
    assert_eq!(m.key(right, "root", "C-p"), pane);
    assert_eq!(m.key(right, "zellij-pane", "n"), None);
    assert_eq!(m.tmux(&["list-panes"]).lines().count(), 3);
    // Without a mode, Alt and a direction moves the focus.
    m.tmux(&["select-pane", "-t", right]);
    assert_eq!(m.key(right, "root", "M-h"), None);
    assert_eq!(active(), left);

    // Locked (Ctrl-g): the scheme's keys are the program's, until
    // Ctrl-g again.
    assert_eq!(m.key(left, "root", "C-g"), None);
    assert_eq!(m.keys_without_a_prefix(), ["C-g"]);
    let pane_id: u32 = left.trim_start_matches('%').parse().expect("pane id");
    let r = m.rpc(
        "tmux.prefix_key",
        serde_json::json!({"pane": pane_id, "key": "C-p", "table": "root"}),
    );
    assert_eq!(
        (&r["unbound"], r["table"].as_str()),
        (&serde_json::json!(true), None)
    );
    assert_eq!(m.key(left, "root", "C-g"), None);
    assert_eq!(m.key(left, "root", "C-p"), pane);

    // Your own keys again: none is taken from the programs.
    m.ok(&["keys", "own"]);
    assert_eq!(m.keys_without_a_prefix(), Vec::<String>::new());
    let r = m.rpc(
        "tmux.prefix_key",
        serde_json::json!({"pane": pane_id, "key": "C-p", "table": "root"}),
    );
    assert_eq!(r["unbound"], true, "{r}");
}

/// What the fetched schemes use beyond the prefix and one key, through a
/// window's keys (stand-ins for the downloads): a repeating key repeats
/// without the prefix, under the scheme's own prefix too, and a key
/// bound without a prefix is listed and runs its binding.
#[test]
fn the_fetched_schemes_repeating_and_prefixless_keys_are_followed() {
    let m = Machine::new("font:\n  size: 14\n", None);
    m.repositories();
    m.ok(&["ls"]);
    m.tmux(&["split-window", "-h"]);
    let active = m.tmux(&["display-message", "-p", "#{pane_id}"]);
    let pane: u32 = active
        .trim()
        .trim_start_matches('%')
        .parse()
        .expect("pane id");
    m.wait_for_panes(&[active.trim()]);
    let width = || -> u32 {
        m.tmux(&[
            "display-message",
            "-p",
            "-t",
            active.trim(),
            "#{pane_width}",
        ])
        .trim()
        .parse()
        .expect("width")
    };
    let repeats = |scheme: &str, by: u32| {
        let at = width();
        let r = m.rpc(
            "tmux.prefix_key",
            serde_json::json!({"pane": pane, "key": "H"}),
        );
        assert_eq!(
            (r["table"].as_str(), r["repeat_ms"].as_u64()),
            (Some("prefix"), Some(500)),
            "{scheme}: {r}"
        );
        assert_eq!(width(), at + by, "{scheme}");
        // The key alone, within its time.
        let r = m.rpc(
            "tmux.prefix_key",
            serde_json::json!({"pane": pane, "key": "H", "table": "prefix", "repeating": true}),
        );
        assert_eq!(r["table"].as_str(), Some("prefix"), "{scheme}: {r}");
        assert_eq!(width(), at + 2 * by, "{scheme}");
    };

    m.ok(&["keys", "use", "pain-control"]);
    repeats("pain-control", 5);
    assert_eq!(m.keys_without_a_prefix(), Vec::<String>::new());

    // Oh my tmux: another prefix, and a key bound without one.
    m.ok(&["keys", "use", "oh-my-tmux"]);
    repeats("oh-my-tmux", 2);
    assert_eq!(m.keys_without_a_prefix(), ["C-l"]);
    m.tmux(&["respawn-pane", "-k", "-t", active.trim(), "cat -v"]);
    assert_eq!(m.key(active.trim(), "root", "C-l"), None);
    // Its binding sends the key on to the program.
    wait_until("Ctrl-l sent on by the binding", || {
        m.tmux(&["capture-pane", "-p", "-t", active.trim()])
            .contains("^L")
    });

    m.ok(&["keys", "own"]);
    assert_eq!(m.keys_without_a_prefix(), Vec::<String>::new());
}
