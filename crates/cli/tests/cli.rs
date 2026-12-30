//! An isolated tmux session discovered and controlled entirely through the
//! `dream` CLI, with `dreamerd` started on demand. Nothing here uses a GUI.
//!
//! Needs `dreamerd` built next to `dream` (a workspace build or test run
//! does that).

use std::path::PathBuf;
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use tmux_backend::TmuxServer;
use tmux_backend::server::tmux_program;

mod support;

const DREAM: &str = env!("CARGO_BIN_EXE_dream");

struct Cli {
    root: PathBuf,
    tmux: TmuxServer,
}

impl Cli {
    fn new() -> Cli {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root = PathBuf::from(format!("/tmp/drm-cli-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("root");
        let tmux = TmuxServer::start(120, 40, "/bin/sh").expect("tmux");
        tmux.run_checked(&["set-option", "-g", "default-shell", "/bin/sh"])
            .expect("shell");
        Cli { root, tmux }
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

    /// Run `dream` with private directories, the isolated tmux server, and
    /// the guard that keeps any daemon away from the user's own tmux.
    fn run(&self, args: &[&str]) -> Output {
        self.run_as(args, &[])
    }

    /// As [`Cli::run`], with `env` set over it: another home and other
    /// private directories make another machine of the same test.
    fn run_as(&self, args: &[&str], env: &[(&str, &std::path::Path)]) -> Output {
        let mut c = Command::new(DREAM);
        c.args(args)
            .env("DREAMER_RUNTIME_DIR", self.root.join("rt"))
            .env("DREAMER_STATE_DIR", self.root.join("st"))
            .env("DREAMER_DATA_DIR", self.root.join("data"))
            .env("DREAMER_FORBID_DEFAULT_TMUX", "1")
            .env("DREAMER_DAEMON", Self::daemon())
            .env("DREAMER_SSH", self.root.join("ssh"))
            .env("DREAMER_CONFIG_DIR", self.root.join("config"))
            .env("DREAMER_TEST_BACKOFF_MS", "100")
            .env("DREAMER_TEST_EXTENSION_HEARTBEAT_MS", "300")
            .env("DREAMER_TEST_EXTENSION_BACKOFF_MS", "100")
            .env("DREAMER_TEST_AGENT_STALE_MS", "4000");
        for (k, v) in env {
            c.env(k, v);
        }
        c.output().expect("dream")
    }

    /// `dream <args> -L <isolated> --tmux <baseline>`.
    fn on_tmux(&self, args: &[&str]) -> Output {
        let program = tmux_program().display().to_string();
        let mut all: Vec<&str> = args.to_vec();
        let at = all.iter().position(|a| *a == "--").unwrap_or(all.len());
        all.splice(
            at..at,
            ["-L", self.tmux.socket(), "--tmux", program.as_str()],
        );
        self.run(&all)
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.on_tmux(args);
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

    /// The end of this test's daemon log: a failure that says "see its log"
    /// (a daemon that never started) is explained there and nowhere else.
    fn daemon_log(&self) -> String {
        let path = self.root.join("st/dreamerd.log");
        match std::fs::read_to_string(&path) {
            Ok(log) => {
                let lines: Vec<&str> = log.lines().collect();
                lines[lines.len().saturating_sub(40)..].join("\n")
            }
            Err(e) => format!("({}: {e})", path.display()),
        }
    }

    fn topology(&self) -> serde_json::Value {
        serde_json::from_str(&self.ok(&["ls", "--json"])).expect("json")
    }

    fn wait_for_text(&self, pane: &str, text: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let shown = self
                .tmux
                .run_checked(&["capture-pane", "-p", "-t", pane])
                .unwrap_or_default();
            if shown.contains(text) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "pane {pane} never showed {text:?}:\n{shown}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for Cli {
    fn drop(&mut self) {
        let _ = self.run(&["shutdown"]);
        if let Some(pid) = std::fs::read_to_string(self.root.join("rt/dreamerd.lock"))
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .filter(|p| platform::process_alive(*p))
        {
            let _ = Command::new("kill")
                .arg("-9")
                .arg(pid.to_string())
                .stderr(std::process::Stdio::null())
                .status();
        }
        support::remove_root(&self.root);
    }
}

/// The `dream mirrors` line for generation 1 of a pane (any epoch).
fn mirror_line(mirrors: &str, pane: u64) -> Option<&str> {
    mirrors
        .lines()
        .find(|l| l.starts_with(&format!("%{pane} gen 1 epoch ")))
}

#[test]
fn an_isolated_session_is_discovered_and_controlled_from_the_cli() {
    let cli = Cli::new();
    // Nothing runs yet; diagnostics say so without starting anything.
    let doctor = String::from_utf8_lossy(&cli.run(&["doctor"]).stdout).into_owned();
    assert!(doctor.contains("daemon   not running"), "{doctor}");
    assert!(!cli.run(&["status"]).status.success());

    // Discover: the first `ls` starts the daemon on the isolated server.
    let t = cli.topology();
    assert_eq!(t["sessions"].as_array().map(Vec::len), Some(1));
    assert_eq!(t["sessions"][0]["name"], "main");
    let first = t["panes"][0]["id"].as_u64().expect("pane id");
    let window = t["windows"][0]["id"].as_u64().expect("window id");
    let text = cli.ok(&["ls"]);
    assert!(
        text.contains("$0 main") && text.contains(&format!("%{first}*")),
        "{text}"
    );

    // Control.
    let out = cli.ok(&[
        "act",
        "split",
        &format!("%{first}"),
        "-h",
        "--percent",
        "40",
        "--",
        "sh",
        "-c",
        "echo cli-split-ok; exec cat",
    ]);
    assert!(out.contains("completed: created pane %"), "{out}");
    let second: u64 = out
        .split("created pane %")
        .nth(1)
        .and_then(|s| s.split_whitespace().next())
        .and_then(|s| s.parse().ok())
        .expect("new pane id");
    cli.wait_for_text(&format!("%{second}"), "cli-split-ok");

    cli.ok(&[
        "act",
        "send",
        &format!("%{second}"),
        "typed by dream",
        "--enter",
    ]);
    cli.wait_for_text(&format!("%{second}"), "typed by dream");
    // Keys for the first pane's shell, once it is at its prompt: their
    // output has to have a line to itself.
    cli.tmux.wait_prompt(&format!("%{first}")).expect("prompt");
    cli.ok(&[
        "act",
        "keys",
        &format!("%{first}"),
        "e",
        "c",
        "h",
        "o",
        "Space",
        "k",
        "e",
        "y",
        "e",
        "d",
        "Enter",
    ]);
    cli.wait_for_text(&format!("%{first}"), "\nkeyed");
    // The daemon's own mirror of the pane shows the same output.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let mirrored = cli.ok(&["read", &format!("%{first}"), "--history", "100"]);
        if mirrored.lines().any(|l| l == "keyed") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "mirror never showed the output:\n{mirrored}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    // Mirrors follow tmux asynchronously; a new pane is attached shortly.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let mirrors = cli.ok(&["mirrors"]);
        let live = |p: u64| mirror_line(&mirrors, p).is_some_and(|l| l.contains(" live warm "));
        if live(first) && live(second) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "mirrors never converged:\n{mirrors}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }

    let out = cli.ok(&["tier", &format!("%{first}"), "hot"]);
    assert_eq!(out.trim(), format!("%{first} is hot"));
    assert!(
        cli.ok(&["mirrors"])
            .lines()
            .any(|l| l.starts_with(&format!("%{first} gen 1 epoch ")) && l.contains(" live hot "))
    );

    let out = cli.ok(&["act", "rename", &format!("@{window}"), "from cli #1"]);
    assert!(out.contains("named \"from cli #1\""), "{out}");
    let out = cli.ok(&["act", "resize", &format!("%{second}"), "--width", "30"]);
    assert!(out.contains(&format!("pane %{second} is 30x")), "{out}");
    cli.ok(&["act", "select", &format!("%{first}")]);
    let out = cli.ok(&["act", "zoom", &format!("%{first}")]);
    assert!(out.contains("is zoomed"), "{out}");
    cli.ok(&["act", "zoom", &format!("%{first}")]);

    // An idempotent split runs once.
    let a = cli.ok(&["act", "split", &format!("%{first}"), "-v", "--key", "once"]);
    let b = cli.ok(&["act", "split", &format!("%{first}"), "-v", "--key", "once"]);
    assert_eq!(a.split_whitespace().next(), b.split_whitespace().next());
    let t = cli.topology();
    assert_eq!(t["panes"].as_array().map(Vec::len), Some(3));
    assert_eq!(t["windows"][0]["name"], "from cli #1");

    let out = cli.ok(&["act", "kill", &format!("%{second}")]);
    assert!(out.contains("is gone"), "{out}");

    // A refused action exits 1 and says why; nothing changed.
    let refused = cli.on_tmux(&["act", "select", "%999"]);
    assert_eq!(refused.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&refused.stdout).contains("failed: pane %999 does not exist"));
    assert_eq!(cli.topology()["panes"].as_array().map(Vec::len), Some(2));

    // The ledger, through the CLI.
    let list: Vec<serde_json::Value> = serde_json::from_str(&String::from_utf8_lossy(
        &cli.run(&["actions", "--json"]).stdout,
    ))
    .expect("json");
    assert_eq!(
        list.len(),
        11,
        "the repeated idempotent split adds no record: {list:#?}"
    );
    assert_eq!(list[0]["state"], "failed");
    let id = list[1]["id"].as_str().expect("id");
    let one = String::from_utf8_lossy(&cli.run(&["actions", id]).stdout).into_owned();
    assert!(one.starts_with(id) && one.contains("completed"), "{one}");

    let doctor = String::from_utf8_lossy(&cli.run(&["doctor"]).stdout).into_owned();
    assert!(doctor.contains("daemon   running"), "{doctor}");
    assert!(
        doctor.contains("11 actions (10 completed, 1 failed)"),
        "{doctor}"
    );
    assert!(
        doctor.contains(&format!("(-L {}) live", cli.tmux.socket())),
        "{doctor}"
    );

    // A different tmux server than the running daemon drives is refused.
    let other = cli.run(&["ls", "-L", "some-other-socket"]);
    assert!(!other.status.success());
    assert!(String::from_utf8_lossy(&other.stderr).contains("dream shutdown"));

    let out = String::from_utf8_lossy(&cli.run(&["shutdown"]).stdout).into_owned();
    assert!(out.contains("keep running"), "{out}");
    cli.tmux
        .run_checked(&["has-session", "-t", "main"])
        .expect("tmux keeps running");
}

impl Cli {
    /// `dream bridge --stdio` for the isolated tmux server, with the same
    /// private environment as every other call here.
    fn bridge(&self, daemon: PathBuf) -> tokio::process::Child {
        let program = tmux_program().display().to_string();
        tokio::process::Command::new(DREAM)
            .args(["bridge", "--stdio", "-L", self.tmux.socket()])
            .args(["--tmux", program.as_str()])
            .env("DREAMER_RUNTIME_DIR", self.root.join("rt"))
            .env("DREAMER_STATE_DIR", self.root.join("st"))
            .env("DREAMER_DATA_DIR", self.root.join("data"))
            .env("DREAMER_FORBID_DEFAULT_TMUX", "1")
            .env("DREAMER_DAEMON", daemon)
            .env("DREAMER_CONFIG_DIR", self.root.join("config"))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .expect("bridge")
    }

    fn daemon_pid(&self) -> Option<u32> {
        std::fs::read_to_string(self.root.join("rt/dreamerd.lock"))
            .ok()
            .and_then(|s| s.trim().parse().ok())
    }
}

#[test]
fn the_stdio_bridge_carries_a_whole_session_and_leaves_the_daemon_running() {
    let cli = Cli::new();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        // The bridge starts the daemon; a client speaks to it through the
        // bridge's pipes exactly as it would through the socket.
        let mut bridge = cli.bridge(Cli::daemon());
        let stdout = bridge.stdout.take().expect("stdout");
        let stdin = bridge.stdin.take().expect("stdin");
        let client = client::Client::over(stdout, stdin, "bridge-test", 64)
            .await
            .expect("handshake through the bridge");
        let pid = cli.daemon_pid().expect("the bridge started a daemon");
        assert_eq!(client.welcome.pid, pid);
        let api::Response::DaemonStatus(s) = client
            .call(api::Request::DaemonStatus(api::Empty {}))
            .await
            .expect("status through the bridge")
        else {
            panic!("unexpected reply");
        };
        assert_eq!(
            s.endpoints.first().map(|e| e.socket.as_str()),
            Some(format!("-L {}", cli.tmux.socket()).as_str())
        );

        // Closing the client's side ends the bridge, not the daemon.
        drop(client);
        let status = tokio::time::timeout(Duration::from_secs(10), bridge.wait())
            .await
            .expect("the bridge ends when its input ends")
            .expect("wait");
        assert!(status.success(), "bridge exit {status:?}");
        assert!(platform::process_alive(pid), "the daemon keeps running");
    });
    let out = cli.run(&["status"]);
    assert!(out.status.success(), "dream status after the bridge");

    // With no daemon to reach, the bridge says why on standard error and
    // writes nothing at all where protocol bytes would go.
    let _ = cli.run(&["shutdown"]);
    // Wait until nothing answers (an unreaped daemon in a container with no
    // init still looks alive by pid, so ask the socket).
    let deadline = Instant::now() + Duration::from_secs(10);
    while cli.run(&["status"]).status.success() {
        assert!(Instant::now() < deadline, "daemon did not stop");
        std::thread::sleep(Duration::from_millis(50));
    }
    let out = rt.block_on(async {
        let mut child = cli.bridge(cli.root.join("no-such-dreamerd"));
        drop(child.stdin.take());
        child.wait_with_output().await.expect("bridge output")
    });
    assert!(!out.status.success());
    assert!(out.stdout.is_empty(), "stdout: {:?}", out.stdout);
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("could not start dreamerd"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Kills a daemon by its lock file when dropped, so a failed test leaves
/// nothing running.
struct DaemonGuard(PathBuf);

impl DaemonGuard {
    fn pid(&self) -> Option<u32> {
        std::fs::read_to_string(self.0.join("dreamerd.lock"))
            .ok()
            .and_then(|s| s.trim().parse().ok())
    }
}

impl Drop for DaemonGuard {
    fn drop(&mut self) {
        if let Some(pid) = self.pid().filter(|p| platform::process_alive(*p)) {
            let _ = Command::new("kill")
                .arg("-9")
                .arg(pid.to_string())
                .stderr(std::process::Stdio::null())
                .status();
        }
    }
}

#[test]
fn the_local_daemon_reaches_a_remote_daemon_through_ssh_and_the_bridge() {
    let cli = Cli::new();
    // The "remote host": its own tmux server and private daemon
    // directories, reached only through a stand-in ssh that does what sshd
    // does with the command (hand it to a shell), in that host's
    // environment. No listener and no PTY anywhere.
    let far = TmuxServer::start(100, 30, "/bin/sh").expect("remote tmux");
    far.run_checked(&["rename-session", "-t", "main", "faraway"])
        .expect("rename");
    let far_root = cli.root.join("far");
    let far_daemon = DaemonGuard(far_root.join("rt"));
    let ssh_argv = cli.root.join("ssh-argv");
    let ssh = cli.root.join("ssh");
    std::fs::write(
        &ssh,
        format!(
            r#"#!/bin/sh
printf '%s\n' "$@" > '{argv}'
[ "$1" = -T ] || exit 90
while [ "$1" != -- ]; do shift; done
echo "stand-in ssh: connected to $2" >&2
export DREAMER_RUNTIME_DIR='{rt}' DREAMER_STATE_DIR='{st}'
export DREAMER_FORBID_DEFAULT_TMUX=1 DREAMER_DAEMON='{daemon}'
exec /bin/sh -c "$3"
"#,
            argv = ssh_argv.display(),
            rt = far_root.join("rt").display(),
            st = far_root.join("st").display(),
            daemon = Cli::daemon().display(),
        ),
    )
    .expect("stand-in ssh");
    std::fs::set_permissions(&ssh, std::os::unix::fs::PermissionsExt::from_mode(0o755))
        .expect("chmod");
    let program = tmux_program().display().to_string();
    let connect = [
        "hosts",
        "connect",
        "devbox",
        "devbox",
        "--dream",
        DREAM,
        "--remote-socket",
        far.socket(),
        "--remote-tmux",
        program.as_str(),
    ];

    let out = cli.ok(&connect);
    assert!(out.contains("devbox (devbox) live: dreamerd pid"), "{out}");
    let argv = std::fs::read_to_string(&ssh_argv).expect("argv");
    assert!(
        argv.starts_with("-T\n-a\n-x\n-o\nBatchMode=yes\n-v\n--\ndevbox\n"),
        "{argv}"
    );
    let far_pid = far_daemon
        .pid()
        .expect("the bridge started the remote daemon");

    // A typed call travels to the remote daemon and back.
    let topo = cli.ok(&["hosts", "call", "devbox", "tmux.topology"]);
    assert!(topo.contains("faraway"), "{topo}");
    let list: serde_json::Value =
        serde_json::from_str(&cli.ok(&["hosts", "list", "--json"])).expect("json");
    let host = &list["hosts"][0];
    assert_eq!(host["state"], "live", "{list}");
    assert_eq!(host["remote_pid"], far_pid, "{list}");

    // Streams are refused, not half-forwarded.
    let out = cli.on_tmux(&["hosts", "call", "devbox", "tmux.watch"]);
    assert!(!out.status.success());

    // Disconnecting closes SSH; the remote daemon and tmux keep running.
    let out = cli.ok(&["hosts", "disconnect", "devbox"]);
    assert!(out.contains("closed"), "{out}");
    assert!(platform::process_alive(far_pid));
    far.run_checked(&["has-session", "-t", "faraway"])
        .expect("remote tmux keeps running");

    // Reconnect, then lose the remote daemon: the host is marked failed,
    // with SSH's own diagnostic kept apart from the protocol.
    let out = cli.ok(&connect);
    assert!(out.contains("live"), "{out}");
    let _ = Command::new("kill")
        .args(["-9", &far_pid.to_string()])
        .status();
    let deadline = Instant::now() + Duration::from_secs(10);
    let host = loop {
        let list: serde_json::Value =
            serde_json::from_str(&cli.ok(&["hosts", "list", "--json"])).expect("json");
        if list["hosts"][0]["state"] == "failed" {
            break list["hosts"][0].clone();
        }
        assert!(Instant::now() < deadline, "never marked failed: {list}");
        std::thread::sleep(Duration::from_millis(100));
    };
    let detail = host["detail"].as_str().unwrap_or_default();
    assert!(
        detail.contains("ssh: stand-in ssh: connected to devbox"),
        "{detail}"
    );
    let out = cli.on_tmux(&["hosts", "call", "devbox", "tmux.topology"]);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("not connected"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// What `dream hosts list` says about a live host's encryption comes from
/// what ssh reports with `-v` as it connects, here from a stand-in that
/// prints OpenSSH's lines: a post-quantum key exchange, a classical one
/// with what to update, and "not known" when ssh reported none. None of the
/// debug output reaches the host's diagnostics.
#[test]
fn hosts_list_shows_the_key_exchange_and_cipher_ssh_negotiated() {
    let cli = Cli::new();
    let far = TmuxServer::start(100, 30, "/bin/sh").expect("remote tmux");
    let far_root = cli.root.join("far");
    let far_daemon = DaemonGuard(far_root.join("rt"));
    let kex = cli.root.join("kex");
    let ssh = cli.root.join("ssh");
    // With a `kex` file the stand-in negotiates that exchange, as a first
    // connection does; without one it says what a connection shared
    // through ControlMaster says, which negotiates nothing.
    std::fs::write(
        &ssh,
        format!(
            r#"#!/bin/sh
[ "$1" = -T ] || exit 90
verbose=
while [ "$1" != -- ]; do [ "$1" = -v ] && verbose=1; shift; done
[ -n "$verbose" ] || exit 92
echo "debug1: OpenSSH_10.0p2, LibreSSL 3.3.6" >&2
if [ -e '{kex}' ]; then
  echo "debug1: Authenticating to $2:22 as 'me'" >&2
  echo "debug1: kex: algorithm: $(cat '{kex}')" >&2
  echo "debug1: kex: host key algorithm: ssh-ed25519" >&2
  echo "debug1: kex: server->client cipher: chacha20-poly1305@openssh.com MAC: <implicit> compression: none" >&2
  echo "debug1: kex: client->server cipher: aes256-gcm@openssh.com MAC: <implicit> compression: none" >&2
  echo "Authenticated to $2 ([192.0.2.7]:22) using \"publickey\"." >&2
  echo "debug1: Sending command: $3" >&2
else
  echo "debug1: auto-mux: Trying existing master at '/tmp/cm'" >&2
  echo "debug1: mux_client_request_session: master session id: 2" >&2
fi
echo "stand-in ssh: connected to $2" >&2
export DREAMER_RUNTIME_DIR='{rt}' DREAMER_STATE_DIR='{st}'
export DREAMER_FORBID_DEFAULT_TMUX=1 DREAMER_DAEMON='{daemon}'
exec /bin/sh -c "$3"
"#,
            kex = kex.display(),
            rt = far_root.join("rt").display(),
            st = far_root.join("st").display(),
            daemon = Cli::daemon().display(),
        ),
    )
    .expect("stand-in ssh");
    std::fs::set_permissions(&ssh, std::os::unix::fs::PermissionsExt::from_mode(0o755))
        .expect("chmod");
    let program = tmux_program().display().to_string();
    let connect = [
        "hosts",
        "connect",
        "devbox",
        "devbox",
        "--dream",
        DREAM,
        "--remote-socket",
        far.socket(),
        "--remote-tmux",
        program.as_str(),
    ];
    // The host as JSON once `ready` holds for it (ssh's lines are read as
    // they arrive, beside the handshake), and the lines under its first
    // line in the text listing.
    let listed = |ready: &dyn Fn(&serde_json::Value) -> bool| {
        let mut host = serde_json::Value::Null;
        wait_until("the host is listed as expected", 10, || {
            host = host_json(&cli);
            ready(&host)
        });
        let text = cli.ok(&["hosts", "list"]);
        let rest: Vec<String> = text.lines().skip(1).map(str::to_owned).collect();
        (host, rest)
    };

    // A post-quantum exchange: named, and nothing to do.
    std::fs::write(&kex, "mlkem768x25519-sha256\n").expect("kex");
    let out = cli.ok(&connect);
    assert!(out.contains("devbox (devbox) live"), "{out}");
    let (host, lines) = listed(&|h| !h["kex"].is_null());
    assert_eq!(host["kex"], "mlkem768x25519-sha256", "{host}");
    assert_eq!(host["cipher"], "chacha20-poly1305@openssh.com", "{host}");
    assert_eq!(host["kex_post_quantum"], true, "{host}");
    assert_eq!(
        lines,
        [
            "  encryption: key exchange mlkem768x25519-sha256 (post-quantum), cipher chacha20-poly1305@openssh.com"
        ]
    );

    // A closed connection has no encryption to show.
    cli.ok(&["hosts", "disconnect", "devbox"]);
    let (host, lines) = listed(&|h| h["state"] == "closed");
    assert!(
        host["kex"].is_null() && host["kex_post_quantum"].is_null(),
        "{host}"
    );
    assert_eq!(lines, ["  disconnected"]);

    // A classical exchange: marked, with what to update.
    std::fs::write(&kex, "curve25519-sha256\n").expect("kex");
    cli.ok(&connect);
    let (host, lines) = listed(&|h| !h["kex"].is_null());
    assert_eq!(host["kex"], "curve25519-sha256", "{host}");
    assert_eq!(host["kex_post_quantum"], false, "{host}");
    assert_eq!(
        lines,
        [
            "  encryption: key exchange curve25519-sha256 (not post-quantum), cipher chacha20-poly1305@openssh.com",
            "  to get a post-quantum key exchange, update OpenSSH on the host: 9.0 and later negotiate one by default"
        ]
    );

    // Nothing reported: not known, and nothing of the earlier connection.
    cli.ok(&["hosts", "disconnect", "devbox"]);
    std::fs::remove_file(&kex).expect("kex");
    cli.ok(&connect);
    let (host, lines) = listed(&|h| h["state"] == "live");
    assert!(host["kex"].is_null(), "{host}");
    assert!(host["cipher"].is_null(), "{host}");
    assert!(host["kex_post_quantum"].is_null(), "{host}");
    assert_eq!(lines, ["  encryption: not known (ssh did not report it)"]);

    // Losing the host: SSH's own words are kept as before, and none of
    // what `-v` added is among them.
    let far_pid = far_daemon.pid().expect("the remote daemon");
    let _ = Command::new("kill")
        .args(["-9", &far_pid.to_string()])
        .status();
    let (host, _) = listed(&|h| h["state"] == "failed");
    let detail = host["detail"].as_str().unwrap_or_default();
    assert!(
        detail.ends_with("ssh: stand-in ssh: connected to devbox"),
        "{detail}"
    );
    assert!(!detail.contains("debug1"), "{detail}");
}

fn lines_in(path: &std::path::Path) -> usize {
    std::fs::read_to_string(path)
        .map(|s| s.lines().count())
        .unwrap_or(0)
}

fn host_json(cli: &Cli) -> serde_json::Value {
    let list: serde_json::Value =
        serde_json::from_str(&cli.ok(&["hosts", "list", "--json"])).expect("json");
    list["hosts"][0].clone()
}

fn wait_until(what: &str, secs: u64, mut ok: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while !ok() {
        assert!(Instant::now() < deadline, "timed out waiting until {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_profile_reconnects_with_backoff_but_never_retries_a_refused_login() {
    let cli = Cli::new();
    let far = TmuxServer::start(100, 30, "/bin/sh").expect("remote tmux");
    let far_root = cli.root.join("far");
    let far_daemon = DaemonGuard(far_root.join("rt"));
    let r = |name: &str| cli.root.join(name);
    // A stand-in ssh whose behaviour the test steers with marker files:
    // `deny` refuses the login, `down` makes the host unreachable. Every
    // attempt is counted, and the bridge's pid is recorded (the remote
    // command is exec'd, so it keeps this pid) to cut the link later.
    std::fs::write(
        r("ssh"),
        format!(
            r#"#!/bin/sh
echo attempt >> '{attempts}'
[ "$1" = -T ] || exit 90
while [ "$1" != -- ]; do shift; done
if [ -e '{deny}' ]; then echo "$2: Permission denied (publickey)." >&2; exit 255; fi
if [ -e '{down}' ]; then echo "ssh: connect to host $2 port 22: Connection refused" >&2; exit 255; fi
echo $$ > '{pid}'
export DREAMER_RUNTIME_DIR='{rt}' DREAMER_STATE_DIR='{st}'
export DREAMER_FORBID_DEFAULT_TMUX=1 DREAMER_DAEMON='{daemon}'
exec /bin/sh -c "exec $3"
"#,
            attempts = r("attempts").display(),
            deny = r("deny").display(),
            down = r("down").display(),
            pid = r("bridge-pid").display(),
            rt = far_root.join("rt").display(),
            st = far_root.join("st").display(),
            daemon = Cli::daemon().display(),
        ),
    )
    .expect("stand-in ssh");
    std::fs::set_permissions(
        r("ssh"),
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .expect("chmod");
    std::fs::create_dir_all(r("config")).expect("config dir");
    std::fs::write(
        r("config/hosts.yaml"),
        format!(
            "hosts:\n  - name: devbox\n    destination: devbox\n    dream: '{}'\n    \
             tmux: '{}'\n    tmux_socket: '{}'\n    tags: [lab]\n",
            DREAM,
            tmux_program().display(),
            far.socket()
        ),
    )
    .expect("hosts.yaml");
    let touch = |name: &str| std::fs::write(r(name), "").expect("marker");
    let kill_bridge = || {
        let pid = std::fs::read_to_string(r("bridge-pid")).expect("bridge pid");
        let _ = Command::new("kill").args(["-9", pid.trim()]).status();
    };

    cli.ok(&["ensure-running"]);
    let host = host_json(&cli);
    assert_eq!(host["name"], "devbox");
    assert_eq!(host["profile"], true);
    assert_eq!(host["auto_reconnect"], true);

    // A refused login is tried once and then left alone.
    touch("deny");
    let out = cli.on_tmux(&["hosts", "connect", "devbox"]);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("Permission denied"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(lines_in(&r("attempts")), 1, "a refused login was retried");
    let host = host_json(&cli);
    assert_eq!(host["failure"], "auth", "{host}");
    assert!(host["next_retry_unix_ms"].is_null(), "{host}");
    let text = cli.ok(&["hosts", "list"]);
    assert!(text.contains("not retried automatically"), "{text}");

    // Fixed: an explicit reconnect brings it up.
    std::fs::remove_file(r("deny")).expect("rm");
    let out = cli.ok(&["hosts", "reconnect", "devbox"]);
    assert!(out.contains("live"), "{out}");
    let far_pid = far_daemon.pid().expect("remote daemon");

    // The link drops while the host is unreachable: retries come with
    // growing delays (100, 200, 400 ms here, less up to a fifth of jitter).
    touch("down");
    let before = lines_in(&r("attempts"));
    let cut = Instant::now();
    kill_bridge();
    wait_until("three retries", 10, || {
        lines_in(&r("attempts")) >= before + 3
    });
    assert!(
        cut.elapsed() >= Duration::from_millis(560),
        "three retries within {:?}",
        cut.elapsed()
    );
    let host = host_json(&cli);
    assert_eq!(host["failure"], "transient", "{host}");
    assert!(host["attempts"].as_u64().unwrap_or(0) >= 3, "{host}");

    // Reachable again: the next retry reconnects to the same remote daemon,
    // which kept running.
    std::fs::remove_file(r("down")).expect("rm");
    wait_until("live again", 15, || host_json(&cli)["state"] == "live");
    assert_eq!(far_daemon.pid(), Some(far_pid));
    assert_eq!(host_json(&cli)["remote_pid"], far_pid);

    // An explicit disconnect during backoff stops the retries.
    touch("down");
    kill_bridge();
    wait_until("a retry is scheduled", 10, || {
        !host_json(&cli)["next_retry_unix_ms"].is_null()
    });
    let out = cli.ok(&["hosts", "disconnect", "devbox"]);
    assert!(out.contains("closed"), "{out}");
    // An attempt already under way when the disconnect came may still log
    // itself; count once that has settled.
    std::thread::sleep(Duration::from_millis(500));
    let count = lines_in(&r("attempts"));
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(lines_in(&r("attempts")), count, "retried after disconnect");
    assert_eq!(host_json(&cli)["state"], "closed");
}

#[test]
fn a_service_definition_is_written_valid_and_removed_exactly() {
    let root = PathBuf::from(format!("/tmp/drm-service-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let _scratch = support::Scratch(root.clone());
    let home = root.join("home");
    std::fs::create_dir_all(&home).expect("home");
    let dream = |args: &[&str]| {
        let out = Command::new(DREAM)
            .args(args)
            .env("HOME", &home)
            .env_remove("XDG_CONFIG_HOME")
            .env("DREAMER_DAEMON", Cli::daemon())
            .output()
            .expect("dream");
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.status.success(), "dream {args:?}: {text}");
        text
    };
    // Write only: no service manager is asked to load anything.
    let out = dream(&["service", "install", "--no-start", "-L", "work"]);
    let path = if cfg!(target_os = "macos") {
        home.join("Library/LaunchAgents/dev.dreamer.dreamerd.plist")
    } else {
        home.join(".config/systemd/user/dreamerd.service")
    };
    assert!(out.contains(&path.display().to_string()), "{out}");
    let text = std::fs::read_to_string(&path).expect("definition");
    assert!(text.contains("--tmux-socket"), "{text}");
    assert!(text.contains("work"), "{text}");
    if cfg!(target_os = "macos") {
        let lint = Command::new("plutil")
            .arg("-lint")
            .arg(&path)
            .output()
            .expect("plutil");
        assert!(
            lint.status.success(),
            "{}",
            String::from_utf8_lossy(&lint.stdout)
        );
    } else if let Ok(v) = Command::new("systemd-analyze")
        .args(["verify", "--man=no"])
        .arg(&path)
        .output()
    {
        let said = String::from_utf8_lossy(&v.stderr);
        // Only problems with this unit count; the host's own units may warn.
        assert!(
            !said.lines().any(|l| l.contains("dreamerd.service")),
            "systemd-analyze: {said}"
        );
    }
    let before: Vec<PathBuf> = walk(&home);
    dream(&["service", "uninstall", "--no-stop"]);
    assert!(!path.exists());
    let after: Vec<PathBuf> = walk(&home);
    let gone: Vec<&PathBuf> = before.iter().filter(|p| !after.contains(p)).collect();
    assert_eq!(gone, [&path], "uninstall removed exactly the definition");
}

/// Every file under `dir`.
fn walk(dir: &std::path::Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(walk(&p));
        } else {
            out.push(p);
        }
    }
    out
}

impl Cli {
    /// `dream <args>` with `input` on standard input.
    fn run_with_input(&self, args: &[&str], input: &str) -> Output {
        use std::io::Write as _;
        let mut c = Command::new(DREAM);
        c.args(args)
            .env("DREAMER_RUNTIME_DIR", self.root.join("rt"))
            .env("DREAMER_STATE_DIR", self.root.join("st"))
            .env("DREAMER_DATA_DIR", self.root.join("data"))
            .env("DREAMER_FORBID_DEFAULT_TMUX", "1")
            .env("DREAMER_DAEMON", Self::daemon())
            .env("DREAMER_SSH", self.root.join("ssh"))
            .env("DREAMER_CONFIG_DIR", self.root.join("config"))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        let mut child = c.spawn().expect("dream");
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(input.as_bytes())
            .expect("write");
        child.wait_with_output().expect("dream")
    }
}

#[test]
fn an_unknown_host_key_is_answered_by_the_user_in_a_visible_connection() {
    let cli = Cli::new();
    let far = TmuxServer::start(100, 30, "/bin/sh").expect("remote tmux");
    let far_root = cli.root.join("far");
    let _far_daemon = DaemonGuard(far_root.join("rt"));
    let r = |name: &str| cli.root.join(name);
    // The coordinator's ssh (-T, BatchMode) refuses an unknown host key, as
    // OpenSSH does. The visible one asks, and remembers a "yes".
    std::fs::write(
        r("ssh"),
        format!(
            r#"#!/bin/sh
if [ "$1" = -T ]; then
  while [ "$1" != -- ]; do shift; done
  if [ ! -e '{known}' ]; then echo "Host key verification failed." >&2; exit 255; fi
  export DREAMER_RUNTIME_DIR='{rt}' DREAMER_STATE_DIR='{st}'
  export DREAMER_FORBID_DEFAULT_TMUX=1 DREAMER_DAEMON='{daemon}'
  exec /bin/sh -c "exec $3"
fi
[ "$1" = -- ] && [ "$3" = true ] || exit 91
echo "The authenticity of host '$2' can't be established."
printf 'Are you sure you want to continue connecting (yes/no)? '
read answer
if [ "$answer" = yes ]; then touch '{known}'; exit 0; fi
echo "Host key verification failed." >&2
exit 255
"#,
            known = r("known_hosts").display(),
            rt = far_root.join("rt").display(),
            st = far_root.join("st").display(),
            daemon = Cli::daemon().display(),
        ),
    )
    .expect("stand-in ssh");
    std::fs::set_permissions(
        r("ssh"),
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .expect("chmod");
    std::fs::create_dir_all(r("config")).expect("config dir");
    std::fs::write(
        r("config/hosts.yaml"),
        format!(
            "hosts:\n  - name: devbox\n    destination: devbox\n    dream: '{}'\n    \
             tmux: '{}'\n    tmux_socket: '{}'\n",
            DREAM,
            tmux_program().display(),
            far.socket()
        ),
    )
    .expect("hosts.yaml");
    cli.ok(&["ensure-running"]);

    // The coordinator never prompts: the unknown key is a host_key failure,
    // not retried.
    let out = cli.on_tmux(&["hosts", "connect", "devbox"]);
    assert!(!out.status.success());
    let host = host_json(&cli);
    assert_eq!(host["failure"], "host_key", "{host}");
    assert!(host["next_retry_unix_ms"].is_null(), "{host}");

    // Declined in the visible connection: nothing changes, and SSH's own
    // message is shown.
    let out = cli.run_with_input(&["hosts", "verify", "devbox"], "no\n");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!out.status.success(), "{text}");
    assert!(
        text.contains("Are you sure you want to continue connecting"),
        "{text}"
    );
    assert!(text.contains("Host key verification failed."), "{text}");
    assert!(!r("known_hosts").exists());
    assert_eq!(host_json(&cli)["failure"], "host_key");

    // Accepted by the user: the coordinator connects.
    let out = cli.run_with_input(&["hosts", "verify", "devbox"], "yes\n");
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        out.status.success(),
        "{text}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(text.contains("devbox (devbox) live"), "{text}");
    assert_eq!(host_json(&cli)["state"], "live");
}

#[test]
fn a_server_is_installed_on_each_host_for_its_architecture_and_kept_on_a_bad_transfer() {
    let cli = Cli::new();
    let far = TmuxServer::start(100, 30, "/bin/sh").expect("remote tmux");
    let r = |name: &str| cli.root.join(name);
    let _guards: Vec<DaemonGuard> = ["x86box", "armbox"]
        .iter()
        .map(|d| DaemonGuard(r(&format!("{d}/rt"))))
        .collect();
    let version = env!("CARGO_PKG_VERSION");
    // Each "host": its own home, and a uname saying what it is.
    for (dest, arch) in [("x86box", "x86_64"), ("armbox", "aarch64")] {
        let bin = r(&format!("{dest}/fakebin"));
        std::fs::create_dir_all(&bin).expect("dirs");
        std::fs::create_dir_all(r(&format!("{dest}/home"))).expect("home");
        let uname = bin.join("uname");
        std::fs::write(
            &uname,
            format!("#!/bin/sh\ncase \"$1\" in -s) echo Linux;; -m) echo {arch};; esac\n"),
        )
        .expect("uname");
        std::fs::set_permissions(&uname, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .expect("chmod");
    }
    // ssh: the host's environment, then the command in a shell as sshd
    // does. With `corrupt`, the bytes sent are changed on the way.
    std::fs::write(
        r("ssh"),
        format!(
            r#"#!/bin/sh
while [ "$1" != -- ]; do shift; done
h='{root}'/"$2"
export HOME="$h/home" PATH="$h/fakebin:/usr/bin:/bin"
export DREAMER_RUNTIME_DIR="$h/rt" DREAMER_STATE_DIR="$h/st"
export DREAMER_FORBID_DEFAULT_TMUX=1 DREAMER_DAEMON='{daemon}'
if [ -e '{root}/corrupt' ]; then {{ cat; echo junk; }} | /bin/sh -c "$3"; exit $?; fi
exec /bin/sh -c "$3"
"#,
            root = cli.root.display(),
            daemon = Cli::daemon().display(),
        ),
    )
    .expect("stand-in ssh");
    std::fs::set_permissions(
        r("ssh"),
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .expect("chmod");
    // Server archives whose dream runs the real one, each marked with its
    // target.
    let artifacts = r("artifacts");
    for target in ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"] {
        let name = format!("dreamer-server-{version}-{target}");
        let stage = artifacts.join("stage").join(&name);
        std::fs::create_dir_all(stage.join("bin")).expect("stage");
        std::fs::write(
            stage.join("bin/dream"),
            format!("#!/bin/sh\nexec '{DREAM}' \"$@\"\n"),
        )
        .expect("dream");
        std::fs::set_permissions(
            stage.join("bin/dream"),
            std::os::unix::fs::PermissionsExt::from_mode(0o755),
        )
        .expect("chmod");
        std::fs::write(
            stage.join("VERSION"),
            format!("version {version} for {target}\n"),
        )
        .expect("VERSION");
        let tarball = artifacts.join(format!("{name}.tar.gz"));
        assert!(
            Command::new("tar")
                .arg("-C")
                .arg(artifacts.join("stage"))
                .arg("-czf")
                .arg(&tarball)
                .arg(&name)
                .status()
                .expect("tar")
                .success()
        );
        let sum = Command::new("shasum")
            .args(["-a", "256"])
            .arg(&tarball)
            .output()
            .or_else(|_| Command::new("sha256sum").arg(&tarball).output())
            .expect("sha256");
        let sum = String::from_utf8_lossy(&sum.stdout);
        let sum = sum.split_whitespace().next().expect("sum");
        std::fs::write(
            artifacts.join(format!("{name}.tar.gz.sha256")),
            format!("{sum}  {name}.tar.gz\n"),
        )
        .expect("sha file");
    }
    std::fs::create_dir_all(r("config")).expect("config dir");
    std::fs::write(
        r("config/hosts.yaml"),
        format!(
            "hosts:\n  - {{name: x86, destination: x86box, tmux: '{t}', tmux_socket: '{s}'}}\n  \
             - {{name: arm, destination: armbox, tmux: '{t}', tmux_socket: '{s}'}}\n",
            t = tmux_program().display(),
            s = far.socket()
        ),
    )
    .expect("hosts.yaml");
    cli.ok(&["ensure-running"]);
    let host = |name: &str| -> serde_json::Value {
        let list: serde_json::Value =
            serde_json::from_str(&cli.ok(&["hosts", "list", "--json"])).expect("json");
        list["hosts"]
            .as_array()
            .and_then(|a| a.iter().find(|h| h["name"] == name).cloned())
            .expect("host")
    };
    let artifacts_arg = artifacts.display().to_string();

    // Nothing installed and no dream on the host's PATH.
    assert!(!cli.on_tmux(&["hosts", "connect", "x86"]).status.success());
    assert_eq!(host("x86")["failure"], "not_installed", "{}", host("x86"));

    for (name, dest, target) in [
        ("x86", "x86box", "x86_64-unknown-linux-gnu"),
        ("arm", "armbox", "aarch64-unknown-linux-gnu"),
    ] {
        let out = cli.ok(&[
            "hosts",
            "install",
            name,
            "--artifacts",
            &artifacts_arg,
            "--yes",
        ]);
        assert!(out.contains("is Linux "), "{out}");
        assert!(out.contains(&format!("target {target}")), "{out}");
        assert!(out.contains("Check its SHA-256 on the host"), "{out}");
        assert!(out.contains(&format!("{name} ({dest}) live")), "{out}");
        let current = r(&format!("{dest}/home/.local/share/dreamer/current"));
        assert_eq!(
            std::fs::read_link(&current).expect("current is a symlink"),
            PathBuf::from(format!("versions/{version}"))
        );
        assert_eq!(
            std::fs::read_to_string(current.join("VERSION")).expect("VERSION"),
            format!("version {version} for {target}\n")
        );
        assert_eq!(host(name)["state"], "live");
    }

    // A transfer changed on the way is refused on the host; the installed
    // version stays.
    std::fs::write(r("corrupt"), "").expect("marker");
    let out = cli.on_tmux(&[
        "hosts",
        "install",
        "arm",
        "--artifacts",
        &artifacts_arg,
        "--yes",
    ]);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    assert!(said.contains("checksum mismatch"), "{said}");
    let current = r("armbox/home/.local/share/dreamer/current");
    assert_eq!(
        std::fs::read_to_string(current.join("VERSION")).expect("kept"),
        format!("version {version} for aarch64-unknown-linux-gnu\n")
    );
    let leftovers: Vec<_> = std::fs::read_dir(r("armbox/home/.local/share/dreamer"))
        .expect("dir")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with('.'))
        .collect();
    assert!(leftovers.is_empty(), "left behind: {leftovers:?}");
}

/// The pane `dream app run` reported, and its launch id.
fn launched(out: &str) -> (String, String) {
    let pane = out
        .split_whitespace()
        .find(|w| w.starts_with('%'))
        .expect("pane")
        .to_owned();
    let id = out
        .split("(launch ")
        .nth(1)
        .and_then(|r| r.split(')').next())
        .expect("launch id")
        .to_owned();
    (pane, id)
}

impl Cli {
    fn pane_text(&self, pane: &str) -> String {
        self.tmux
            .run_checked(&["capture-pane", "-p", "-J", "-t", pane])
            .unwrap_or_default()
    }

    fn wait_pane(&self, pane: &str, text: &str) -> String {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let shown = self.pane_text(pane);
            if shown.contains(text) {
                return shown;
            }
            assert!(
                Instant::now() < deadline,
                "pane {pane} never showed {text:?}:\n{shown}\nthe daemon's log:\n{}",
                self.daemon_log()
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

#[test]
fn a_pane_app_registers_for_a_narrow_grant_and_its_ticket_never_leaks() {
    let cli = Cli::new();
    // A probe app allowed only to read: its own pane is its scope.
    let out = cli.ok(&[
        "app",
        "run",
        "probe",
        "--method",
        "terminal.read",
        "--",
        DREAM,
        "app",
        "probe",
        "--other",
        "%0",
    ]);
    let (pane, _) = launched(&out);
    let shown = cli.wait_pane(&pane, "probe: done");
    let line = |prefix: &str| {
        shown
            .lines()
            .find(|l| l.starts_with(prefix))
            .unwrap_or_else(|| panic!("no {prefix:?} in:\n{shown}"))
            .to_owned()
    };
    assert!(
        line("probe: registered").contains(&format!("panes [{}]", &pane[1..])),
        "{shown}"
    );
    assert_eq!(line("probe: read own pane:"), "probe: read own pane: ok");
    assert!(
        line("probe: read other pane:").contains("pane %0 is outside"),
        "{shown}"
    );
    assert!(
        line("probe: shutdown:").contains("not in this connection's grant"),
        "{shown}"
    );
    assert!(
        line("probe: launch another app:").contains("only the user"),
        "{shown}"
    );
    assert!(
        line("probe: register again here:").contains("not in this connection's grant"),
        "{shown}"
    );
    assert!(
        line("probe: reuse ticket:").contains("already used"),
        "{shown}"
    );
    assert!(
        cli.run(&["status"]).status.success(),
        "the daemon is still running (the app could not stop it)"
    );

    // An expired ticket is refused.
    let out = cli.ok(&[
        "app",
        "run",
        "late",
        "--ttl-ms",
        "200",
        "--method",
        "terminal.read",
        "--",
        DREAM,
        "app",
        "probe",
        "--delay",
        "1500",
    ]);
    let (pane, _) = launched(&out);
    let shown = cli.wait_pane(&pane, "probe: register refused");
    assert!(shown.contains("expired"), "{shown}");

    // The right ticket from a process outside the pane is refused, and the
    // ticket appears nowhere it should not.
    let out = cli.ok(&[
        "app",
        "run",
        "idle",
        "--method",
        "terminal.read",
        "--",
        "sleep",
        "60",
    ]);
    let (pane, id) = launched(&out);
    let ticket_file = cli.root.join("rt/launch").join(&id);
    let ticket = std::fs::read_to_string(&ticket_file).expect("ticket file");
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&ticket_file)
            .expect("meta")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "the ticket file is owner-only");
    }
    let ps = Command::new("ps")
        .args(["-axww", "-o", "command"])
        .output()
        .expect("ps");
    assert!(
        !String::from_utf8_lossy(&ps.stdout).contains(&ticket),
        "ticket in argv"
    );
    assert!(!cli.pane_text(&pane).contains(&ticket), "ticket on screen");
    for args in [
        &["show-environment", "-g"][..],
        &["show-options", "-g"][..],
        &["show-environment", "-t", "main"][..],
        &["list-windows", "-a", "-F", "#{window_name} #{pane_title}"][..],
    ] {
        let shown = cli.tmux.run_checked(args).unwrap_or_default();
        assert!(!shown.contains(&ticket), "ticket in tmux {args:?}");
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let refused = rt.block_on(async {
        let c = client::Client::connect(&cli.root.join("rt/dreamerd.sock"), "outsider")
            .await
            .expect("connect");
        c.call(api::Request::AppsRegister(api::RegisterApp {
            launch_id: id.clone(),
            ticket: ticket.clone(),
            ..api::RegisterApp::default()
        }))
        .await
        .expect_err("not in the pane")
    });
    assert!(
        refused.to_string().contains("not running in pane"),
        "{refused}"
    );
    assert!(!ticket_file.exists(), "a refused ticket is used up too");
    let log = std::fs::read_to_string(cli.root.join("st/dreamerd.log")).unwrap_or_default();
    assert!(!log.contains(&ticket), "ticket in the daemon log");
}

/// An app launched for a narrow grant knows it from registering (a launch
/// grant need not list `grants.current`), so a `terminal` node outside it
/// is drawn as outside the app's grant, not left to the daemon's refusal.
#[test]
fn a_registered_apps_embed_outside_its_grant_is_marked() {
    let cli = Cli::new();
    let pkg = cli.root.join("embeds");
    std::fs::create_dir_all(&pkg).expect("package");
    std::fs::write(
        pkg.join("app.toml"),
        "schema_version = 2\nid = \"local.embeds\"\nversion = \"0.1.0\"\ntitle = \"Embeds\"\n\
         capabilities = [\"terminal.read\"]\nroot = \"main\"\n\n[nodes.main]\ntype = \"terminal\"\npane = 0\n",
    )
    .expect("manifest");
    let termapp = PathBuf::from(DREAM).with_file_name("dreamer-termapp");
    let manifest = pkg.join("app.toml").display().to_string();
    let out = cli.ok(&[
        "app",
        "run",
        "embeds",
        "--method",
        "terminal.read",
        "--",
        &termapp.display().to_string(),
        &manifest,
    ]);
    let (pane, _) = launched(&out);
    let shown = cli.wait_pane(&pane, "outside the app's grant");
    assert!(
        shown.contains("pane %0 is outside the app's grant"),
        "{shown}"
    );
}

#[test]
fn two_registered_apps_exchange_messages_with_stamped_senders() {
    let cli = Cli::new();
    // One app answers requests and prints what it receives.
    let out = cli.ok(&[
        "app",
        "run",
        "echo",
        "--method",
        "messages.*",
        "--",
        DREAM,
        "app",
        "probe",
        "--serve",
    ]);
    let (echo_pane, echo_launch) = launched(&out);
    let echo = format!("echo-{echo_launch}");
    cli.wait_pane(&echo_pane, &format!("probe: serving as {echo}"));
    // Another asks it, claiming to be the owner each time.
    let out = cli.ok(&[
        "app",
        "run",
        "asker",
        "--method",
        "messages.*",
        "--",
        DREAM,
        "app",
        "probe",
        "--ask",
        &echo,
    ]);
    let (ask_pane, ask_launch) = launched(&out);
    let asker = format!("asker-{ask_launch}");
    let shown = cli.wait_pane(&ask_pane, "probe: done");
    let line = |shown: &str, prefix: &str| {
        shown
            .lines()
            .find(|l| l.starts_with(prefix))
            .unwrap_or_else(|| panic!("no {prefix:?} in:\n{shown}"))
            .to_owned()
    };
    assert!(
        line(&shown, "probe: reserved topic:").contains("reserved topic"),
        "{shown}"
    );
    assert_eq!(
        line(&shown, "probe: topic delivered"),
        "probe: topic delivered 1"
    );
    assert_eq!(
        line(&shown, "probe: reply from"),
        format!("probe: reply from {echo}: echo:ping (depth 1)")
    );
    // The server saw the real sender; "owner" was only a claim.
    let served = cli.wait_pane(&echo_pane, "probe: request from");
    assert_eq!(
        line(&served, "probe: chat.hello from"),
        format!("probe: chat.hello from {asker} claimed owner: hello")
    );
    assert_eq!(
        line(&served, "probe: request from"),
        format!("probe: request from {asker} claimed owner: ping")
    );
    // Messages are never typed into a pane: nothing but the probe's own
    // lines carries the payloads.
    assert!(
        !served
            .lines()
            .any(|l| l.trim() == "ping" || l.trim() == "hello")
    );
}

#[test]
fn a_pane_app_over_json_rpc_is_held_to_its_grant() {
    let cli = Cli::new();
    // A shell script in the pane registers through `dream rpc` and then
    // tries to stop the daemon; it may only read.
    let script = format!(
        "t=$(cat \"$DREAMER_LAUNCH_TICKET\"); \
         {{ printf '{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"apps.register\",\"params\":{{\"launch_id\":\"%s\",\"ticket\":\"%s\"}}}}\\n' \"$DREAMER_LAUNCH_ID\" \"$t\"; \
         sleep 1; \
         printf '{{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"daemon.shutdown\"}}\\n'; \
         sleep 1; }} | {DREAM} rpc; echo rpc-done; sleep 60"
    );
    let out = cli.ok(&[
        "app",
        "run",
        "jsonapp",
        "--method",
        "terminal.read",
        "--",
        "/bin/sh",
        "-c",
        &script,
    ]);
    let (pane, _) = launched(&out);
    let shown = cli.wait_pane(&pane, "rpc-done");
    // Replies are one JSON object per line; a long one may wrap in the pane.
    let joined: String = shown.lines().map(str::trim_end).collect();
    let replies: Vec<serde_json::Value> =
        serde_json::Deserializer::from_str(&joined.replace("rpc-done", ""))
            .into_iter::<serde_json::Value>()
            .filter_map(Result::ok)
            .collect();
    let by_id = |id: u64| {
        replies
            .iter()
            .find(|r| r["id"] == serde_json::json!(id))
            .unwrap_or_else(|| panic!("no reply {id} in:\n{shown}"))
    };
    assert_eq!(by_id(1)["result"]["app_id"], "jsonapp", "{shown}");
    let refused = &by_id(2)["error"];
    assert_eq!(refused["code"], -32005, "{shown}");
    assert_eq!(
        refused["message"], "`daemon.shutdown` is not in this connection's grant",
        "the same refusal as a native client"
    );
    assert!(
        cli.run(&["status"]).status.success(),
        "the daemon still runs"
    );
}

impl Cli {
    fn write_extensions(&self, yaml: &str) {
        let dir = self.root.join("config");
        std::fs::create_dir_all(&dir).expect("config dir");
        std::fs::write(dir.join("extensions.yaml"), yaml).expect("extensions.yaml");
    }

    fn extensions(&self) -> serde_json::Value {
        let out = self.ok(&["extensions", "--json"]);
        serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out}"))
    }

    /// The extension named `name` once `want` holds for it.
    fn extension_until(
        &self,
        name: &str,
        within: Duration,
        mut want: impl FnMut(&serde_json::Value) -> bool,
    ) -> serde_json::Value {
        let deadline = Instant::now() + within;
        loop {
            let all = self.extensions();
            let x = all["extensions"]
                .as_array()
                .and_then(|a| a.iter().find(|x| x["name"] == name).cloned())
                .unwrap_or_else(|| panic!("no extension {name}: {all}"));
            if want(&x) {
                return x;
            }
            assert!(Instant::now() < deadline, "{name} never got there: {x}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn extension_log(&self, name: &str) -> String {
        std::fs::read_to_string(self.root.join(format!("st/extensions/{name}.log")))
            .unwrap_or_default()
    }
}

#[test]
fn a_crashing_extension_restarts_with_growing_delays_then_parks() {
    let cli = Cli::new();
    cli.write_extensions(&format!(
        "extensions:\n  - name: crashy\n    argv: [{DREAM}, extension-probe, --crash-after, '0']\n"
    ));
    cli.ok(&["ensure-running"]);
    // Watch each start; the gaps between them grow.
    let mut starts: Vec<u64> = Vec::new();
    let parked = cli.extension_until("crashy", Duration::from_secs(60), |x| {
        if let Some(t) = x["started_unix_ms"].as_u64()
            && starts.last() != Some(&t)
        {
            starts.push(t);
        }
        x["state"] == "failed"
    });
    assert_eq!(parked["failures"], 8, "{parked}");
    assert_eq!(parked["restarts"], 7, "{parked}");
    assert!(
        parked["last_error"]
            .as_str()
            .unwrap_or_default()
            .contains("exited"),
        "{parked}"
    );
    let gaps: Vec<u64> = starts.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(gaps.len() >= 5, "saw starts {starts:?}");
    assert!(gaps[gaps.len() - 1] > 2 * gaps[0], "delays grow: {gaps:?}");
    // Parked until asked; then it starts again.
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(cli.extensions()["extensions"][0]["state"], "failed");
    cli.ok(&["extensions", "restart", "crashy"]);
    let again = cli.extension_until("crashy", Duration::from_secs(10), |x| {
        x["restarts"].as_u64() > Some(7)
    });
    assert_ne!(again["state"], "failed", "{again}");
    assert!(
        cli.extension_log("crashy")
            .contains("probe: crashing after 0 pings")
    );
}

impl Cli {
    fn scripts(&self) -> serde_json::Value {
        let out = self.ok(&["scripts", "--json"]);
        serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out}"))
    }

    /// The script list once `want` holds for it.
    fn scripts_until(
        &self,
        what: &str,
        mut want: impl FnMut(&serde_json::Value) -> bool,
    ) -> serde_json::Value {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let all = self.scripts();
            if want(&all) {
                return all;
            }
            assert!(Instant::now() < deadline, "never: {what}: {all}");
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// A daemon that is stopping closes its socket before it lets go of its
/// lock. One asked for in that moment finds the lock held and gives way,
/// though nothing answers: `dream ensure-running` starts another, and has
/// a daemon as soon as the old one is gone, not a time-out with none.
#[test]
fn a_daemon_asked_for_while_the_last_one_is_still_stopping_starts() {
    use std::os::unix::fs::DirBuilderExt;
    let cli = Cli::new();
    // The lock as a stopping daemon holds it: taken, and no socket.
    let rt = cli.root.join("rt");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&rt)
        .expect("runtime dir");
    let lock = std::fs::File::create(rt.join("dreamerd.lock")).expect("lock file");
    lock.lock().expect("lock");
    let started = Instant::now();
    let asked = std::thread::scope(|s| {
        let asking = s.spawn(|| cli.on_tmux(&["ensure-running"]));
        // Long enough that the first daemon started has given way.
        std::thread::sleep(Duration::from_millis(1500));
        drop(lock);
        asking.join().expect("dream")
    });
    assert!(
        asked.status.success(),
        "no daemon {:?} after it was asked for, with the lock free after 1.5 s:\n{}",
        started.elapsed(),
        String::from_utf8_lossy(&asked.stderr)
    );
    assert!(cli.run(&["status"]).status.success());
    assert!(cli.run(&["shutdown"]).status.success());
}

/// The script named `name` in a `scripts.list` answer.
fn script<'a>(all: &'a serde_json::Value, name: &str) -> Option<&'a serde_json::Value> {
    all["scripts"]
        .as_array()?
        .iter()
        .find(|s| s["name"] == name)
}

/// A script declared in `startup.yaml` runs after a daemon start with no
/// command, follows its file and its entry, keeps its last-good version
/// when the file breaks, and stops when its entry goes. `dream scripts
/// save` declares one that was loaded by hand, without restarting it.
#[test]
fn declared_scripts_start_with_the_daemon_and_follow_startup_yaml() {
    let cli = Cli::new();
    let config = cli.root.join("config");
    std::fs::create_dir_all(config.join("scripts")).expect("config");
    let startup = config.join("startup.yaml");
    let hello = config.join("scripts/hello.luau");
    const HEAD: &str = "# What starts with the daemon.\nscripts:\n  # Says hello.\n  - name: hello\n    file: scripts/hello.luau\n    methods: [daemon.version]\n";
    std::fs::write(&startup, HEAD).expect("startup.yaml");
    std::fs::write(&hello, "local a = 1\n").expect("script");
    cli.ok(&["ensure-running"]);
    let running = |all: &serde_json::Value, revision: u64| {
        script(all, "hello").is_some_and(|s| {
            s["state"] == "running" && s["revision"] == revision && s["declared"] == true
        })
    };
    let all = cli.scripts_until("declared and running", |all| running(all, 1));
    assert_eq!(all["problems"], serde_json::json!([]), "{all}");
    assert!(cli.ok(&["scripts"]).contains("hello (declared) running"));

    // Its file changes: reloaded.
    std::fs::write(&hello, "local a = 22\n").expect("script");
    cli.scripts_until("reloaded", |all| running(all, 2));
    // A file that does not compile: the last-good version keeps running,
    // and both `dream scripts` and `dream config check` say why.
    std::fs::write(&hello, "local = = broken\n").expect("script");
    let all = cli.scripts_until("a problem", |all| {
        all["problems"].as_array().is_some_and(|p| !p.is_empty())
    });
    assert!(running(&all, 2), "{all}");
    assert!(
        all["problems"][0]
            .as_str()
            .unwrap_or_default()
            .contains("`hello`"),
        "{all}"
    );
    let out = cli.run(&["config", "check"]);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        !out.status.success() && text.contains("scripts/hello.luau does not compile"),
        "{text}"
    );
    std::fs::write(&hello, "local a = 3333\n").expect("script");
    let all = cli.scripts_until("fixed", |all| running(all, 3));
    assert_eq!(all["problems"], serde_json::json!([]), "{all}");
    assert!(cli.run(&["config", "check"]).status.success());

    // Its entry changes (a limit): a new instance, with it.
    std::fs::write(&startup, format!("{HEAD}    call_ms: 20\n")).expect("startup.yaml");
    let all = cli.scripts_until("a new instance", |all| {
        running(all, 1) && script(all, "hello").is_some_and(|s| s["call_ms"] == 20)
    });
    assert_eq!(all["problems"], serde_json::json!([]), "{all}");

    // Stopped by hand: until the next change, and it says so.
    let said = cli.ok(&["scripts", "stop", "hello"]);
    assert!(said.contains("startup.yaml declares it"), "{said}");
    assert!(script(&cli.scripts(), "hello").is_none());
    std::fs::write(&hello, "local a = 44444\n").expect("script");
    cli.scripts_until("started again by a change", |all| running(all, 1));

    // One loaded by hand is declared by `save`: its source and options
    // are written, the file's comments stay, and it is not restarted.
    let mine = cli.root.join("mine.luau");
    std::fs::write(&mine, "local mine = true\n").expect("script");
    cli.ok(&[
        "scripts",
        "load",
        "byhand",
        &mine.display().to_string(),
        "--method",
        "daemon.version",
        "--call-ms",
        "30",
    ]);
    assert_eq!(
        script(&cli.scripts(), "byhand").expect("loaded")["declared"],
        false
    );
    let out = cli.on_tmux(&["scripts", "save", "byhand"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(config.join("scripts/byhand.luau")).expect("saved"),
        "local mine = true\n"
    );
    let text = std::fs::read_to_string(&startup).expect("startup.yaml");
    assert!(text.starts_with(HEAD), "{text}");
    assert!(
        text.ends_with(
            "  - name: byhand\n    file: scripts/byhand.luau\n    methods: [daemon.version]\n    call_ms: 30\n"
        ),
        "{text}"
    );
    let all = cli.scripts_until("adopted", |all| {
        script(all, "byhand").is_some_and(|s| s["declared"] == true)
    });
    let adopted = script(&all, "byhand").expect("there");
    assert_eq!(
        (&adopted["revision"], &adopted["restarts"]),
        (&serde_json::json!(1), &serde_json::json!(0)),
        "{all}"
    );
    assert_eq!(all["problems"], serde_json::json!([]), "{all}");
    // Saving it twice is refused.
    assert!(!cli.on_tmux(&["scripts", "save", "byhand"]).status.success());

    // An entry that is gone: its script stops.
    std::fs::write(
        &startup,
        "scripts:\n  - name: byhand\n    file: scripts/byhand.luau\n    methods: [daemon.version]\n    call_ms: 30\n",
    )
    .expect("startup.yaml");
    cli.scripts_until("hello stopped with its entry", |all| {
        script(all, "hello").is_none() && script(all, "byhand").is_some()
    });

    // After a restart, with no command: what is declared runs.
    assert!(cli.run(&["shutdown"]).status.success());
    // The old daemon is gone before the next one is asked for.
    let deadline = Instant::now() + Duration::from_secs(20);
    while cli.run(&["status"]).status.success() {
        assert!(Instant::now() < deadline, "the daemon never stopped");
        std::thread::sleep(Duration::from_millis(50));
    }
    cli.ok(&["ensure-running"]);
    let all = cli.scripts_until("running after a restart", |all| {
        script(all, "byhand").is_some_and(|s| s["state"] == "running" && s["declared"] == true)
    });
    assert!(script(&all, "hello").is_none(), "{all}");

    // A file that does not parse changes nothing, and says so.
    std::fs::write(&startup, "scripts: 7\n").expect("startup.yaml");
    let all = cli.scripts_until("the bad file reported", |all| {
        all["problems"].as_array().is_some_and(|p| !p.is_empty())
    });
    assert!(script(&all, "byhand").is_some(), "{all}");
}

impl Cli {
    /// `dream <args> --json` once `want` holds for the answer.
    fn json_until(
        &self,
        args: &[&str],
        what: &str,
        mut want: impl FnMut(&serde_json::Value) -> bool,
    ) -> serde_json::Value {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let out = self.ok(args);
            let all: serde_json::Value =
                serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out}"));
            if want(&all) {
                return all;
            }
            assert!(Instant::now() < deadline, "never: {what}: {all}");
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// The entry named `name` in the list under `key`.
fn named<'a>(all: &'a serde_json::Value, key: &str, name: &str) -> Option<&'a serde_json::Value> {
    all[key].as_array()?.iter().find(|s| s["name"] == name)
}

/// A collector and a filter declared in `startup.yaml` exist and run
/// after a daemon start on a machine that never made them, follow their
/// definition files (a collector keeps its rows), and go with their
/// entries: the collector is stopped, the filter removed. `dream collect
/// save` and `dream filters save` declare ones made by hand.
#[test]
fn declared_collectors_and_filters_start_with_the_daemon_and_follow_startup_yaml() {
    const COLLECT: &[&str] = &["collect", "list", "--json"];
    const FILTERS: &[&str] = &["filters", "--json"];
    let cli = Cli::new();
    let config = cli.root.join("config");
    std::fs::create_dir_all(config.join("collectors")).expect("config");
    std::fs::create_dir_all(config.join("filters")).expect("config");
    let startup = config.join("startup.yaml");
    let errs = config.join("collectors/errs.yaml");
    let warn = config.join("filters/warn.yaml");
    const HEAD: &str = "# Rows and rules.\ncollectors:\n  - file: collectors/errs.yaml\nfilters:\n  - file: filters/warn.yaml\n";
    const WARN: &str = "name: warn\nevery_pane: true\npattern: WARN\nevent: true\ngrant:\n  methods: [taps.subscribe]\n  all_panes: true\n";
    std::fs::write(&startup, HEAD).expect("startup.yaml");
    std::fs::write(
        &errs,
        "name: errs\nfrom: { all: true }\nwhen: { line: 'ERR-\\d+' }\n",
    )
    .expect("definition");
    std::fs::write(&warn, WARN).expect("definition");
    cli.ok(&["ensure-running"]);

    // Both are there with no command, and say they are declared.
    let running = |all: &serde_json::Value, key: &str, name: &str| {
        named(all, key, name).is_some_and(|s| s["state"] == "running" && s["declared"] == true)
    };
    let all = cli.json_until(COLLECT, "the declared collector", |all| {
        running(all, "collectors", "errs")
            && named(all, "collectors", "errs")
                .is_some_and(|c| c["panes"].as_array().is_some_and(|p| !p.is_empty()))
    });
    assert_eq!(all["problems"], serde_json::json!([]), "{all}");
    let all = cli.json_until(FILTERS, "the declared filter", |all| {
        running(all, "filters", "warn")
    });
    assert_eq!(all["problems"], serde_json::json!([]), "{all}");
    assert!(cli.ok(&["filters"]).contains("(declared)"));
    assert!(
        cli.ok(&["collect", "list"])
            .contains("declared in startup.yaml")
    );
    assert!(cli.run(&["config", "check"]).status.success());

    // The collector collects.
    cli.tmux.type_line("%0", "echo ERR''-1").expect("typed");
    cli.json_until(COLLECT, "a row", |all| {
        named(all, "collectors", "errs").is_some_and(|c| c["rows"] == 1)
    });

    // Its definition changes: made anew, and the row is still there.
    std::fs::write(
        &errs,
        "name: errs\nfrom: { all: true }\nwhen: { line: 'ERR-\\d+' }\nkeep: { rows: 50 }\n",
    )
    .expect("definition");
    let all = cli.json_until(COLLECT, "the changed definition", |all| {
        named(all, "collectors", "errs").is_some_and(|c| c["spec"]["keep"]["rows"] == 50)
    });
    assert!(running(&all, "collectors", "errs"), "{all}");
    assert_eq!(named(&all, "collectors", "errs").expect("there")["rows"], 1);

    // A definition that is not one: what runs stays, and both the list
    // and `dream config check` say why.
    std::fs::write(
        &errs,
        "name: errs\nfrom: { all: true }\nwhen: { line: '(' }\n",
    )
    .expect("definition");
    let all = cli.json_until(COLLECT, "a problem", |all| {
        all["problems"].as_array().is_some_and(|p| !p.is_empty())
    });
    assert!(running(&all, "collectors", "errs"), "{all}");
    assert!(
        all["problems"][0]
            .as_str()
            .unwrap_or_default()
            .starts_with("collectors/errs.yaml: "),
        "{all}"
    );
    std::fs::write(&errs, "name: errs\nfrom: [1]\n").expect("definition");
    let out = cli.run(&["config", "check"]);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        !out.status.success() && text.contains("collectors: collectors/errs.yaml: "),
        "{text}"
    );
    std::fs::write(
        &errs,
        "name: errs\nfrom: { all: true }\nwhen: { line: 'ERR-\\d+' }\nkeep: { rows: 50 }\n",
    )
    .expect("definition");
    cli.json_until(COLLECT, "fixed", |all| {
        all["problems"] == serde_json::json!([])
    });

    // Stopped by hand: until the next change, and it says so.
    let said = cli.ok(&["collect", "stop", "errs"]);
    assert!(said.contains("startup.yaml declares it"), "{said}");
    std::fs::write(
        &errs,
        "name: errs\nfrom: { all: true }\nwhen: { line: 'ERR-\\d+' }\nkeep: { rows: 60 }\n",
    )
    .expect("definition");
    let all = cli.json_until(COLLECT, "started again by a change", |all| {
        running(all, "collectors", "errs")
    });
    assert_eq!(named(&all, "collectors", "errs").expect("there")["rows"], 1);

    // The filter's definition changes: replaced.
    std::fs::write(&warn, WARN.replace("pattern: WARN", "pattern: WARNING")).expect("definition");
    cli.json_until(FILTERS, "the changed filter", |all| {
        running(all, "filters", "warn")
            && named(all, "filters", "warn").is_some_and(|f| f["spec"]["pattern"] == "WARNING")
    });

    // A collector made by hand is declared by `save`: its definition is
    // written, the file's comment stays, and it is not made anew.
    cli.ok(&["collect", "create", "byhand", "--all", "--line", "BY-\\d+"]);
    let made = named(
        &cli.json_until(COLLECT, "made", |_| true),
        "collectors",
        "byhand",
    )
    .expect("made")
    .clone();
    assert_eq!(made["declared"], false);
    cli.ok(&["collect", "save", "byhand"]);
    let text = std::fs::read_to_string(config.join("collectors/byhand.yaml")).expect("saved");
    assert!(
        text.contains("name: byhand") && text.contains("BY-"),
        "{text}"
    );
    let listed = std::fs::read_to_string(&startup).expect("startup.yaml");
    assert_eq!(
        listed,
        "# Rows and rules.\ncollectors:\n  - file: collectors/errs.yaml\n  - file: collectors/byhand.yaml\nfilters:\n  - file: filters/warn.yaml\n"
    );
    let all = cli.json_until(COLLECT, "adopted", |all| {
        running(all, "collectors", "byhand")
    });
    assert_eq!(
        named(&all, "collectors", "byhand").expect("there")["created_unix_ms"],
        made["created_unix_ms"],
        "{all}"
    );
    assert_eq!(all["problems"], serde_json::json!([]), "{all}");
    assert!(!cli.on_tmux(&["collect", "save", "byhand"]).status.success());

    // The same for a filter installed by hand.
    let out = cli.run_with_input(
        &["rpc"],
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"filters.install\",\"params\":{\"name\":\"mine\",\"every_pane\":true,\"pattern\":\"MINE\",\"event\":true,\"grant\":{\"methods\":[\"taps.subscribe\"],\"all_panes\":true}}}\n",
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let all = cli.json_until(FILTERS, "installed by hand", |all| {
        named(all, "filters", "mine").is_some()
    });
    assert_eq!(
        named(&all, "filters", "mine").expect("there")["declared"],
        false
    );
    cli.ok(&["filters", "save", "mine"]);
    let text = std::fs::read_to_string(config.join("filters/mine.yaml")).expect("saved");
    assert_eq!(
        text,
        "name: mine\nevery_pane: true\npattern: MINE\nevent: true\ngrant:\n  methods:\n  - taps.subscribe\n  all_panes: true\n"
    );
    let all = cli.json_until(FILTERS, "adopted", |all| running(all, "filters", "mine"));
    assert_eq!(all["problems"], serde_json::json!([]), "{all}");

    // Entries that are gone: the collector is stopped and keeps its rows,
    // the filter is removed.
    std::fs::write(
        &startup,
        "collectors:\n  - file: collectors/byhand.yaml\nfilters:\n  - file: filters/mine.yaml\n",
    )
    .expect("startup.yaml");
    let all = cli.json_until(COLLECT, "errs stopped with its entry", |all| {
        named(all, "collectors", "errs").is_some_and(|c| c["state"] == "stopped")
    });
    let gone = named(&all, "collectors", "errs").expect("kept");
    assert_eq!(
        (&gone["rows"], &gone["declared"]),
        (&serde_json::json!(1), &serde_json::json!(false))
    );
    cli.json_until(FILTERS, "warn removed with its entry", |all| {
        named(all, "filters", "warn").is_none() && named(all, "filters", "mine").is_some()
    });

    // After a restart, with no command: what is declared runs, and what
    // was stopped stays stopped.
    assert!(cli.run(&["shutdown"]).status.success());
    let deadline = Instant::now() + Duration::from_secs(20);
    while cli.run(&["status"]).status.success() {
        assert!(Instant::now() < deadline, "the daemon never stopped");
        std::thread::sleep(Duration::from_millis(50));
    }
    cli.ok(&["ensure-running"]);
    let all = cli.json_until(COLLECT, "running after a restart", |all| {
        running(all, "collectors", "byhand")
    });
    assert_eq!(
        named(&all, "collectors", "errs").expect("kept")["state"],
        "stopped"
    );
    let all = cli.json_until(FILTERS, "installed after a restart", |all| {
        running(all, "filters", "mine")
    });
    assert!(named(&all, "filters", "warn").is_none(), "{all}");
}

/// The install script restarts a running server on the version it just
/// installed, calling `dream` by its full path: the directory it installs
/// commands into is not on `PATH` here. `DREAMER_NO_RESTART=1` leaves the
/// server as it is.
#[test]
fn the_install_script_restarts_the_server_with_its_bin_directory_off_the_path() {
    use std::os::unix::fs::{PermissionsExt as _, symlink};
    let cli = Cli::new();
    cli.ok(&["ensure-running"]);
    let pid = |cli: &Cli| {
        let out = cli.run(&["status"]);
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.split_whitespace()
            .skip_while(|w| *w != "pid")
            .nth(1)
            .unwrap_or_else(|| panic!("no pid in: {text}"))
            .to_owned()
    };
    let before = pid(&cli);

    // A release tarball in the shape the script installs, holding this
    // build's commands.
    let pkg = cli.root.join("pkg/dreamer-test");
    for d in [
        "bin",
        "share/dreamer/fonts",
        "share/applications",
        "share/systemd/user",
    ] {
        std::fs::create_dir_all(pkg.join(d)).expect("dir");
    }
    let built = PathBuf::from(DREAM);
    for b in ["dream", "dreamerd", "dreamer-termapp"] {
        symlink(built.with_file_name(b), pkg.join("bin").join(b)).expect("link");
    }
    let stub = pkg.join("bin/dreamer");
    std::fs::write(&stub, "#!/bin/sh\n").expect("stub");
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).expect("mode");
    std::fs::write(pkg.join("VERSION"), "9.9.9\n").expect("version");
    std::fs::write(pkg.join("share/dreamer/fonts/font.ttf"), "").expect("font");
    std::fs::write(
        pkg.join("share/applications/dev.dreamer.Dreamer.desktop"),
        "[Desktop Entry]\nExec=dreamer\n",
    )
    .expect("desktop");
    std::fs::write(
        pkg.join("share/systemd/user/dreamerd.service"),
        "[Service]\nExecStart=dreamerd\n",
    )
    .expect("unit");
    let tarball = cli.root.join("dreamer.tar.gz");
    let packed = Command::new("tar")
        .arg("-czf")
        .arg(&tarball)
        .arg("-C")
        .arg(cli.root.join("pkg"))
        .arg("dreamer-test")
        .status()
        .expect("tar");
    assert!(packed.success());

    // The script takes the Linux path here too: on a Mac it would want a
    // signed app, so `uname -s` is answered for it.
    let tools = cli.root.join("tools");
    std::fs::create_dir_all(&tools).expect("tools");
    if cfg!(target_os = "macos") {
        let uname = tools.join("uname");
        std::fs::write(
            &uname,
            "#!/bin/sh\nif [ \"$1\" = -s ]; then echo Linux; else exec /usr/bin/uname \"$@\"; fi\n",
        )
        .expect("uname");
        std::fs::set_permissions(&uname, std::fs::Permissions::from_mode(0o755)).expect("mode");
    }
    let prefix = cli.root.join("prefix");
    let releases = cli.root.join("releases");
    let run = |no_restart: bool, more: &[&str]| {
        let mut c = Command::new("sh");
        c.arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../packaging/install.sh"
        ));
        // `--version` downloads the release (from this test's own
        // directory); otherwise the tarball is installed as a file.
        if !more.contains(&"--version") {
            c.arg("--from").arg(&tarball);
        }
        c.env_clear()
            .env(
                "DREAMER_RELEASES_URL",
                format!("file://{}", releases.display()),
            )
            .env(
                "DREAMER_WEB_URL",
                format!("file://{}/no-dreamer-web.tar.gz", cli.root.display()),
            );
        c.arg("--prefix")
            .arg(&prefix)
            .args(more)
            .env("HOME", cli.root.join("home"))
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", tools.display()),
            )
            .env("DREAMER_RUNTIME_DIR", cli.root.join("rt"))
            .env("DREAMER_STATE_DIR", cli.root.join("st"))
            .env("DREAMER_DATA_DIR", cli.root.join("data"))
            .env("DREAMER_CONFIG_DIR", cli.root.join("config"))
            .env("DREAMER_FORBID_DEFAULT_TMUX", "1");
        if no_restart {
            c.env("DREAMER_NO_RESTART", "1");
        }
        let out = c.output().expect("install.sh");
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        (out.status.success(), text)
    };
    let install = |no_restart: bool| {
        let (ok, text) = run(no_restart, &[]);
        assert!(ok, "{text}");
        // Dreamer Web is not installed here, and an install from a file
        // downloads nothing it was not asked for.
        assert!(!text.contains("Dreamer Web"), "{text}");
        text
    };

    let said = install(true);
    assert!(!said.contains("restarted"), "{said}");
    assert_eq!(pid(&cli), before, "left running when asked");
    // No agent has its directory here, so no skill is written and no
    // agent's directory is made.
    let home = cli.root.join("home");
    assert!(!said.contains("skills"), "{said}");
    for d in [".claude", ".codex", ".config/opencode"] {
        assert!(!home.join(d).exists(), "{d} was made");
    }

    // The skills are written for the agent that is here, and only for it;
    // the next install brings a changed one up to date, and --no-skills
    // leaves it as it is.
    std::fs::create_dir_all(home.join(".claude")).expect("claude");
    let said = install(true);
    assert!(said.contains("skills for your agents (claude;"), "{said}");
    let skill = home.join(".claude/skills/dreamer-apps/SKILL.md");
    let shipped = std::fs::read_to_string(&skill).expect("skill");
    assert!(
        shipped.starts_with("---\nname: dreamer-apps\n"),
        "{shipped}"
    );
    assert!(!home.join(".codex").exists(), "codex was made");
    std::fs::write(&skill, "old\n").expect("write");
    let (ok, said) = run(true, &["--no-skills"]);
    assert!(ok && !said.contains("skills"), "{said}");
    assert_eq!(std::fs::read_to_string(&skill).expect("skill"), "old\n");
    let said = install(true);
    assert!(said.contains("up to date: 0 new, 1 changed"), "{said}");
    assert_eq!(std::fs::read_to_string(&skill).expect("skill"), shipped);
    // Nothing to do the next time, and it says so.
    let said = install(true);
    assert!(
        said.contains("skills for your agents (claude) are this version's already"),
        "{said}"
    );

    // Rust's WebAssembly target is added where rustup is and the target
    // is not there yet, and never with --no-rust-target; no rustup was on
    // the path until now, and nothing was said of it. (A stand-in rustup:
    // it records what it was asked and lists what it "added".)
    assert!(!said.contains("wasm32"), "{said}");
    let rustup = tools.join("rustup");
    let asked = cli.root.join("rustup-asked");
    std::fs::write(
        &rustup,
        format!(
            "#!/bin/sh\necho \"$*\" >> '{asked}'\n\
             if [ \"$*\" = 'target list --installed' ]; then echo aarch64-apple-darwin; \
             grep -qx 'target add wasm32-unknown-unknown' '{asked}' && echo wasm32-unknown-unknown; fi\n\
             exit 0\n",
            asked = asked.display()
        ),
    )
    .expect("rustup");
    std::fs::set_permissions(&rustup, std::fs::Permissions::from_mode(0o755)).expect("mode");
    let (ok, said) = run(true, &["--no-rust-target"]);
    assert!(ok && !said.contains("wasm32") && !asked.exists(), "{said}");
    let said = install(true);
    assert!(
        said.contains("added Rust's wasm32-unknown-unknown target"),
        "{said}"
    );
    let said = install(true);
    assert!(!said.contains("wasm32"), "added twice: {said}");
    let asked_text = std::fs::read_to_string(&asked).expect("asked");
    assert_eq!(
        asked_text
            .matches("target add wasm32-unknown-unknown")
            .count(),
        1,
        "{asked_text}"
    );
    std::fs::remove_file(&rustup).expect("remove");

    // A tmux older than the one Dreamer requires is said, at the
    // end, with its version; the install goes through.
    let old_tmux = tools.join("tmux");
    std::fs::write(&old_tmux, "#!/bin/sh\necho 'tmux 3.2a'\n").expect("tmux");
    std::fs::set_permissions(&old_tmux, std::fs::Permissions::from_mode(0o755)).expect("mode");
    let said = install(true);
    assert!(
        said.contains("is tmux 3.2. Dreamer requires tmux 3.8 or later"),
        "{said}"
    );
    std::fs::remove_file(&old_tmux).expect("remove");

    let said = install(false);
    assert!(
        said.contains("restarted Dreamer's server; your tmux sessions keep running"),
        "{said}"
    );
    assert!(
        said.contains(&format!("add {}/bin to your PATH", prefix.display())),
        "{said}"
    );
    let after = pid(&cli);
    assert_ne!(after, before, "a new server serves");
    assert!(prefix.join("bin/dream").exists());

    // Asked for Dreamer Web from something that is not one: Dreamer is
    // installed all the same, and the script says what failed and fails.
    let empty = cli.root.join("not-dreamer-web");
    std::fs::create_dir_all(&empty).expect("dir");
    let (ok, said) = run(true, &["--web-from", &empty.display().to_string()]);
    assert!(!ok, "{said}");
    for want in [
        "adding Dreamer Web",
        "Dreamer is installed, but Dreamer Web could not be added",
        "web install",
        "installed 9.9.9",
    ] {
        assert!(said.contains(want), "no {want:?} in:\n{said}");
    }
    // Told to leave it alone, it does.
    let (ok, said) = run(true, &["--no-web"]);
    assert!(ok && !said.contains("Dreamer Web"), "{said}");

    // A downloaded release adds Dreamer Web without being asked where
    // there is one (not on ARM64 Linux). Here it cannot be fetched: that
    // is said, and Dreamer is installed all the same.
    if std::path::Path::new("/usr/bin/curl").exists() {
        let arch = std::env::consts::ARCH;
        let name = format!("dreamer-{arch}-unknown-linux-gnu.tar.gz");
        let dir = releases.join("download/v9.9.9");
        std::fs::create_dir_all(&dir).expect("release dir");
        std::fs::copy(&tarball, dir.join(&name)).expect("copy");
        let summed = Command::new("sh")
            .arg("-c")
            .arg(format!(
                "cd '{}' && (sha256sum {name} 2>/dev/null || shasum -a 256 {name}) > {name}.sha256",
                dir.display()
            ))
            .status()
            .expect("sha256");
        assert!(summed.success());
        let (ok, said) = run(true, &["--version", "9.9.9"]);
        assert!(ok, "{said}");
        assert!(said.contains("installed 9.9.9"), "{said}");
        if arch == "x86_64" {
            for want in [
                "adding Dreamer Web (Chromium, for web panes; --no-web leaves it out)",
                "Dreamer is installed; Dreamer Web could not be added",
            ] {
                assert!(said.contains(want), "no {want:?} in:\n{said}");
            }
        } else {
            assert!(!said.contains("Dreamer Web"), "{said}");
        }
        let (ok, said) = run(true, &["--version", "9.9.9", "--no-web"]);
        assert!(ok && !said.contains("Dreamer Web"), "{said}");
    }
    assert!(cli.run(&["shutdown"]).status.success());
}

/// An extension's command comes from this machine's
/// `local/extensions.yaml` when it gives one, and `${env:VAR}` expands in
/// the versioned file; `dream extensions` shows what runs, and `dream
/// config check` says pane numbers do not belong in the versioned file.
#[test]
fn an_extension_runs_as_this_machine_says_and_the_check_names_pane_numbers() {
    let cli = Cli::new();
    let config = cli.root.join("config");
    std::fs::create_dir_all(config.join("local")).expect("config");
    std::os::unix::fs::symlink(DREAM, config.join("probe")).expect("link");
    // The versioned file: one command through a variable, one that is not
    // on this machine at all, and one this machine turns off.
    cli.write_extensions(
        "extensions:\n  - name: by-env\n    argv: ['${env:DREAMER_CONFIG_DIR}/probe', extension-probe]\n    cwd: '${env:DREAMER_CONFIG_DIR}'\n    grant: { methods: [daemon.version], panes: [7] }\n  - name: by-overlay\n    argv: [a-program-that-is-not-here, extension-probe]\n  - name: off-here\n    argv: [a-program-that-is-not-here]\n",
    );
    std::fs::write(
        config.join("local/extensions.yaml"),
        format!(
            "extensions:\n  - name: by-overlay\n    argv: [{DREAM}, extension-probe]\n    panes: [3]\n  - name: off-here\n    enabled: false\n"
        ),
    )
    .expect("overlay");
    cli.ok(&["ensure-running"]);
    let running = |x: &serde_json::Value| x["state"] == "running";
    let a = cli.extension_until("by-env", Duration::from_secs(20), running);
    let probe = config.join("probe").display().to_string();
    assert_eq!(
        a["argv"],
        serde_json::json!([probe, "extension-probe"]),
        "{a}"
    );
    assert_eq!(a["cwd"], config.display().to_string(), "{a}");
    let b = cli.extension_until("by-overlay", Duration::from_secs(20), running);
    assert_eq!(
        b["argv"],
        serde_json::json!([DREAM, "extension-probe"]),
        "{b}"
    );
    assert_eq!(b["grant"]["panes"], serde_json::json!([3]), "{b}");
    let off = cli.extension_until("off-here", Duration::from_secs(5), |_| true);
    assert_eq!(off["state"], "disabled", "{off}");
    let listed = cli.ok(&["extensions"]);
    assert!(
        listed.contains(&format!("runs: {DREAM} extension-probe")),
        "{listed}"
    );

    // The check: fine, with the note about pane numbers and its fix.
    let out = cli.run(&["config", "check"]);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "{text}");
    assert!(
        text.contains("`by-env`: grant.panes") && text.contains("local/extensions.yaml"),
        "{text}"
    );
    // An overlay for an extension that does not exist is an error.
    std::fs::write(
        config.join("local/extensions.yaml"),
        "extensions:\n  - name: nobody\n    enabled: false\n",
    )
    .expect("overlay");
    let out = cli.run(&["config", "check"]);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(!out.status.success() && text.contains("`nobody`"), "{text}");
}

#[test]
fn a_stalled_extension_is_restarted_and_terminals_keep_flowing() {
    let cli = Cli::new();
    cli.write_extensions(&format!(
        "extensions:\n  - name: stally\n    argv: [{DREAM}, extension-probe, --stall-after, '1']\n"
    ));
    cli.ok(&["ensure-running"]);
    cli.extension_until("stally", Duration::from_secs(10), |x| {
        x["state"] == "running"
    });
    // While it stalls, terminal calls answer promptly.
    for _ in 0..5 {
        let t = Instant::now();
        cli.ok(&["read", "%0"]);
        cli.ok(&["ls"]);
        assert!(
            t.elapsed() < Duration::from_secs(2),
            "terminal calls took {:?}",
            t.elapsed()
        );
        std::thread::sleep(Duration::from_millis(150));
    }
    let x = cli.extension_until("stally", Duration::from_secs(10), |x| {
        x["restarts"].as_u64() >= Some(1)
    });
    assert!(
        x["last_error"]
            .as_str()
            .unwrap_or_default()
            .contains("stalled"),
        "{x}"
    );
    assert!(
        cli.extension_log("stally")
            .contains("probe: stalling after 1 pings")
    );
}

#[test]
fn an_extension_is_held_to_its_grant_and_messages_as_itself() {
    let cli = Cli::new();
    cli.write_extensions(&format!(
        "extensions:\n  - name: nosy\n    argv: [{DREAM}, extension-probe, --try, daemon.shutdown, --try, grants.current, --publish, chat.ext]\n    grant:\n      methods: [grants.current, messages.*]\n"
    ));
    cli.ok(&["ensure-running"]);
    cli.extension_until("nosy", Duration::from_secs(10), |x| x["state"] == "running");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let envelope = rt.block_on(async {
        let mut c = client::Client::connect(&cli.root.join("rt/dreamerd.sock"), "test")
            .await
            .expect("connect");
        let mut pushed = c.pushed().expect("pushed");
        c.call(api::Request::MessagesSubscribe(api::MessageSubscribe {
            topics: vec!["chat.*".into()],
        }))
        .await
        .expect("subscribe");
        // Start it again so it publishes while we listen.
        c.call(api::Request::ExtensionsRestart(api::ExtensionRef {
            name: "nosy".into(),
        }))
        .await
        .expect("restart");
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            match tokio::time::timeout_at(deadline, pushed.recv()).await {
                Ok(Some(client::Pushed::Event { topic, payload, .. }))
                    if topic == "messages.deliver" =>
                {
                    let d = <api::MessageDelivery as prost::Message>::decode(payload.as_slice())
                        .expect("delivery");
                    break d.envelope.expect("envelope");
                }
                Ok(Some(_)) => {}
                other => panic!("no message from the extension: {other:?}"),
            }
        }
    });
    let sender = envelope.sender.expect("stamped");
    assert_eq!(sender.instance, "extension:nosy");
    assert!(!sender.owner, "an extension is not the user");
    assert_eq!(envelope.claimed_sender.as_deref(), Some("owner"));
    let log = cli.extension_log("nosy");
    let reply = |id: &str| {
        log.lines()
            .filter_map(|l| l.strip_prefix("probe: reply "))
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .find(|v| v["id"] == id)
            .unwrap_or_else(|| panic!("no reply {id} in:\n{log}"))
    };
    assert_eq!(reply("try-0")["error"]["code"], -32005, "{log}");
    assert_eq!(reply("try-1")["result"]["owner"], false, "{log}");
    assert!(
        cli.run(&["status"]).status.success(),
        "the daemon still runs"
    );
    // Stopping the daemon asks the extension to stop, and it is gone.
    let pid = cli.extensions()["extensions"][0]["pid"]
        .as_u64()
        .expect("running pid") as u32;
    assert!(cli.run(&["shutdown"]).status.success(), "shutdown");
    let deadline = Instant::now() + Duration::from_secs(10);
    while platform::process_alive(pid) {
        assert!(
            Instant::now() < deadline,
            "extension {pid} outlived the daemon"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(cli.extension_log("nosy").contains("probe: shutdown"));
}

#[test]
fn a_query_reaches_a_connected_host() {
    let cli = Cli::new();
    let far = TmuxServer::start(100, 30, "/bin/sh").expect("remote tmux");
    let far_root = cli.root.join("far");
    let _far_daemon = DaemonGuard(far_root.join("rt"));
    let r = |name: &str| cli.root.join(name);
    std::fs::write(
        r("ssh"),
        format!(
            r#"#!/bin/sh
[ "$1" = -T ] || exit 90
while [ "$1" != -- ]; do shift; done
export DREAMER_RUNTIME_DIR='{rt}' DREAMER_STATE_DIR='{st}'
export DREAMER_FORBID_DEFAULT_TMUX=1 DREAMER_DAEMON='{daemon}'
exec /bin/sh -c "exec $3"
"#,
            rt = far_root.join("rt").display(),
            st = far_root.join("st").display(),
            daemon = Cli::daemon().display(),
        ),
    )
    .expect("stand-in ssh");
    std::fs::set_permissions(
        r("ssh"),
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .expect("chmod");
    std::fs::create_dir_all(r("config")).expect("config dir");
    std::fs::write(
        r("config/hosts.yaml"),
        format!(
            "hosts:\n  - name: devbox\n    destination: devbox\n    dream: '{}'\n    tmux: '{}'\n    tmux_socket: '{}'\n",
            DREAM,
            tmux_program().display(),
            far.socket()
        ),
    )
    .expect("hosts.yaml");
    far.type_line("main", "echo far-''marker")
        .expect("far output");
    cli.ok(&["ensure-running"]);
    cli.ok(&["hosts", "connect", "devbox"]);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let c = client::Client::connect(&cli.root.join("rt/dreamerd.sock"), "test")
            .await
            .expect("connect");
        for hosts in [vec!["devbox".to_owned()], vec!["*".to_owned()]] {
            let deadline = Instant::now() + Duration::from_secs(15);
            let r = loop {
                let q = api::TerminalQuery {
                    pattern: "^far-marker$".into(),
                    hosts: hosts.clone(),
                    ..api::TerminalQuery::default()
                };
                let Ok(api::Response::TerminalQuery(r)) =
                    c.call(api::Request::TerminalQuery(q)).await
                else {
                    panic!("query")
                };
                // The local pane's mirror may still be starting: wait for
                // both hosts' panes, not just the first match.
                if !r.matches.is_empty() && r.panes_searched >= 2 {
                    break r;
                }
                assert!(
                    Instant::now() < deadline,
                    "never searched local and remote panes: {r:?}"
                );
                tokio::time::sleep(Duration::from_millis(200)).await;
            };
            assert_eq!(r.matches.len(), 1, "{r:?}");
            assert_eq!(r.matches[0].host.as_deref(), Some("devbox"), "{r:?}");
            assert_eq!(r.matches[0].text, "far-marker");
            assert!(r.panes_searched >= 2, "local and remote panes: {r:?}");
        }
        // An unknown host is a note, not a failure.
        let q = api::TerminalQuery {
            pattern: "x".into(),
            hosts: vec!["nowhere".into()],
            ..api::TerminalQuery::default()
        };
        let Ok(api::Response::TerminalQuery(r)) = c.call(api::Request::TerminalQuery(q)).await
        else {
            panic!("query")
        };
        assert!(
            r.notes.iter().any(|n| n.starts_with("host nowhere")),
            "{r:?}"
        );
    });
}

fn job_json(cli: &Cli, id: &str) -> serde_json::Value {
    let out = cli.ok(&["jobs", "--json"]);
    let all: serde_json::Value = serde_json::from_str(&out).expect("json");
    all["jobs"]
        .as_array()
        .and_then(|a| a.iter().find(|j| j["id"] == id).cloned())
        .unwrap_or_else(|| panic!("no job {id}: {out}"))
}

#[test]
fn a_job_outlives_the_daemon_and_records_its_exit_and_artifacts() {
    let cli = Cli::new();
    cli.ok(&["ensure-running"]);
    let script = "echo started; echo data > \"$DREAMER_JOB_ARTIFACTS/out.txt\"; \
                  mkdir -p \"$DREAMER_JOB_ARTIFACTS/sub\"; echo y > \"$DREAMER_JOB_ARTIFACTS/sub/y\"; \
                  sleep 2; exit 3";
    let out = cli.ok(&[
        "jobs", "start", "--name", "build", "--", "/bin/sh", "-c", script,
    ]);
    assert!(out.contains("running"), "{out}");
    let id = out.split_whitespace().next().expect("id").to_owned();
    let pane = job_json(&cli, &id)["pane"].as_u64().expect("pane");
    // The daemon stops; the job, in its tmux window, does not.
    assert!(cli.run(&["shutdown"]).status.success());
    let panes = cli
        .tmux
        .run_checked(&["list-panes", "-a", "-F", "#{pane_id} #{window_name}"])
        .expect("panes");
    assert!(panes.contains(&format!("%{pane} build")), "{panes}");
    std::thread::sleep(Duration::from_secs(3));
    // A new daemon knows it, finished, with its status and its files.
    cli.ok(&["ensure-running"]);
    let j = job_json(&cli, &id);
    assert_eq!(
        (j["state"].as_str(), j["exit_code"].as_i64()),
        (Some("failed"), Some(3)),
        "{j}"
    );
    let out = cli.ok(&["jobs", "artifacts", &id]);
    assert!(
        out.contains("out.txt (5 bytes)") && out.contains("sub/y (2 bytes)"),
        "{out}"
    );
    // Its output is still in its pane (tmux keeps it in the pane's history
    // once the program is gone).
    let shown = cli
        .tmux
        .run_checked(&["capture-pane", "-p", "-S", "-", "-t", &format!("%{pane}")])
        .expect("capture");
    assert!(
        shown.contains("started") && shown.contains("[job exited with 3]"),
        "{shown}"
    );
}

#[test]
fn a_cancelled_job_ends_by_signal_and_says_so() {
    let cli = Cli::new();
    cli.ok(&["ensure-running"]);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let mut c = rt
        .block_on(client::Client::connect(
            &cli.root.join("rt/dreamerd.sock"),
            "test",
        ))
        .expect("connect");
    let mut rx = c.pushed().expect("pushed");
    rt.block_on(c.call(api::Request::EventsSubscribe(api::EventSubscribe {
        kinds: vec!["jobs".into()],
        ..api::EventSubscribe::default()
    })))
    .expect("events");
    let out = cli.ok(&["jobs", "start", "--", "sleep", "100"]);
    let id = out.split_whitespace().next().expect("id").to_owned();
    wait_until("the job's program runs", 10, || {
        job_json(&cli, &id)["pid"].is_u64()
    });
    let out = cli.ok(&["jobs", "cancel", &id]);
    assert!(out.contains(&id), "{out}");
    wait_until("the job ends", 10, || {
        job_json(&cli, &id)["state"] == "killed"
    });
    let j = job_json(&cli, &id);
    assert_eq!(
        (j["signal"].as_i64(), j["cancelled"].as_bool()),
        (Some(15), Some(true)),
        "{j}"
    );
    // Its start and end were events.
    let states = rt.block_on(async {
        let mut states = Vec::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while !states.iter().any(|s: &String| s == "killed") {
            match tokio::time::timeout_at(deadline, rx.recv()).await {
                Ok(Some(client::Pushed::Event { topic, payload, .. }))
                    if topic == "events.batch" =>
                {
                    let b = <api::EventBatch as prost::Message>::decode(payload.as_slice())
                        .expect("batch");
                    states.extend(
                        b.events
                            .into_iter()
                            .filter(|e| e.subject.as_deref() == Some(id.as_str()))
                            .filter_map(|e| e.state),
                    );
                }
                Ok(Some(_)) => {}
                other => panic!("no job events: {other:?} after {states:?}"),
            }
        }
        states
    });
    assert_eq!(states, ["running", "killed"]);
}

#[test]
fn agent_runs_are_listed_here_and_on_a_host_without_their_helpers() {
    let cli = Cli::new();
    let far = TmuxServer::start(100, 30, "/bin/sh").expect("remote tmux");
    let far_root = cli.root.join("far");
    let _far_daemon = DaemonGuard(far_root.join("rt"));
    let r = |name: &str| cli.root.join(name);
    std::fs::write(
        r("ssh"),
        format!(
            r#"#!/bin/sh
[ "$1" = -T ] || exit 90
while [ "$1" != -- ]; do shift; done
export DREAMER_RUNTIME_DIR='{rt}' DREAMER_STATE_DIR='{st}'
export DREAMER_FORBID_DEFAULT_TMUX=1 DREAMER_DAEMON='{daemon}'
exec /bin/sh -c "exec $3"
"#,
            rt = far_root.join("rt").display(),
            st = far_root.join("st").display(),
            daemon = Cli::daemon().display(),
        ),
    )
    .expect("stand-in ssh");
    std::fs::set_permissions(
        r("ssh"),
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .expect("chmod");
    std::fs::create_dir_all(r("config")).expect("config dir");
    std::fs::write(
        r("config/hosts.yaml"),
        format!(
            "hosts:\n  - name: devbox\n    destination: devbox\n    dream: '{}'\n    tmux: '{}'\n    tmux_socket: '{}'\n",
            DREAM,
            tmux_program().display(),
            far.socket()
        ),
    )
    .expect("hosts.yaml");
    // Programs named like the CLIs: codex here (a shell that starts a
    // helper), claude on the host.
    let bin = r("bin");
    std::fs::create_dir_all(&bin).expect("bin");
    std::os::unix::fs::symlink("/bin/bash", bin.join("codex")).expect("codex");
    std::os::unix::fs::symlink("/bin/sleep", bin.join("claude")).expect("claude");
    cli.tmux
        .type_line(
            "main",
            &format!("{} -c 'sleep 300 & wait'", bin.join("codex").display()),
        )
        .expect("codex");
    far.type_line("main", &format!("{} 300", bin.join("claude").display()))
        .expect("claude");
    cli.ok(&["ensure-running"]);
    cli.ok(&["hosts", "connect", "devbox"]);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let c = client::Client::connect(&cli.root.join("rt/dreamerd.sock"), "test")
            .await
            .expect("connect");
        let deadline = Instant::now() + Duration::from_secs(15);
        let runs = loop {
            let Ok(api::Response::AgentsRuns(l)) = c
                .call(api::Request::AgentsRuns(api::AgentRunQuery {
                    hosts: vec!["devbox".into()],
                    provider: None,
                }))
                .await
            else {
                panic!("runs")
            };
            let ours: Vec<api::AgentRun> =
                l.runs.into_iter().filter(|r| r.pane.is_some()).collect();
            if ours.len() >= 2 && ours.iter().any(|r| r.helpers >= 1) {
                break ours;
            }
            assert!(
                Instant::now() < deadline,
                "runs never showed: {ours:?} ({:?})",
                l.notes
            );
            tokio::time::sleep(Duration::from_millis(200)).await;
        };
        // Exactly one run each: helpers are not runs.
        let codex: Vec<_> = runs.iter().filter(|r| r.provider == "codex").collect();
        let claude: Vec<_> = runs.iter().filter(|r| r.provider == "claude").collect();
        assert_eq!((codex.len(), claude.len()), (1, 1), "{runs:?}");
        assert_eq!(codex[0].host, None);
        assert_eq!(codex[0].helpers, 1, "the sleep it started");
        assert_eq!(claude[0].host.as_deref(), Some("devbox"));
        for r in &runs {
            assert_eq!(
                (
                    r.state.as_str(),
                    r.instrumentation.as_str(),
                    r.confidence.as_str()
                ),
                ("running", "passive", "high")
            );
            assert!(r.rss_kib > 0 && r.age_ms < 60_000, "{r:?}");
        }
    });
}

#[test]
fn the_hook_helper_returns_at_once_without_a_daemon() {
    let cli = Cli::new();
    for input in [
        r#"{"session_id":"s","hook_event_name":"PreToolUse","tool_name":"Bash"}"#,
        "not json at all",
        "",
    ] {
        let started = Instant::now();
        let mut child = Command::new(DREAM)
            .args(["hook", "claude"])
            .env("DREAMER_RUNTIME_DIR", cli.root.join("nobody-here"))
            .env("DREAMER_STATE_DIR", cli.root.join("st"))
            .env("DREAMER_FORBID_DEFAULT_TMUX", "1")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("hook");
        use std::io::Write;
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(input.as_bytes())
            .expect("write");
        let out = child.wait_with_output().expect("wait");
        assert!(out.status.success(), "{input:?}: {out:?}");
        assert!(out.stdout.is_empty(), "nothing on stdout: {out:?}");
        assert!(
            started.elapsed() < Duration::from_millis(1500),
            "{:?}",
            started.elapsed()
        );
    }
    assert!(
        !cli.root.join("nobody-here/dreamerd.sock").exists(),
        "it never starts a daemon"
    );
}

#[test]
fn hook_reports_drive_a_runs_state_until_they_stop() {
    let cli = Cli::new();
    cli.ok(&["ensure-running"]);
    // A program named claude that reports like Claude Code's hooks would.
    let bin = cli.root.join("bin");
    std::fs::create_dir_all(&bin).expect("bin");
    std::os::unix::fs::symlink("/bin/bash", bin.join("claude")).expect("claude");
    let report = |event: &str, extra: &str| {
        format!(
            "printf '%s' '{{\"session_id\":\"s1\",\"hook_event_name\":\"{event}\",\"cwd\":\"/work\"{extra}}}' | {DREAM} hook claude\n"
        )
    };
    let script = cli.root.join("session.sh");
    std::fs::write(
        &script,
        format!(
            "export DREAMER_RUNTIME_DIR='{}'\n{}{}{}sleep 300\n",
            cli.root.join("rt").display(),
            report("SessionStart", ""),
            report("UserPromptSubmit", ""),
            report(
                "Notification",
                ",\"notification_type\":\"permission_prompt\""
            ),
        ),
    )
    .expect("script");
    cli.tmux
        .type_line(
            "main",
            &format!("{} {}", bin.join("claude").display(), script.display()),
        )
        .expect("run");
    let runs = || -> serde_json::Value {
        let out = cli.ok(&["agents", "runs", "--json"]);
        serde_json::from_str(&out).expect("json")
    };
    let mut seen = serde_json::Value::Null;
    wait_until("the run reports waiting for permission", 15, || {
        seen = runs();
        seen["runs"]
            .as_array()
            .and_then(|r| {
                r.iter()
                    .find(|r| r["provider"] == "claude" && !r["pane"].is_null())
                    .cloned()
            })
            .is_some_and(|r| r["state"] == "waiting_for_permission")
    });
    let run = seen["runs"]
        .as_array()
        .and_then(|r| {
            r.iter()
                .find(|r| r["provider"] == "claude" && !r["pane"].is_null())
                .cloned()
        })
        .expect("run");
    assert_eq!(
        (run["instrumentation"].as_str(), run["session_id"].as_str()),
        (Some("hooks"), Some("s1")),
        "{run}"
    );
    // No reports for a while: stale, not still waiting.
    wait_until("the run goes stale", 15, || {
        runs()["runs"]
            .as_array()
            .and_then(|r| {
                r.iter()
                    .find(|r| r["provider"] == "claude" && !r["pane"].is_null())
                    .cloned()
            })
            .is_some_and(|r| r["state"] == "stale")
    });
}

#[test]
fn hooks_are_written_only_when_asked_with_a_backup_and_once() {
    let cli = Cli::new();
    let printed = cli.run(&["agents", "hooks"]);
    let snippet: serde_json::Value = serde_json::from_slice(&printed.stdout).expect("snippet");
    assert!(
        snippet["hooks"]["SessionStart"][0]["hooks"][0]["command"]
            .as_str()
            .is_some_and(|c| c.ends_with("hook claude"))
    );
    let file = cli.root.join("settings.json");
    std::fs::write(
        &file,
        r#"{"model":"opus","hooks":{"Stop":[{"hooks":[{"type":"command","command":"mine"}]}]}}"#,
    )
    .expect("settings");
    let w = cli.run(&["agents", "hooks", "--write", &file.display().to_string()]);
    assert!(w.status.success(), "{w:?}");
    let after: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).expect("read")).expect("json");
    assert_eq!(after["model"], "opus");
    assert_eq!(
        after["hooks"]["Stop"].as_array().map(Vec::len),
        Some(2),
        "{after}"
    );
    assert!(cli.root.join("settings.json.bak").exists());
    let again = cli.run(&["agents", "hooks", "--write", &file.display().to_string()]);
    assert!(String::from_utf8_lossy(&again.stdout).contains("already there"));
}

impl Cli {
    /// `dream mcp <args>` on the isolated tmux server, with stdio piped.
    fn mcp(&self, args: &[&str]) -> std::process::Child {
        let program = tmux_program().display().to_string();
        Command::new(DREAM)
            .arg("mcp")
            .args(args)
            .args(["-L", self.tmux.socket(), "--tmux", program.as_str()])
            .env("DREAMER_RUNTIME_DIR", self.root.join("rt"))
            .env("DREAMER_STATE_DIR", self.root.join("st"))
            .env("DREAMER_DATA_DIR", self.root.join("data"))
            .env("DREAMER_FORBID_DEFAULT_TMUX", "1")
            .env("DREAMER_DAEMON", Self::daemon())
            .env("DREAMER_CONFIG_DIR", self.root.join("config"))
            .env_remove("TMUX_PANE")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::inherit())
            .spawn()
            .expect("dream mcp")
    }

    /// `dream mcp <args>` as an agent in pane `pane` (`%N`) starts it.
    fn mcp_in_pane(&self, pane: &str, args: &[&str]) -> std::process::Child {
        let program = tmux_program().display().to_string();
        Command::new(DREAM)
            .arg("mcp")
            .args(args)
            .args(["-L", self.tmux.socket(), "--tmux", program.as_str()])
            .env("DREAMER_RUNTIME_DIR", self.root.join("rt"))
            .env("DREAMER_STATE_DIR", self.root.join("st"))
            .env("DREAMER_DATA_DIR", self.root.join("data"))
            .env("DREAMER_FORBID_DEFAULT_TMUX", "1")
            .env("DREAMER_DAEMON", Self::daemon())
            .env("DREAMER_CONFIG_DIR", self.root.join("config"))
            .env("TMUX_PANE", pane)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::inherit())
            .spawn()
            .expect("dream mcp")
    }

    /// `dream mcp <args>` working in `dir` (its apps directory), as a
    /// harness outside tmux starts it.
    fn mcp_in(&self, dir: &std::path::Path, args: &[&str]) -> std::process::Child {
        let program = tmux_program().display().to_string();
        Command::new(DREAM)
            .arg("mcp")
            .args(args)
            .args(["-L", self.tmux.socket(), "--tmux", program.as_str()])
            .current_dir(dir)
            .env("DREAMER_RUNTIME_DIR", self.root.join("rt"))
            .env("DREAMER_STATE_DIR", self.root.join("st"))
            .env("DREAMER_DATA_DIR", self.root.join("data"))
            .env("DREAMER_FORBID_DEFAULT_TMUX", "1")
            .env("DREAMER_DAEMON", Self::daemon())
            .env("DREAMER_CONFIG_DIR", self.root.join("config"))
            .env_remove("DREAMER_APPS_ROOT")
            .env_remove("TMUX_PANE")
            .env_remove("DREAMER_SESSION_ID")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::inherit())
            .spawn()
            .expect("dream mcp")
    }
}

/// A 1x1 PNG, as a desktop writes one for `apps.capture`.
const DOT_PNG: [u8; 68] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x04, 0x00, 0x00, 0x00, 0xb5, 0x1c, 0x0c,
    0x02, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x64, 0x60, 0x00, 0x00,
    0x00, 0x06, 0x00, 0x02, 0x30, 0x81, 0xd0, 0x2f, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44,
    0xae, 0x42, 0x60, 0x82,
];

/// A desktop as the daemon sees one, with no window: on a connection of
/// its own it waits for capture requests, and answers the first by
/// reading the pane's view tree and writing [`DOT_PNG`] where it was
/// asked. Returns the request and the tree it read. The caller waits for
/// [`desktop_present`] before asking for an image.
fn fake_desktop(socket: PathBuf) -> std::thread::JoinHandle<(api::AppCaptureRequest, String)> {
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        rt.block_on(async {
            let c = client::Client::connect(&socket, "desktop")
                .await
                .expect("connect");
            let deadline = Instant::now() + Duration::from_secs(60);
            let asked = loop {
                let r = match c
                    .call(api::Request::AppsCaptureWait(api::AppCaptureWait {
                        wait_ms: Some(1_000),
                    }))
                    .await
                {
                    Ok(api::Response::AppsCaptureWait(r)) => r,
                    other => panic!("apps.capture_wait: {other:?}"),
                };
                if r.id != 0 {
                    break r;
                }
                assert!(Instant::now() < deadline, "no capture was asked for");
            };
            let tree = match c
                .call(api::Request::AppsTree(api::AppTreeQuery {
                    pane: asked.pane,
                    after: 0,
                    seq: 0,
                    wait_ms: Some(1_000),
                    view: String::new(),
                    instance: String::new(),
                }))
                .await
            {
                Ok(api::Response::AppsTree(t)) => t.tree,
                other => panic!("apps.tree: {other:?}"),
            };
            std::fs::write(&asked.path, DOT_PNG).expect("the image");
            c.call(api::Request::AppsCaptureDone(api::AppCaptureDone {
                id: asked.id,
                width: 1,
                height: 1,
                ..api::AppCaptureDone::default()
            }))
            .await
            .expect("apps.capture_done");
            (asked, tree)
        })
    })
}

/// Waits until the daemon counts a desktop that answers captures.
fn desktop_present(socket: &std::path::Path) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let c = rt
        .block_on(client::Client::connect(socket, "test"))
        .expect("connect");
    wait_until("the desktop waits for captures", 10, || {
        matches!(
            rt.block_on(c.call(api::Request::DaemonStatus(api::Empty {}))),
            Ok(api::Response::DaemonStatus(s)) if s.desktops > 0
        )
    });
}

/// The loop an agent follows to build an app, over MCP at the `own`
/// level: a new package; an edit with a type error, which the check
/// reports at its line and column; the fix; a text preview and the test;
/// an image preview, refused with no desktop, then made by a desktop (a
/// stand-in that answers captures) from a preview pane of the agent's
/// own that is closed again; the install; and the app opened beside a
/// pane the agent created. A directory outside the apps
/// directory, and a pane the agent did not create, are refused; at
/// `observe` installing and launching are refused.
#[test]
fn an_agent_builds_an_app_and_opens_it_over_mcp() {
    use serde_json::json;
    let cli = Cli::new();
    cli.ok(&["ensure-running"]);
    let work = cli.root.join("work");
    std::fs::create_dir_all(&work).expect("work");
    let mut m = Mcp::start(cli.mcp_in(&work, &["--level", "own"]));
    let err = |r: &serde_json::Value| r["isError"] == true;
    let said = |r: &serde_json::Value| r["content"][0]["text"].as_str().unwrap_or("").to_owned();

    let created = m.call("app_new", json!({ "name": "hello" }));
    assert!(!err(&created), "{created}");
    let dir = PathBuf::from(created["structuredContent"]["dir"].as_str().expect("dir"));
    assert!(dir.ends_with("work/hello"), "{created}");

    let source = dir.join("app.ts");
    let good = std::fs::read_to_string(&source).expect("app.ts");
    std::fs::write(&source, good.replace("ui.table({", "ui.tabel({")).expect("edit");
    let checked = m.call("app_check", json!({ "dir": "hello" }));
    let c = &checked["structuredContent"];
    assert_eq!(c["ok"], false, "{checked}");
    let p = &c["problems"][0];
    let line = good
        .lines()
        .position(|l| l.contains("ui.table({"))
        .expect("the table")
        + 1;
    assert_eq!(p["file"], "app.ts", "{checked}");
    assert_eq!(p["line"], line, "{checked}");
    assert!(p["column"].as_u64().unwrap_or(0) > 0, "{checked}");
    assert!(
        p["message"].as_str().unwrap_or("").contains("ui.tabel"),
        "{checked}"
    );
    std::fs::write(&source, &good).expect("fix");
    let checked = m.call("app_check", json!({ "dir": "hello" }));
    assert_eq!(checked["structuredContent"]["ok"], true, "{checked}");

    let outside = m.call("app_check", json!({ "dir": "../elsewhere" }));
    assert!(err(&outside), "{outside}");
    let outside = m.call("app_check", json!({ "dir": "/etc" }));
    assert!(
        err(&outside) && said(&outside).contains("outside the apps directory"),
        "{outside}"
    );

    let text = m.call("app_preview", json!({ "dir": "hello", "mode": "text" }));
    assert!(!err(&text) && said(&text).contains("cargo"), "{text}");
    let tested = m.call("app_test", json!({ "dir": "hello" }));
    assert_eq!(tested["structuredContent"]["ok"], true, "{tested}");
    let image = m.call("app_preview", json!({ "dir": "hello", "mode": "image" }));
    assert!(
        err(&image) && said(&image).contains("no Dreamer window is running"),
        "{image}"
    );
    // With a desktop: the PNG it wrote, drawn from the app's fixtures.
    let socket = cli.root.join("rt/dreamerd.sock");
    let desktop = fake_desktop(socket.clone());
    desktop_present(&socket);
    let image = m.call("app_preview", json!({ "dir": "hello", "mode": "image" }));
    assert!(!err(&image), "{image}");
    assert_eq!(image["content"][0]["type"], "image", "{image}");
    assert_eq!(image["content"][0]["mimeType"], "image/png", "{image}");
    assert_eq!(
        image["content"][0]["data"],
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=",
        "{image}"
    );
    assert!(
        image["content"][1]["text"]
            .as_str()
            .is_some_and(|t| t.starts_with("1x1")),
        "{image}"
    );
    let (asked, tree) = desktop.join().expect("the desktop");
    assert!(asked.method.is_empty() && asked.seq > 0, "{asked:?}");
    assert!(
        tree.contains("Panes") && tree.contains("cargo"),
        "the preview drew the fixtures: {tree}"
    );
    // The preview pane was only for the image, and the file is gone.
    wait_until("the preview pane closes", 10, || {
        !cli.topology()["panes"]
            .as_array()
            .is_some_and(|a| a.iter().any(|p| p["id"] == asked.pane))
    });
    assert!(
        !std::path::Path::new(&asked.path).exists(),
        "{}",
        asked.path
    );

    let installed = m.call("app_install", json!({ "dir": "hello" }));
    assert!(!err(&installed), "{installed}");
    assert_eq!(installed["structuredContent"]["name"], "local.hello");
    // The registry's side of it, through the same server.
    let versions = m.call("app_versions", json!({ "id": "local.hello" }));
    assert!(!err(&versions), "{versions}");
    let listed = &versions["structuredContent"]["versions"];
    assert_eq!(listed.as_array().map(Vec::len), Some(1), "{versions}");
    assert_eq!(listed[0]["installed"], true, "{versions}");
    let info = m.call("app_info", json!({ "id": "local.hello" }));
    assert_eq!(
        info["structuredContent"]["sha256"], listed[0]["sha256"],
        "{info}"
    );
    let nothing = m.call("app_rollback", json!({ "name": "local.hello" }));
    assert!(
        err(&nothing),
        "one version: nothing to return to: {nothing}"
    );

    // A pane of the agent's own, and the app opened beside it.
    let run = m.call(
        "terminal_run",
        json!({ "argv": ["/bin/sh"], "timeout_ms": 300 }),
    );
    let own = run["structuredContent"]["job"]["pane"]
        .as_u64()
        .unwrap_or_else(|| panic!("{run}"));
    let launched = m.call(
        "app_launch",
        json!({ "name": "local.hello", "beside": own }),
    );
    assert!(!err(&launched), "{launched}");
    let pane = launched["structuredContent"]["pane"]
        .as_u64()
        .expect("pane");
    cli.wait_pane(&format!("%{pane}"), "Enter selects the pane");
    let t = cli.topology();
    let window = |p: u64| {
        t["panes"]
            .as_array()
            .and_then(|a| a.iter().find(|x| x["id"] == p))
            .map(|x| x["window"].clone())
    };
    assert_eq!(window(pane), window(own), "beside it: {t}");
    let listed = m.call("terminals_list", json!({}));
    let owned = listed["structuredContent"]["terminals"]
        .as_array()
        .and_then(|a| a.iter().find(|x| x["pane"] == pane))
        .map(|x| x["owned"].clone());
    assert_eq!(owned, Some(json!(true)), "{listed}");
    // Beside a pane it did not create: not at `own`.
    let foreign = m.call("app_launch", json!({ "name": "local.hello", "beside": 0 }));
    assert!(
        err(&foreign) && said(&foreign).contains("not created by this connection"),
        "{foreign}"
    );
    drop(m);

    let mut o = Mcp::start(cli.mcp_in(&work, &["--level", "observe"]));
    let install = o.call("app_install", json!({ "dir": "hello" }));
    assert!(
        err(&install) && said(&install).contains("apps.launch"),
        "{install}"
    );
    let launch = o.call(
        "app_launch",
        json!({ "name": "local.hello", "new_window": true }),
    );
    assert!(
        err(&launch) && said(&launch).contains("launch apps"),
        "{launch}"
    );
    // Building and looking need no level.
    let checked = o.call("app_check", json!({ "dir": "hello" }));
    assert_eq!(checked["structuredContent"]["ok"], true, "{checked}");
    drop(o);

    // An agent never hands an app more than it holds: this app needs
    // actions.submit, which this agent's grant lacks.
    let mut n = Mcp::start(cli.mcp_in(
        &work,
        &[
            "--level",
            "own",
            "--method",
            "apps.launch",
            "--method",
            "tmux.topology",
        ],
    ));
    let wider = n.call(
        "app_launch",
        json!({ "name": "local.hello", "new_window": true }),
    );
    assert!(
        err(&wider) && said(&wider).contains("the app's grant: `actions.submit`"),
        "{wider}"
    );
}

/// A minimal MCP client over a child's stdio.
struct Mcp {
    child: std::process::Child,
    lines: std::io::Lines<std::io::BufReader<std::process::ChildStdout>>,
    next: u64,
    /// What the server told its client when it connected.
    instructions: String,
}

impl Mcp {
    fn start(mut child: std::process::Child) -> Mcp {
        use std::io::BufRead;
        let out = child.stdout.take().expect("stdout");
        let mut m = Mcp {
            child,
            lines: std::io::BufReader::new(out).lines(),
            next: 1,
            instructions: String::new(),
        };
        let init = m.request(
            "initialize",
            serde_json::json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "test", "version": "1" },
            }),
        );
        assert!(
            init["result"]["capabilities"]["tools"].is_object(),
            "{init}"
        );
        m.instructions = init["result"]["instructions"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        m.send(serde_json::json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
        m
    }

    fn send(&mut self, v: serde_json::Value) {
        use std::io::Write;
        let stdin = self.child.stdin.as_mut().expect("stdin");
        writeln!(stdin, "{v}").expect("write");
        stdin.flush().expect("flush");
    }

    fn request(&mut self, method: &str, params: serde_json::Value) -> serde_json::Value {
        let id = self.next;
        self.next += 1;
        self.send(
            serde_json::json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }),
        );
        loop {
            let line = self.lines.next().expect("a reply").expect("read");
            let v: serde_json::Value = serde_json::from_str(&line).expect("json");
            if v["id"] == id {
                return v;
            }
        }
    }

    fn call(&mut self, tool: &str, args: serde_json::Value) -> serde_json::Value {
        let r = self.request(
            "tools/call",
            serde_json::json!({ "name": tool, "arguments": args }),
        );
        r["result"].clone()
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn an_mcp_client_uses_the_tools_and_a_narrowed_server_stays_narrow() {
    let cli = Cli::new();
    cli.ok(&["ensure-running"]);
    cli.tmux
        .run_checked(&["split-window", "-t", "main", "/bin/sh"])
        .expect("split");
    let mut m = Mcp::start(cli.mcp(&[]));
    let tools = m.request("tools/list", serde_json::json!({}));
    let mut names: Vec<String> = tools["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .filter_map(|t| t["name"].as_str().map(str::to_owned))
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "app_check",
            "app_info",
            "app_install",
            "app_launch",
            "app_new",
            "app_preview",
            "app_prune",
            "app_remove",
            "app_rollback",
            "app_search",
            "app_test",
            "app_versions",
            "browser_open",
            "cancel_job",
            "check_action",
            "check_job",
            "collector_create",
            "collector_list",
            "collector_query",
            "collector_stop",
            "create_pane",
            "find_lines",
            "layout_close",
            "layout_move",
            "layout_rename",
            "layout_select",
            "layout_split",
            "layout_zoom",
            "list_filters",
            "list_hosts",
            "list_jobs",
            "list_panes",
            "list_runs",
            "memory_forget",
            "memory_recall",
            "memory_remember",
            "move_panes",
            "read_pane",
            "send_input",
            "start_job",
            "stop_filter",
            "terminal_read",
            "terminal_run",
            "terminal_search",
            "terminal_send",
            "terminal_watch",
            "terminals_list",
            "watch_lines",
            "web_click",
            "web_read",
            "web_screenshot",
            "web_type"
        ]
    );
    let panes = m.call("list_panes", serde_json::json!({}));
    assert!(!panes["isError"].as_bool().unwrap_or(false), "{panes}");
    assert_eq!(
        panes["structuredContent"]["panes"].as_array().map(Vec::len),
        Some(2),
        "{panes}"
    );
    let typed = m.call(
        "send_input",
        serde_json::json!({ "pane": 0, "text": "echo via-mcp\n" }),
    );
    assert_ne!(typed["isError"], true, "{typed}");
    cli.wait_pane("%0", "via-mcp");
    let found = m.call("find_lines", serde_json::json!({ "text": "VIA-MCP" }));
    assert_ne!(found["isError"], true, "{found}");
    assert_eq!(
        found["structuredContent"]["matches"][0]["pane"], 0,
        "{found}"
    );
    // An agent in %0 searching every pane does not find its own lines
    // there; naming its pane does.
    let mut inside = Mcp::start(cli.mcp_in_pane("%0", &[]));
    let mine = inside.call("find_lines", serde_json::json!({ "text": "VIA-MCP" }));
    assert_eq!(
        mine["structuredContent"]["matches"]
            .as_array()
            .map(Vec::len),
        Some(0),
        "{mine}"
    );
    let named = inside.call(
        "terminal_search",
        serde_json::json!({ "pattern": "via-mcp", "panes": [0] }),
    );
    assert_eq!(
        named["structuredContent"]["matches"][0]["pane"], 0,
        "{named}"
    );
    drop(inside);
    let moved = m.call(
        "move_panes",
        serde_json::json!({ "panes": [1], "window": "gathered" }),
    );
    assert_ne!(moved["isError"], true, "{moved}");
    assert_eq!(
        moved["structuredContent"]["moves"][0]["state"], "completed",
        "{moved}"
    );
    assert_eq!(
        cli.tmux
            .run_checked(&["display-message", "-p", "-t", "%1", "#{window_name}"])
            .expect("window name")
            .trim(),
        "gathered"
    );
    drop(m);

    // A server narrowed to reading pane 0.
    let mut m = Mcp::start(cli.mcp(&["--method", "terminal.read", "--pane", "%0"]));
    let read = m.call("read_pane", serde_json::json!({ "pane": 0, "lines": 10 }));
    assert_ne!(read["isError"], true, "{read}");
    assert!(
        read["structuredContent"]["lines"]
            .to_string()
            .contains("via-mcp"),
        "{read}"
    );
    let other = m.call("read_pane", serde_json::json!({ "pane": 1 }));
    assert_eq!(other["isError"], true, "{other}");
    assert!(
        other["content"][0]["text"]
            .as_str()
            .unwrap_or("")
            .contains("outside"),
        "{other}"
    );
    let input = m.call("send_input", serde_json::json!({ "pane": 0, "text": "x" }));
    assert_eq!(input["isError"], true, "{input}");
    assert!(
        input["content"][0]["text"]
            .as_str()
            .unwrap_or("")
            .contains("not in this connection's grant"),
        "{input}"
    );
    drop(m);

    // An agent's server at the observe level reads every pane and acts on
    // none.
    let mut m = Mcp::start(cli.mcp(&["--level", "observe"]));
    let listed = m.call("terminals_list", serde_json::json!({}));
    assert_ne!(listed["isError"], true, "{listed}");
    assert_eq!(
        listed["structuredContent"]["terminals"]
            .as_array()
            .map(Vec::len),
        Some(2),
        "{listed}"
    );
    let read = m.call(
        "terminal_read",
        serde_json::json!({ "pane": 0, "lines": 20 }),
    );
    assert!(
        read["structuredContent"]["lines"]
            .to_string()
            .contains("via-mcp"),
        "{read}"
    );
    // Pages are not an agent's to read unless its grant says so.
    let page = m.call("web_read", serde_json::json!({ "pane": 0 }));
    assert_eq!(page["isError"], true, "{page}");
    assert!(
        page["content"][0]["text"]
            .to_string()
            .contains("`web.read` is not in this connection's grant"),
        "{page}"
    );
    let mut inspecting = Mcp::start(cli.mcp(&["--level", "observe", "--web-inspect"]));
    let page = inspecting.call("web_read", serde_json::json!({ "pane": 0 }));
    assert!(
        page["content"][0]["text"]
            .to_string()
            .contains("no Dreamer window is running"),
        "{page}"
    );
    drop(inspecting);
    let typed = m.call(
        "terminal_send",
        serde_json::json!({ "pane": 0, "text": "x" }),
    );
    assert_eq!(typed["isError"], true, "{typed}");
    drop(m);

    // A filter pane's grant: content read and filters.manage on pane 0.
    let mut m = Mcp::start(cli.mcp(&[
        "--method",
        "terminal.query",
        "--method",
        api::MANAGE_FILTERS,
        "--pane",
        "%0",
    ]));
    let watch = m.call(
        "watch_lines",
        serde_json::json!({ "name": "errs", "text": "ERROR", "panes": [0], "mark": "highlight" }),
    );
    assert_ne!(watch["isError"], true, "{watch}");
    let wide = m.call(
        "watch_lines",
        serde_json::json!({ "name": "wide", "text": "ERROR", "panes": [1] }),
    );
    assert_eq!(wide["isError"], true, "{wide}");
    let listed = m.call("list_filters", serde_json::json!({}));
    assert_eq!(
        listed["structuredContent"]["filters"][0]["name"], "errs",
        "{listed}"
    );
    let stopped = m.call("stop_filter", serde_json::json!({ "name": "errs" }));
    assert_ne!(stopped["isError"], true, "{stopped}");
}

/// The names a server's `tools/list` holds, sorted.
fn tool_names(m: &mut Mcp) -> Vec<String> {
    let tools = m.request("tools/list", serde_json::json!({}));
    let mut names: Vec<String> = tools["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .filter_map(|t| t["name"].as_str().map(str::to_owned))
        .collect();
    names.sort();
    names
}

/// The names of the listed tools whose parameters include `param`.
fn tools_taking(m: &mut Mcp, param: &str) -> Vec<String> {
    let tools = m.request("tools/list", serde_json::json!({}));
    let mut names: Vec<String> = tools["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .filter(|t| t["inputSchema"]["properties"][param].is_object())
        .filter_map(|t| t["name"].as_str().map(str::to_owned))
        .collect();
    names.sort();
    names
}

/// An agent's server at a level does not reach connected hosts, and says
/// so: which tools take a host, what its grant lacks, and the command that
/// adds it and keeps the rest. Registered with that command it reads a
/// host's panes, says what to do about a host that is not connected or not
/// known, and still opens no page on the host's loopback.
#[test]
fn a_harness_is_told_which_tools_reach_a_host_and_how_to_add_what_its_grant_lacks() {
    let cli = Cli::new();
    let far = TmuxServer::start(100, 30, "/bin/sh").expect("remote tmux");
    let far_root = cli.root.join("far");
    let _far_daemon = DaemonGuard(far_root.join("rt"));
    let r = |name: &str| cli.root.join(name);
    std::fs::write(
        r("ssh"),
        format!(
            r#"#!/bin/sh
[ "$1" = -T ] || exit 90
while [ "$1" != -- ]; do shift; done
export DREAMER_RUNTIME_DIR='{rt}' DREAMER_STATE_DIR='{st}'
export DREAMER_FORBID_DEFAULT_TMUX=1 DREAMER_DAEMON='{daemon}'
exec /bin/sh -c "exec $3"
"#,
            rt = far_root.join("rt").display(),
            st = far_root.join("st").display(),
            daemon = Cli::daemon().display(),
        ),
    )
    .expect("stand-in ssh");
    std::fs::set_permissions(
        r("ssh"),
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .expect("chmod");
    std::fs::create_dir_all(r("config")).expect("config dir");
    // Two profiles: `devbox` is connected below, `offline` never is.
    std::fs::write(
        r("config/hosts.yaml"),
        format!(
            "hosts:\n  - name: devbox\n    destination: devbox\n    dream: '{}'\n    tmux: '{}'\n    tmux_socket: '{}'\n  - name: offline\n    destination: offline\n",
            DREAM,
            tmux_program().display(),
            far.socket()
        ),
    )
    .expect("hosts.yaml");
    far.type_line("main", "echo far-marker").expect("type");
    cli.ok(&["ensure-running"]);
    cli.ok(&["hosts", "connect", "devbox"]);
    let said = |r: &serde_json::Value| r["content"][0]["text"].as_str().unwrap_or("").to_owned();
    const HOST: [&str; 5] = [
        "check_job",
        "list_jobs",
        "list_panes",
        "read_pane",
        "start_job",
    ];

    // No remote grant: a level holds no `hosts.call`.
    let mut own = Mcp::start(cli.mcp(&["--level", "own"]));
    assert_eq!(tools_taking(&mut own, "host"), HOST);
    assert_eq!(tools_taking(&mut own, "hosts"), ["find_lines", "list_runs"]);
    let told = own.instructions.clone();
    let refused_line = told
        .lines()
        .find(|l| l.starts_with("`host` on "))
        .unwrap_or_default();
    assert!(
        HOST.iter().all(|t| refused_line.contains(t))
            && refused_line.contains("is refused: this server's grant lacks `hosts.call`"),
        "{told}"
    );
    assert!(
        told.contains("`dream mcp --level own --hosts NAME`"),
        "{told}"
    );
    // No tool that acts only here is named as taking a host.
    for local in [
        "terminal_read",
        "send_input",
        "layout_split",
        "browser_open",
    ] {
        assert!(!told.contains(local), "{local} in: {told}");
    }
    let refused = own.call(
        "read_pane",
        serde_json::json!({ "pane": 0, "host": "devbox" }),
    );
    assert_eq!(refused["isError"], true, "{refused}");
    let why = said(&refused);
    assert!(
        why.contains("`hosts.call` is not in this connection's grant"),
        "{why}"
    );
    assert!(
        why.contains("`dream mcp --level own --hosts devbox`"),
        "{why}"
    );
    assert!(why.contains("Nothing ran on `devbox`"), "{why}");
    assert!(
        why.contains("checked by that host's daemon against this server's grant"),
        "{why}"
    );
    // The same call without a host reads this machine's pane.
    let here = own.call("read_pane", serde_json::json!({ "pane": 0 }));
    assert_ne!(here["isError"], true, "{here}");
    let before = tool_names(&mut own);
    drop(own);

    // What the options give, before registering them.
    let described: serde_json::Value = serde_json::from_str(&cli.ok(&[
        "mcp",
        "--level",
        "own",
        "--hosts",
        "--describe",
        "--json",
    ]))
    .expect("json");
    assert_eq!(described["command"], "dream mcp --level own --hosts");
    assert_eq!(described["tools"]["forwards"], true, "{described}");
    assert_eq!(
        described["tools"]["host"].as_array().map(Vec::len),
        Some(HOST.len()),
        "{described}"
    );
    let known = described["hosts"]["known"].as_array().expect("hosts");
    let state = |name: &str| {
        known
            .iter()
            .find(|h| h["name"] == name)
            .map(|h| h["state"].as_str().unwrap_or("").to_owned())
    };
    assert_eq!(state("devbox").as_deref(), Some("live"), "{described}");
    assert!(state("offline").is_some_and(|s| s != "live"), "{described}");
    // Page access is not part of it.
    assert_eq!(
        described["pages"],
        serde_json::json!({ "inspect": false, "forward": false, "proxy": false })
    );
    let lacking = cli.ok(&["mcp", "--level", "own", "--describe"]);
    assert!(
        lacking.contains("refused, this grant lacks `hosts.call`")
            && lacking.contains("dream mcp --level own --hosts"),
        "{lacking}"
    );

    // Registered with that command: every tool it had, and the hosts.
    let mut reaching = Mcp::start(cli.mcp(&["--level", "own", "--hosts"]));
    let mut expected = before.clone();
    expected.push("list_hosts".into());
    expected.sort();
    assert_eq!(tool_names(&mut reaching), expected);
    assert!(
        reaching
            .instructions
            .contains("sends that one call to a connected host")
            && !reaching.instructions.contains("refused"),
        "{}",
        reaching.instructions
    );
    let panes = reaching.call("list_panes", serde_json::json!({ "host": "devbox" }));
    assert_ne!(panes["isError"], true, "{panes}");
    assert_eq!(panes["structuredContent"]["host"], "devbox", "{panes}");
    let pane = panes["structuredContent"]["panes"][0]["id"]
        .as_u64()
        .expect("the host's pane");
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let read = reaching.call(
            "read_pane",
            serde_json::json!({ "pane": pane, "lines": 20, "host": "devbox" }),
        );
        assert_ne!(read["isError"], true, "{read}");
        assert_eq!(read["structuredContent"]["host"], "devbox", "{read}");
        if read["structuredContent"]["lines"]
            .to_string()
            .contains("far-marker")
        {
            break;
        }
        assert!(Instant::now() < deadline, "the host's pane: {read}");
        std::thread::sleep(Duration::from_millis(100));
    }

    // The grant that command gives opens no page on the host's loopback
    // and holds no forward to it: those take `web.forward`.
    let methods: Vec<String> = described["grant"]["methods"]
        .as_array()
        .expect("methods")
        .iter()
        .filter_map(|m| m.as_str().map(str::to_owned))
        .collect();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let c = client::Client::connect(&cli.root.join("rt/dreamerd.sock"), "test")
            .await
            .expect("connect");
        c.call(api::Request::GrantsNarrow(api::Grant {
            methods,
            all_panes: true,
            level: api::ActLevel::Own as i32,
            ..api::Grant::default()
        }))
        .await
        .expect("narrow");
        let page = c
            .call(api::Request::HostsCall(api::HostCall {
                name: "devbox".into(),
                method: "web.open".into(),
                payload: api::Request::WebOpen(api::WebOpen {
                    url: "localhost:3000".into(),
                    ..api::WebOpen::default()
                })
                .encode(),
            }))
            .await
            .expect_err("no web.forward");
        assert!(page.to_string().contains("needs `web.forward`"), "{page}");
        let forward = c
            .call(api::Request::HostsForward(api::HostForward {
                name: "devbox".into(),
                port: 3000,
            }))
            .await
            .expect_err("no web.forward");
        assert!(
            forward
                .to_string()
                .contains("`hosts.forward` is not in this connection's grant"),
            "{forward}"
        );
    });

    // A name that is no connected host, and a host whose connection has
    // ended: nothing runs, and the answer says how to see and connect one.
    let none = reaching.call("list_jobs", serde_json::json!({ "host": "nowhere" }));
    assert_eq!(none["isError"], true, "{none}");
    let why = said(&none);
    assert!(
        why.contains("no host named `nowhere`") && why.contains("list_hosts"),
        "{why}"
    );
    cli.ok(&["hosts", "disconnect", "devbox"]);
    let down = reaching.call(
        "read_pane",
        serde_json::json!({ "pane": pane, "host": "devbox" }),
    );
    assert_eq!(down["isError"], true, "{down}");
    let why = said(&down);
    assert!(why.contains("host `devbox` is not connected"), "{why}");
    assert!(
        why.contains("list_hosts") && why.contains("`dream hosts connect devbox`"),
        "{why}"
    );
}

/// A stand-in ssh that runs the bridge in a second set of daemon
/// directories under `cli.root/far` (with `env`, shell assignments, added
/// to the far daemon's environment), and a hosts.yaml whose profiles
/// `devbox` and `build` both reach it; `offline` is never connected.
fn far_host(cli: &Cli, far: &TmuxServer, env: &str) -> DaemonGuard {
    let far_root = cli.root.join("far");
    let r = |name: &str| cli.root.join(name);
    std::fs::write(
        r("ssh"),
        format!(
            r#"#!/bin/sh
[ "$1" = -T ] || exit 90
while [ "$1" != -- ]; do shift; done
export DREAMER_RUNTIME_DIR='{rt}' DREAMER_STATE_DIR='{st}'
export DREAMER_FORBID_DEFAULT_TMUX=1 DREAMER_DAEMON='{daemon}' {env}
exec /bin/sh -c "exec $3"
"#,
            rt = far_root.join("rt").display(),
            st = far_root.join("st").display(),
            daemon = Cli::daemon().display(),
        ),
    )
    .expect("stand-in ssh");
    std::fs::set_permissions(
        r("ssh"),
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .expect("chmod");
    std::fs::create_dir_all(r("config")).expect("config dir");
    let profile = |name: &str| {
        format!(
            "  - name: {name}\n    destination: {name}\n    dream: '{}'\n    tmux: '{}'\n    tmux_socket: '{}'\n",
            DREAM,
            tmux_program().display(),
            far.socket()
        )
    };
    std::fs::write(
        r("config/hosts.yaml"),
        format!(
            "hosts:\n{}{}  - name: offline\n    destination: offline\n",
            profile("devbox"),
            profile("build")
        ),
    )
    .expect("hosts.yaml");
    DaemonGuard(far_root.join("rt"))
}

/// A connection to the test's daemon, narrowed to `grant`.
async fn narrowed(cli: &Cli, grant: api::Grant) -> client::Client {
    let c = client::Client::connect(&cli.root.join("rt/dreamerd.sock"), "test")
        .await
        .expect("connect");
    c.call(api::Request::GrantsNarrow(grant))
        .await
        .expect("narrow");
    c
}

/// `request` forwarded to `host`: its answer, or why it was refused.
async fn on_host(
    c: &client::Client,
    host: &str,
    request: api::Request,
) -> Result<api::Response, String> {
    let method = request.method();
    match c
        .call(api::Request::HostsCall(api::HostCall {
            name: host.into(),
            method: method.into(),
            payload: request.encode(),
        }))
        .await
    {
        Ok(api::Response::HostsCall(r)) => {
            api::Response::decode(method, &r.payload).map_err(|e| e.to_string())
        }
        Ok(_) => Err("hosts.call: unexpected answer".into()),
        Err(e) => Err(e.to_string()),
    }
}

fn type_text(pane: u32, text: &str) -> api::Request {
    api::Request::TerminalInput(api::TerminalInput {
        pane,
        event: Some(api::terminal_input::Event::Text(api::TextInput {
            text: text.into(),
        })),
        ..api::TerminalInput::default()
    })
}

/// A grant's act level and its methods hold on a remote host as they do
/// here, and the grant reaches only the hosts it names: an observing
/// server reads the host it names and starts or types nothing there, a
/// host it does not name is refused with the command that adds it, and a
/// grant at `own` acts on the host only in what it created there.
#[test]
fn a_grant_holds_on_the_hosts_it_names_as_it_does_here() {
    let cli = Cli::new();
    let far = TmuxServer::start(100, 30, "/bin/sh").expect("remote tmux");
    let _far_daemon = far_host(&cli, &far, "");
    far.type_line("main", "echo far-marker").expect("type");
    cli.ok(&["ensure-running"]);
    cli.ok(&["hosts", "connect", "devbox"]);
    cli.ok(&["hosts", "connect", "build"]);
    let said = |r: &serde_json::Value| r["content"][0]["text"].as_str().unwrap_or("").to_owned();

    // An observing server that names one of the two connected hosts.
    let mut observer = Mcp::start(cli.mcp(&["--level", "observe", "--hosts", "devbox"]));
    assert_eq!(
        tools_taking(&mut observer, "host"),
        ["check_job", "list_jobs", "list_panes", "read_pane"]
    );
    assert!(
        observer
            .instructions
            .contains("a connected host this server's grant names (devbox)"),
        "{}",
        observer.instructions
    );
    let panes = observer.call("list_panes", serde_json::json!({ "host": "devbox" }));
    assert_ne!(panes["isError"], true, "{panes}");
    let pane = panes["structuredContent"]["panes"][0]["id"]
        .as_u64()
        .expect("the host's pane") as u32;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let read = observer.call(
            "read_pane",
            serde_json::json!({ "pane": pane, "lines": 20, "host": "devbox" }),
        );
        assert_ne!(read["isError"], true, "{read}");
        if read["structuredContent"]["lines"]
            .to_string()
            .contains("far-marker")
        {
            break;
        }
        assert!(Instant::now() < deadline, "the host's pane: {read}");
        std::thread::sleep(Duration::from_millis(100));
    }
    // The other host is connected too, and is not the grant's to reach.
    let other = observer.call("list_panes", serde_json::json!({ "host": "build" }));
    assert_eq!(other["isError"], true, "{other}");
    let why = said(&other);
    assert!(
        why.contains("host `build` is not one this connection's grant names"),
        "{why}"
    );
    assert!(
        why.contains("`dream mcp --level observe --hosts devbox,build`"),
        "{why}"
    );
    // A search asks the named host, and no other: by name or as `*`.
    let found = observer.call(
        "find_lines",
        serde_json::json!({ "text": "far-marker", "hosts": ["*"] }),
    );
    assert_ne!(found["isError"], true, "{found}");
    let from: Vec<&str> = found["structuredContent"]["matches"]
        .as_array()
        .expect("matches")
        .iter()
        .filter_map(|m| m["host"].as_str())
        .collect();
    assert!(from.contains(&"devbox"), "{found}");
    assert!(!from.contains(&"build"), "{found}");
    for tool in ["find_lines", "list_runs"] {
        let mut args = serde_json::json!({ "hosts": ["build"] });
        if tool == "find_lines" {
            args["text"] = "far-marker".into();
        }
        let refused = observer.call(tool, args);
        assert_eq!(refused["isError"], true, "{tool}: {refused}");
        assert!(
            said(&refused).contains("host `build` is not one this connection's grant names"),
            "{tool}: {refused}"
        );
    }
    // It starts nothing on the host: the tool is not listed, and a call
    // to it is refused before anything is sent.
    let job = observer.call(
        "start_job",
        serde_json::json!({ "argv": ["/bin/sh", "-c", "true"], "host": "devbox" }),
    );
    assert_eq!(job["isError"], true, "{job}");
    drop(observer);

    // A server at a level without `--hosts` asks no host.
    let mut local = Mcp::start(cli.mcp(&["--level", "observe"]));
    let refused = local.call(
        "find_lines",
        serde_json::json!({ "text": "far-marker", "hosts": ["devbox"] }),
    );
    assert_eq!(refused["isError"], true, "{refused}");
    assert!(
        said(&refused).contains("`dream mcp --level observe --hosts devbox`"),
        "{refused}"
    );
    drop(local);

    let marker = cli.root.join("started-by-observer");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let owner = client::Client::connect(&cli.root.join("rt/dreamerd.sock"), "test")
            .await
            .expect("connect");
        // The host's daemon decides, not only this one: an observing
        // grant that lists the methods that act still acts on nothing
        // there.
        let mut methods = api::agent_methods(api::ActLevel::Observe as i32);
        methods.extend(
            [
                "hosts.call",
                "jobs.start",
                "terminal.input",
                "actions.submit",
                "grants.narrow",
            ]
            .map(str::to_owned),
        );
        let named = |level: api::ActLevel| api::Grant {
            methods: methods.clone(),
            all_panes: true,
            level: level as i32,
            hosts: Some(api::HostScope {
                all: false,
                names: vec!["devbox".into()],
            }),
            ..api::Grant::default()
        };
        let observing = narrowed(&cli, named(api::ActLevel::Observe)).await;
        let start = |script: String| {
            api::Request::JobsStart(api::JobStart {
                argv: vec!["/bin/sh".into(), "-c".into(), script],
                ..api::JobStart::default()
            })
        };
        let touch = format!("touch '{}'", marker.display());
        let refused = on_host(&observing, "devbox", start(touch.clone()))
            .await
            .expect_err("an observing grant starts no job on a host");
        assert!(refused.contains("only observes"), "{refused}");
        let refused = on_host(
            &observing,
            "devbox",
            type_text(pane, "echo typed-by-observer\r"),
        )
        .await
        .expect_err("an observing grant types nothing on a host");
        assert!(refused.contains("only observes"), "{refused}");
        let split = api::Request::ActionsSubmit(api::SubmitAction {
            action: Some(api::Action {
                kind: Some(api::action::Kind::SplitPane(api::SplitPane {
                    pane,
                    ..api::SplitPane::default()
                })),
            }),
            ..api::SubmitAction::default()
        });
        let refused = on_host(&observing, "devbox", split)
            .await
            .expect_err("an observing grant changes no layout on a host");
        assert!(refused.contains("only observes"), "{refused}");
        // Nothing ran there: no job, no typed line, the one pane.
        let jobs = on_host(&owner, "devbox", api::Request::JobsList(api::Empty {}))
            .await
            .expect("the host's jobs");
        assert!(
            matches!(&jobs, api::Response::JobsList(l) if l.jobs.is_empty()),
            "{jobs:?}"
        );
        assert!(!marker.exists());
        let read = api::Request::TerminalRead(api::ReadParams {
            pane,
            history: Some(50),
            endpoint: None,
        });
        // Reading is what it may do, there as here.
        let screen = on_host(&observing, "devbox", read.clone())
            .await
            .expect("an observing grant reads on a host it names");
        let shown = format!("{:?}", screen.to_json());
        assert!(shown.contains("far-marker"), "{shown}");
        assert!(!shown.contains("typed-by-observer"), "{shown}");
        // A host it does not name, whatever the method.
        let refused = on_host(&observing, "build", read.clone())
            .await
            .expect_err("a host the grant does not name");
        assert!(
            refused.contains("host `build` is not one this connection's grant names"),
            "{refused}"
        );
        // Narrowing again never adds a host.
        let mut wider = named(api::ActLevel::Observe);
        wider.hosts = Some(api::HostScope {
            all: true,
            names: Vec::new(),
        });
        let refused = observing
            .call(api::Request::GrantsNarrow(wider))
            .await
            .expect_err("a grant gains no host");
        assert!(refused.to_string().contains("hosts"), "{refused}");
        // A method the grant does not hold here is not forwarded.
        let refused = on_host(
            &observing,
            "devbox",
            api::Request::DaemonShutdown(api::Empty {}),
        )
        .await
        .expect_err("not in the grant");
        assert!(
            refused.contains("`daemon.shutdown` is not in this connection's grant"),
            "{refused}"
        );

        // At `own` the grant acts on the host as it does here: in what
        // it created there, and nowhere else.
        let own = narrowed(&cli, named(api::ActLevel::Own)).await;
        let job = on_host(&own, "devbox", start(format!("{touch}; exec sleep 100")))
            .await
            .expect("a grant at own starts a job on a host it names");
        let api::Response::JobsStart(job) = job else {
            panic!("jobs.start: {job:?}");
        };
        let deadline = Instant::now() + Duration::from_secs(20);
        while !marker.exists() {
            assert!(Instant::now() < deadline, "the job never ran on the host");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        on_host(&own, "devbox", type_text(job.pane, "x"))
            .await
            .expect("typing into the pane it created on the host");
        let refused = on_host(&own, "devbox", type_text(pane, "echo typed-at-own\r"))
            .await
            .expect_err("a pane on the host it did not create");
        assert!(
            refused.contains("was not created by this connection"),
            "{refused}"
        );
        // The user's own connection is as before: full authority there.
        on_host(
            &owner,
            "devbox",
            api::Request::JobsCancel(api::JobRef { id: job.id }),
        )
        .await
        .expect("the owner cancels the job on the host");
    });

    // A profile that was never connected is not connected, rather than
    // unknown, and the answer says how to connect it.
    let out = cli.on_tmux(&["hosts", "call", "offline", "tmux.topology"]);
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("host `offline` is not connected")
            && err.contains("dream hosts connect offline"),
        "{err}"
    );
}

/// A host whose daemon is older than the API that checks a forwarded
/// grant is not asked for a narrowed connection, which is told the host
/// needs an update; the user's own connection reaches it as before. The
/// far daemon here is this build reporting API 1.95 (it is not an old
/// build), so this pins what the near daemon does with that report.
#[test]
fn a_host_that_cannot_check_a_grant_is_reached_only_by_the_owner() {
    let cli = Cli::new();
    let far = TmuxServer::start(100, 30, "/bin/sh").expect("remote tmux");
    far.run_checked(&["rename-session", "-t", "main", "faraway"])
        .expect("rename");
    let _far_daemon = far_host(&cli, &far, "DREAMER_TEST_API_MINOR=95");
    cli.ok(&["ensure-running"]);
    cli.ok(&["hosts", "connect", "devbox"]);
    let topo = cli.ok(&["hosts", "call", "devbox", "tmux.topology"]);
    assert!(topo.contains("faraway"), "{topo}");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let mut methods = api::agent_methods(api::ActLevel::Observe as i32);
        methods.push("hosts.call".into());
        let observing = narrowed(
            &cli,
            api::Grant {
                methods,
                all_panes: true,
                level: api::ActLevel::Observe as i32,
                hosts: Some(api::HostScope {
                    all: true,
                    names: Vec::new(),
                }),
                ..api::Grant::default()
            },
        )
        .await;
        let refused = on_host(
            &observing,
            "devbox",
            api::Request::TmuxTopology(api::TopologyParams::default()),
        )
        .await
        .expect_err("the host cannot check the grant");
        assert!(
            refused.contains("API 1.95, older than 1.96")
                && refused.contains("`dream hosts upgrade devbox`"),
            "{refused}"
        );
    });
}

/// A narrowed server lists only the tools its grant lets it call, so an
/// agent does not spend turns on refusals; calling another is still
/// refused. A monitor granted `jobs.list` finds the job that failed.
#[test]
fn a_narrowed_mcp_server_lists_only_the_tools_it_may_call() {
    let cli = Cli::new();
    cli.ok(&["ensure-running"]);
    let mut owner = Mcp::start(cli.mcp(&[]));
    let mut ids = Vec::new();
    for code in [0, 3] {
        let started = owner.call(
            "start_job",
            serde_json::json!({ "argv": ["sh", "-c", format!("exit {code}")] }),
        );
        assert_ne!(started["isError"], true, "{started}");
        ids.push(
            started["structuredContent"]["id"]
                .as_str()
                .expect("id")
                .to_owned(),
        );
    }
    drop(owner);

    let mut monitor = Mcp::start(cli.mcp(&[
        "--method",
        "jobs.list",
        "--method",
        "terminal.query",
        "--method",
        "tmux.topology",
        "--all-panes",
    ]));
    assert_eq!(
        tool_names(&mut monitor),
        [
            "app_check",
            "app_info",
            "app_new",
            "app_preview",
            "app_search",
            "app_test",
            "app_versions",
            "find_lines",
            "list_jobs",
            "list_panes",
            "terminal_search",
        ]
    );
    let deadline = Instant::now() + Duration::from_secs(20);
    let jobs = loop {
        let j = monitor.call("list_jobs", serde_json::json!({}));
        assert_ne!(j["isError"], true, "{j}");
        let ended = j["structuredContent"]["jobs"]
            .as_array()
            .is_some_and(|a| a.len() == 2 && a.iter().all(|x| x["state"] != "running"));
        if ended {
            break j;
        }
        assert!(Instant::now() < deadline, "the jobs never ended: {j}");
        std::thread::sleep(Duration::from_millis(100));
    };
    let failed: Vec<&serde_json::Value> = jobs["structuredContent"]["jobs"]
        .as_array()
        .expect("jobs")
        .iter()
        .filter(|x| x["state"] == "failed")
        .collect();
    assert_eq!(failed.len(), 1, "{jobs}");
    assert_eq!(failed[0]["id"], ids[1].as_str(), "{jobs}");
    assert_eq!(failed[0]["exit_code"], 3, "{jobs}");
    // A tool it does not list is still refused when called.
    let read = monitor.call("read_pane", serde_json::json!({ "pane": 0 }));
    assert_eq!(read["isError"], true, "{read}");
    drop(monitor);

    // At observe: the reading tools, none that act.
    let mut observer = Mcp::start(cli.mcp(&["--level", "observe"]));
    let names = tool_names(&mut observer);
    for listed in [
        "terminals_list",
        "terminal_read",
        "list_jobs",
        "check_job",
        "collector_create",
        "memory_recall",
    ] {
        assert!(names.iter().any(|n| n == listed), "{listed}: {names:?}");
    }
    for hidden in [
        "terminal_send",
        "terminal_run",
        "send_input",
        "layout_split",
        "start_job",
        "cancel_job",
        "collector_stop",
        "memory_forget",
        "browser_open",
        "app_launch",
        "app_install",
        "app_rollback",
        "app_remove",
        "app_prune",
        "web_read",
        "watch_lines",
        "list_hosts",
    ] {
        assert!(!names.iter().any(|n| n == hidden), "{hidden}: {names:?}");
    }
    drop(observer);

    // Pages: reading at observe with web.inspect, clicking from own up.
    let mut inspecting = Mcp::start(cli.mcp(&["--level", "observe", "--web-inspect"]));
    let names = tool_names(&mut inspecting);
    assert!(names.iter().any(|n| n == "web_read"), "{names:?}");
    assert!(!names.iter().any(|n| n == "web_click"), "{names:?}");
    drop(inspecting);
    let mut acting = Mcp::start(cli.mcp(&["--level", "own", "--web-inspect"]));
    let names = tool_names(&mut acting);
    for listed in [
        "web_click",
        "terminal_send",
        "start_job",
        "browser_open",
        "app_launch",
        "app_install",
    ] {
        assert!(names.iter().any(|n| n == listed), "{listed}: {names:?}");
    }
    drop(acting);

    // `hosts.call` forwards only what the grant allows here: with it
    // alone no tool that takes a host is listed, and with a method of one
    // that tool is.
    let mut hosts = Mcp::start(cli.mcp(&["--method", "hosts.call", "--method", "hosts.list"]));
    let names = tool_names(&mut hosts);
    assert!(names.iter().any(|n| n == "list_hosts"), "{names:?}");
    assert_eq!(tools_taking(&mut hosts, "host"), [] as [&str; 0]);
    drop(hosts);
    let mut reading = Mcp::start(cli.mcp(&[
        "--method",
        "terminal.read",
        "--all-panes",
        "--hosts",
        "devbox",
    ]));
    let names = tool_names(&mut reading);
    for listed in ["list_hosts", "read_pane", "terminal_read"] {
        assert!(names.iter().any(|n| n == listed), "{listed}: {names:?}");
    }
    assert!(!names.iter().any(|n| n == "start_job"), "{names:?}");
}

/// An agent at the observe level keeps the test-failures preset over every
/// pane; failing tests in another pane become rows, grouped by test.
#[test]
fn an_mcp_agent_collects_test_failures_from_another_pane() {
    let cli = Cli::new();
    cli.ok(&["ensure-running"]);
    cli.tmux
        .run_checked(&["split-window", "-t", "main", "/bin/sh"])
        .expect("split");
    let mut m = Mcp::start(cli.mcp(&["--level", "observe"]));
    let created = m.call(
        "collector_create",
        serde_json::json!({ "preset": "test-failures" }),
    );
    assert_ne!(created["isError"], true, "{created}");
    assert_eq!(
        created["structuredContent"]["name"], "test-failures",
        "{created}"
    );
    let bad = m.call("collector_create", serde_json::json!({ "preset": "nope" }));
    assert_eq!(bad["isError"], true, "{bad}");

    let matched = |m: &mut Mcp| {
        let q = m.call(
            "collector_query",
            serde_json::json!({ "name": "test-failures", "group_by": "test" }),
        );
        assert_ne!(q["isError"], true, "{q}");
        (q["structuredContent"]["matched"].as_u64().unwrap_or(0), q)
    };
    let type_in = |out: &str| {
        cli.tmux
            .type_line("%1", &format!("printf '{out}'"))
            .expect("type");
    };
    // The collector follows a pane from when its mirror is live, which on
    // a slow machine can be after `collector_create` answered: a failing
    // test is printed until it is a row, and the rows are counted from
    // there once no more come.
    let deadline = Instant::now() + Duration::from_secs(40);
    while matched(&mut m).0 == 0 {
        assert!(Instant::now() < deadline, "the collector never followed %1");
        type_in(r"test probe ... FAILED\n");
        std::thread::sleep(Duration::from_millis(500));
    }
    let mut base = matched(&mut m).0;
    loop {
        std::thread::sleep(Duration::from_millis(1000));
        let now = matched(&mut m).0;
        if now == base {
            break;
        }
        base = now;
    }

    // Two runs in pane 1: `a` fails twice, `b` once; a passing test is no
    // row. Typed as one line: a second line typed before the shell is back
    // from the first has its output after the prompt, on the prompt's line
    // (`$ test a ... FAILED`), in a shell that does not redraw its line
    // (dash), and that is no failed test to the preset.
    type_in(concat!(
        r"test a ... FAILED\ntest ok ... ok\n'; ",
        r"printf 'test a ... FAILED\ntest b ... FAILED\n"
    ));
    let deadline = Instant::now() + Duration::from_secs(20);
    let grouped = loop {
        let (n, q) = matched(&mut m);
        if n == base + 3 {
            break q;
        }
        assert!(Instant::now() < deadline, "never three more rows: {q}");
        std::thread::sleep(Duration::from_millis(200));
    };
    let count = |test: &str| {
        grouped["structuredContent"]["groups"]
            .as_array()
            .and_then(|g| g.iter().find(|g| g["value"] == test))
            .map(|g| g["count"].clone())
    };
    assert_eq!(count("a"), Some(serde_json::json!(2)), "{grouped}");
    assert_eq!(count("b"), Some(serde_json::json!(1)), "{grouped}");
    let only_b = m.call(
        "collector_query",
        serde_json::json!({ "name": "test-failures", "fields": { "test": "b" }, "panes": [1] }),
    );
    let rows = &only_b["structuredContent"]["rows"];
    assert_eq!(rows.as_array().map(Vec::len), Some(1), "{only_b}");
    assert_eq!(rows[0]["pane"], 1, "{only_b}");
    let listed = m.call("collector_list", serde_json::json!({}));
    assert_eq!(
        listed["structuredContent"]["collectors"][0]["spec"]["preset"], "test-failures",
        "{listed}"
    );
    // Stopping a collector, which may be the user's, is an action:
    // refused at observe, allowed from own up.
    let refused = m.call(
        "collector_stop",
        serde_json::json!({ "name": "test-failures", "delete": true }),
    );
    assert_eq!(refused["isError"], true, "{refused}");
    let mut own = Mcp::start(cli.mcp(&["--level", "own"]));
    let stopped = own.call(
        "collector_stop",
        serde_json::json!({ "name": "test-failures", "delete": true }),
    );
    assert_ne!(stopped["isError"], true, "{stopped}");
}

/// "Run this check on two connected hosts and show each result".
/// Through `dream mcp`, a job starts on this host and on a connected one,
/// and each result comes back separately, naming its host.
#[test]
fn an_mcp_client_runs_a_check_here_and_on_a_connected_host() {
    let cli = Cli::new();
    let far = TmuxServer::start(100, 30, "/bin/sh").expect("remote tmux");
    let far_root = cli.root.join("far");
    let _far_daemon = DaemonGuard(far_root.join("rt"));
    let r = |name: &str| cli.root.join(name);
    std::fs::write(
        r("ssh"),
        format!(
            r#"#!/bin/sh
[ "$1" = -T ] || exit 90
while [ "$1" != -- ]; do shift; done
export DREAMER_RUNTIME_DIR='{rt}' DREAMER_STATE_DIR='{st}'
export DREAMER_FORBID_DEFAULT_TMUX=1 DREAMER_DAEMON='{daemon}'
exec /bin/sh -c "exec $3"
"#,
            rt = far_root.join("rt").display(),
            st = far_root.join("st").display(),
            daemon = Cli::daemon().display(),
        ),
    )
    .expect("stand-in ssh");
    std::fs::set_permissions(
        r("ssh"),
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .expect("chmod");
    std::fs::create_dir_all(r("config")).expect("config dir");
    std::fs::write(
        r("config/hosts.yaml"),
        format!(
            "hosts:\n  - name: devbox\n    destination: devbox\n    dream: '{}'\n    tmux: '{}'\n    tmux_socket: '{}'\n",
            DREAM,
            tmux_program().display(),
            far.socket()
        ),
    )
    .expect("hosts.yaml");
    cli.ok(&["ensure-running"]);
    cli.ok(&["hosts", "connect", "devbox"]);

    let mut m = Mcp::start(cli.mcp(&[]));
    let hosts = m.call("list_hosts", serde_json::json!({}));
    assert_ne!(hosts["isError"], true, "{hosts}");
    assert!(hosts.to_string().contains("devbox"), "{hosts}");

    let mut ids = Vec::new();
    for (host, code) in [(None, 0), (Some("devbox"), 3)] {
        let started = m.call(
            "start_job",
            serde_json::json!({
                "argv": ["sh", "-c", format!("exit {code}")],
                "host": host,
            }),
        );
        assert_ne!(started["isError"], true, "{started}");
        let id = started["structuredContent"]["id"]
            .as_str()
            .expect("job id")
            .to_owned();
        ids.push((host, id, code));
    }
    for (host, id, code) in ids {
        let deadline = Instant::now() + Duration::from_secs(20);
        let job = loop {
            let j = m.call("check_job", serde_json::json!({ "id": id, "host": host }));
            assert_ne!(j["isError"], true, "{j}");
            if j["structuredContent"]["state"] != "running" {
                break j;
            }
            assert!(Instant::now() < deadline, "job never ended: {j}");
            std::thread::sleep(Duration::from_millis(100));
        };
        let s = &job["structuredContent"];
        assert_eq!(s["host"].as_str(), host, "{job}");
        if code == 0 {
            assert_eq!(s["state"], "succeeded", "{job}");
        } else {
            assert_eq!(s["state"], "failed", "{job}");
            assert_eq!(s["exit_code"], code, "{job}");
        }
    }
    // The far host's jobs, listed there.
    let far_jobs = m.call("list_jobs", serde_json::json!({ "host": "devbox" }));
    assert_ne!(far_jobs["isError"], true, "{far_jobs}");
    assert_eq!(
        far_jobs["structuredContent"]["host"], "devbox",
        "{far_jobs}"
    );
    assert_eq!(
        far_jobs["structuredContent"]["jobs"][0]["exit_code"], 3,
        "{far_jobs}"
    );
    // A host that is not connected is a tool error naming it.
    let nowhere = m.call("list_panes", serde_json::json!({ "host": "nowhere" }));
    assert_eq!(nowhere["isError"], true, "{nowhere}");
    assert!(nowhere.to_string().contains("nowhere"), "{nowhere}");
}

/// The small-app builder: A generated monitor package is
/// checked, previewed from its fixtures with no daemon, installed, and launched in a real
/// tmux pane with the grant it declares, where it follows live data with
/// no GUI. A broken version is refused and changes nothing.
/// An app installed before ids and versions were checked still runs;
/// installing needs a semantic version, a `<namespace>.<name>` id, and a
/// Dreamer at least as new as the app's `[package] dreamer`.
#[test]
fn app_identity_is_checked_at_install_and_older_installs_still_launch() {
    let cli = Cli::new();
    let manifest = |id: &str, version: &str, package: &str| {
        format!(
            "schema_version = 1\nid = \"{id}\"\nversion = \"{version}\"\ntitle = \"Old\"\ncapabilities = [\"tmux.topology\"]\n{package}\n[data.p]\nmethod = \"tmux.topology\"\npath = \"panes\"\n\n[view]\ntype = \"list\"\nsource = \"p\"\nfield = \"id\"\n"
        )
    };
    // As installed by an earlier Dreamer.
    let old = cli.root.join("config/apps/old");
    std::fs::create_dir_all(&old).expect("old");
    std::fs::write(old.join("app.toml"), manifest("old", "1", "")).expect("old manifest");
    let checked = cli.run(&["app", "check", &old.display().to_string()]);
    let said = String::from_utf8_lossy(&checked.stderr);
    assert!(
        !checked.status.success()
            && said.contains("not a semantic version")
            && said.contains("\"local.old\""),
        "{checked:?}"
    );
    let listed = String::from_utf8_lossy(&cli.run(&["app", "list"]).stdout).into_owned();
    assert!(listed.contains("old  old 1  Old  (needs a fix"), "{listed}");
    let out = cli.ok(&["app", "launch", "old"]);
    let (pane, _) = launched(&out);
    cli.wait_pane(&pane, "[live]");

    // A copy to install: refused until its identity is fixed.
    let pkg = cli.root.join("pkg");
    std::fs::create_dir_all(&pkg).expect("pkg");
    let path = pkg.display().to_string();
    std::fs::write(pkg.join("app.toml"), manifest("old", "1", "")).expect("pkg manifest");
    assert!(!cli.run(&["app", "install", &path]).status.success());
    let newer = "[package]\ndreamer = \">=99.0\"\n";
    std::fs::write(pkg.join("app.toml"), manifest("local.old", "0.2.0", newer))
        .expect("pkg manifest");
    let refused = cli.run(&["app", "install", &path]);
    let said = String::from_utf8_lossy(&refused.stderr);
    assert!(
        !refused.status.success()
            && said.contains("needs Dreamer >=99.0")
            && said.contains(&format!("this is Dreamer {}", env!("CARGO_PKG_VERSION"))),
        "{refused:?}"
    );
    std::fs::write(
        pkg.join("app.toml"),
        manifest("local.old", "0.2.0", "[package]\nlicense = \"MIT\"\n"),
    )
    .expect("pkg manifest");
    let installed = cli.run(&["app", "install", &path]);
    assert!(installed.status.success(), "{installed:?}");
}

/// `dream app pack` writes the same package twice; `install FILE`
/// installs what it wrote.
#[test]
fn a_packed_app_has_one_hash_and_installs_from_its_file() {
    let cli = Cli::new();
    let pkg = cli.root.join("panes");
    std::fs::create_dir_all(pkg.join(".git")).expect("pkg");
    std::fs::write(
        pkg.join("app.toml"),
        "schema_version = 1\nid = \"local.panes\"\nversion = \"0.3.0\"\ntitle = \"Panes\"\ncapabilities = [\"tmux.topology\"]\n\n[package]\nlicense = \"MIT\"\n\n[data.p]\nmethod = \"tmux.topology\"\npath = \"panes\"\n\n[view]\ntype = \"list\"\nsource = \"p\"\nfield = \"id\"\n",
    )
    .expect("manifest");
    std::fs::write(pkg.join(".git/HEAD"), "private\n").expect("dot");
    let path = pkg.display().to_string();
    let pack = |to: &str| {
        let out = cli.run(&["app", "pack", &path, "-o", to, "--json"]);
        assert!(out.status.success(), "{out:?}");
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
        v["sha256"].as_str().expect("sha256").to_owned()
    };
    let one = cli.root.join("one.dreamerapp").display().to_string();
    let first = pack(&one);
    assert_eq!(
        first,
        pack(&cli.root.join("two.dreamerapp").display().to_string())
    );
    let bytes = std::fs::read(&one).expect("package");
    assert!(
        !bytes.windows(7).any(|w| w == b"private"),
        "dot folders stay out"
    );

    let installed = cli.run(&["app", "install", &one]);
    let said = String::from_utf8_lossy(&installed.stdout);
    assert!(
        installed.status.success() && said.contains(&first) && said.contains("local.panes 0.3.0"),
        "{installed:?}"
    );
    let apps = cli.root.join("config/apps");
    assert!(apps.join("local.panes/app.toml").is_file());
    let left: Vec<_> = std::fs::read_dir(&apps)
        .expect("apps")
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(".unpack"))
        .collect();
    assert!(left.is_empty(), "{left:?}");

    // A package changed after packing is refused.
    let mut broken = bytes.clone();
    broken[0] = b'/';
    let bad = cli.root.join("bad.dreamerapp");
    std::fs::write(&bad, broken).expect("bad");
    assert!(
        !cli.run(&["app", "install", &bad.display().to_string()])
            .status
            .success()
    );
}

/// Installing records the version in the registry and its package under
/// `packages/`; the folder under `apps/` is rebuilt from the package.
#[test]
fn installs_are_recorded_in_the_registry_and_rebuilt_from_their_package() {
    let cli = Cli::new();
    let config = cli.root.join("config");
    let manifest = |version: &str, title: &str| {
        format!(
            "schema_version = 1\nid = \"me.windows\"\nversion = \"{version}\"\ntitle = \"{title}\"\ncapabilities = [\"tmux.topology\"]\n\n[package]\nlicense = \"MIT\"\n\n[data.p]\nmethod = \"tmux.topology\"\npath = \"panes\"\n\n[view]\ntype = \"list\"\nsource = \"p\"\nfield = \"id\"\n"
        )
    };
    let pkg = cli.root.join("windows");
    std::fs::create_dir_all(&pkg).expect("pkg");
    let path = pkg.display().to_string();
    let install = |args: &[&str]| {
        let mut all = vec!["app", "install"];
        all.extend_from_slice(args);
        let out = cli.run(&all);
        (
            out.status.success(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        )
    };
    let installed_title = || {
        std::fs::read_to_string(config.join("apps/me.windows/app.toml"))
            .expect("installed")
            .lines()
            .find(|l| l.starts_with("title"))
            .map(str::to_owned)
            .unwrap_or_default()
    };

    // An app installed by an earlier Dreamer is recorded on the first run.
    let old = config.join("apps/old");
    std::fs::create_dir_all(&old).expect("old");
    std::fs::write(
        old.join("app.toml"),
        manifest("1", "Old").replace("me.windows", "old"),
    )
    .expect("old manifest");

    std::fs::write(pkg.join("app.toml"), manifest("0.1.0", "One")).expect("manifest");
    let (ok, said) = install(&[&path]);
    assert!(ok && said.contains("recorded me.windows 0.1.0"), "{said}");
    let index = std::fs::read_to_string(cli.root.join("data/registry/index/me/windows.json"))
        .expect("index");
    let line: serde_json::Value =
        serde_json::from_str(index.lines().next().expect("a line")).expect("json");
    assert_eq!(line["version"], "0.1.0");
    assert_eq!(line["source"], "local");
    assert_eq!(line["yanked"], false);
    assert_eq!(line["capabilities"], serde_json::json!(["tmux.topology"]));
    let first = line["sha256"].as_str().expect("sha").to_owned();
    assert!(
        cli.root
            .join(format!("data/registry/packages/{first}.dreamerapp"))
            .is_file()
    );
    let package = config.join("packages/me.windows.dreamerapp");
    assert!(package.is_file() && config.join("packages/old.dreamerapp").is_file());
    let old_index = std::fs::read_to_string(cli.root.join("data/registry/index/local/old.json"))
        .expect("old recorded");
    assert!(old_index.contains("\"0.0.0-migrated\""), "{old_index}");

    // The same version with other files: refused, naming both hashes.
    std::fs::write(pkg.join("app.toml"), manifest("0.1.0", "Changed")).expect("manifest");
    let (ok, said) = install(&[&path]);
    assert!(
        !ok && said.contains(&first) && said.contains("raise `version`"),
        "{said}"
    );
    assert_eq!(installed_title(), "title = \"One\"");

    // Work in progress: --dev versions rise.
    let (ok, said) = install(&[&path, "--dev"]);
    assert!(ok && said.contains("me.windows 0.1.0-dev.1"), "{said}");
    std::fs::write(pkg.join("app.toml"), manifest("0.1.0", "Changed again")).expect("manifest");
    let (ok, said) = install(&[&path, "--dev"]);
    assert!(ok && said.contains("me.windows 0.1.0-dev.2"), "{said}");
    // The list shows the version it was recorded as, as `versions` and
    // `info` do, not the manifest's.
    let listed = String::from_utf8_lossy(&cli.run(&["app", "list"]).stdout).into_owned();
    assert!(
        listed.contains("me.windows 0.1.0-dev.2  Changed again"),
        "{listed}"
    );

    // An earlier version, from the registry.
    let (ok, said) = install(&["me.windows@0.1.0"]);
    assert!(ok && said.contains(&first), "{said}");
    assert_eq!(installed_title(), "title = \"One\"");
    // Without a version: the highest (a dev version comes before its
    // release).
    let (ok, said) = install(&["me.windows@0.1.0-dev.2"]);
    assert!(ok, "{said}");
    assert_eq!(installed_title(), "title = \"Changed again\"");
    let (ok, said) = install(&["me.windows"]);
    assert!(
        ok && said.contains("me.windows 0.1.0 from the registry"),
        "{said}"
    );

    // A hand edit is reported, and put back by a sync.
    let edited = config.join("apps/me.windows/app.toml");
    std::fs::write(&edited, manifest("0.1.0", "By hand")).expect("edit");
    let listed = String::from_utf8_lossy(&cli.run(&["app", "list"]).stdout).into_owned();
    assert!(
        listed.contains("me.windows") && listed.contains("(edited"),
        "{listed}"
    );
    assert!(cli.run(&["app", "sync"]).status.success());
    assert_eq!(installed_title(), "title = \"One\"");
    assert!(config.join("apps/.edited-me.windows/app.toml").is_file());

    // A deleted folder comes back when the daemon starts.
    std::fs::remove_dir_all(config.join("apps/me.windows")).expect("rm");
    cli.topology();
    let deadline = Instant::now() + Duration::from_secs(20);
    while !edited.is_file() {
        assert!(
            Instant::now() < deadline,
            "the app was never unpacked again"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(installed_title(), "title = \"One\"");
}

#[test]
fn a_generated_monitor_package_is_built_installed_and_runs_in_a_pane() {
    let cli = Cli::new();
    let pkg = cli.root.join("jobs-monitor");
    std::fs::create_dir_all(pkg.join("fixtures")).expect("package");
    let manifest = r#"schema_version = 1
id = "local.jobs-monitor"
version = "0.1.0"
title = "Jobs"
capabilities = ["jobs.list"]
all_panes = true                # job events are about the jobs' panes

[data.jobs]
method = "jobs.list"
path = "jobs"
events = ["jobs.state"]

[view]
type = "table"
source = "jobs"
row_key = "id"
columns = ["argv", "state"]
"#;
    std::fs::write(pkg.join("app.toml"), manifest).expect("manifest");
    std::fs::write(
        pkg.join("fixtures/jobs.json"),
        r#"{"jobs":[{"id":"a","argv":["fixture-build"],"state":"running"}]}"#,
    )
    .expect("fixture");
    let path = pkg.display().to_string();
    let checked = cli.run(&["app", "check", &path]);
    assert!(checked.status.success(), "{checked:?}");
    let said = String::from_utf8_lossy(&checked.stdout);
    assert!(said.contains("needs jobs.list, events.subscribe"), "{said}");
    let preview = cli.run(&["app", "preview", &path, "--size", "60x8"]);
    let drawn = String::from_utf8_lossy(&preview.stdout);
    assert!(
        preview.status.success() && drawn.contains("fixture-build") && drawn.contains("preview"),
        "{preview:?}"
    );
    let installed = cli.run(&["app", "install", &path]);
    assert!(installed.status.success(), "{installed:?}");

    // A broken update: refused, and the installed version is untouched.
    let broken = cli.root.join("broken");
    std::fs::create_dir_all(&broken).expect("broken");
    std::fs::write(
        broken.join("app.toml"),
        manifest.replace("type = \"table\"", "type = \"tabel\""),
    )
    .expect("broken manifest");
    let refused = cli.run(&[
        "app",
        "install",
        &broken.display().to_string(),
        "--name",
        "local.jobs-monitor",
    ]);
    assert!(!refused.status.success(), "{refused:?}");
    let installed = cli.root.join("config/apps/local.jobs-monitor/app.toml");
    assert_eq!(
        std::fs::read_to_string(&installed).expect("installed"),
        manifest
    );
    // The same files again are the same version.
    let again = cli.run(&["app", "install", &path]);
    assert!(again.status.success(), "{again:?}");
    let listed = cli.run(&["app", "list"]);
    assert!(
        String::from_utf8_lossy(&listed.stdout).contains("local.jobs-monitor 0.1.0  Jobs"),
        "{listed:?}"
    );

    let out = cli.ok(&["app", "launch", "local.jobs-monitor"]);
    let (pane, _) = launched(&out);
    cli.wait_pane(&pane, "[live]");
    // Live data, followed by events: a job started now shows up.
    cli.ok(&["jobs", "start", "--", "/bin/sh", "-c", "echo from-the-test"]);
    let shown = cli.wait_pane(&pane, "from-the-test");
    assert!(
        !shown.contains("fixture-build"),
        "fixtures are for previews:\n{shown}"
    );
    cli.wait_pane(&pane, "succeeded");
}

/// `dream agents open`: the configured harness beside a pane, a named
/// one in a new window, more than one at a time; `dream ls` lists them as
/// ordinary panes.
#[test]
fn dream_agents_open_starts_a_harness_in_a_pane_or_a_new_window() {
    let cli = Cli::new();
    std::fs::create_dir_all(cli.root.join("config")).expect("config");
    std::fs::write(
        cli.root.join("config/dreamer.yaml"),
        "agents:\n  default: claude\n  claude:\n    command: ['/bin/sh', '-c', 'echo PANE''''HARNESS; exec sleep 600']\n  codex:\n    command: ['/bin/sh', '-c', 'echo WINDOW''''HARNESS; exec sleep 600']\n",
    )
    .expect("settings");
    let first = cli
        .tmux
        .format("main:", "#{pane_id}")
        .expect("pane")
        .trim()
        .to_owned();
    let beside = cli.ok(&["agents", "open", "--pane", &first]);
    let beside = beside.trim();
    assert!(beside.starts_with('%') && beside != first, "{beside}");
    cli.wait_for_text(beside, "PANEHARNESS");
    let window = |pane: &str| cli.tmux.format(pane, "#{window_id}").expect("window");
    assert_eq!(window(beside), window(&first));

    let opened: serde_json::Value = serde_json::from_str(&cli.ok(&[
        "agents",
        "open",
        "--session",
        "main",
        "--harness",
        "codex",
        "--json",
    ]))
    .expect("json");
    assert_eq!(opened["harness"], "codex");
    let other = format!("%{}", opened["pane"].as_u64().expect("pane"));
    cli.wait_for_text(&other, "WINDOWHARNESS");
    assert_ne!(window(&other), window(&first));

    let ls = cli.ok(&["ls"]);
    assert!(!ls.contains("drawer"), "{ls}");
    assert!(ls.contains(beside) && ls.contains(&other), "{ls}");

    // A pane and a session at once is refused before anything opens.
    let both = cli.on_tmux(&["agents", "open", "--pane", &first, "--session", "main"]);
    assert!(!both.status.success());
    let why = String::from_utf8_lossy(&both.stderr);
    assert!(why.contains("exclusive"), "{why}");
}

/// A harness that cannot start still gets its pane, which says why; the
/// command prints the pane and fails, so a script can tell.
#[test]
fn dream_agents_open_fails_when_the_harness_did_not_start() {
    let cli = Cli::new();
    std::fs::create_dir_all(cli.root.join("config")).expect("config");
    std::fs::write(
        cli.root.join("config/dreamer.yaml"),
        "agents:\n  default: codex\n",
    )
    .expect("settings");
    let first = cli
        .tmux
        .format("main:", "#{pane_id}")
        .expect("pane")
        .trim()
        .to_owned();
    // The daemon starts with a PATH that has no `codex` on it.
    let program = tmux_program().display().to_string();
    let open = |more: &[&str]| {
        let mut args = vec!["agents", "open", "--pane", &first];
        args.extend_from_slice(more);
        args.extend_from_slice(&["-L", cli.tmux.socket(), "--tmux", &program]);
        cli.run_as(&args, &[("PATH", std::path::Path::new("/usr/bin:/bin"))])
    };
    let out = open(&[]);
    let pane = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    let why = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(!out.status.success(), "{pane}{why}");
    assert!(pane.starts_with('%') && pane != first, "{pane}{why}");
    assert!(
        why.contains("the harness did not start: `codex` is not on PATH"),
        "{why}"
    );
    cli.wait_for_text(&pane, "is not on PATH");

    let out = open(&["--json"]);
    assert!(!out.status.success(), "{out:?}");
    let said: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
    assert!(
        said["problem"]
            .as_str()
            .is_some_and(|p| p.contains("codex")),
        "{said}"
    );
}

/// `dream memory` with `provider: files`: what it remembers is a plain
/// file in the project, a person's edit is what it shows next, and forget
/// takes the file.
#[test]
fn dream_memory_keeps_plain_files_a_person_can_edit() {
    let cli = Cli::new();
    std::fs::create_dir_all(cli.root.join("config")).expect("config");
    std::fs::write(
        cli.root.join("config/dreamer.yaml"),
        "memory:\n  provider: files\n",
    )
    .expect("settings");
    let project = cli.root.join("work/app");
    std::fs::create_dir_all(project.join(".git")).expect("project");
    let cwd = project.display().to_string();
    let out = cli.ok(&[
        "memory",
        "remember",
        "--kind",
        "feedback",
        "--scope",
        "project",
        "--cwd",
        &cwd,
        "--title",
        "Small commits",
        "--",
        "Keep",
        "commits",
        "small",
    ]);
    assert!(out.starts_with("remembered project/small-commits"), "{out}");
    let file = project.join(".dreamer/memory/small-commits.md");
    let text = std::fs::read_to_string(&file).expect("file");
    assert!(text.starts_with("---\nname: Small commits\n"), "{text}");
    assert!(text.ends_with("---\n\nKeep commits small\n"), "{text}");
    std::fs::write(
        &file,
        text.replace("Keep commits small", "Keep commits tiny"),
    )
    .expect("edit");

    let list: serde_json::Value =
        serde_json::from_str(&cli.ok(&["memory", "list", "--cwd", &cwd, "--json"])).expect("json");
    assert_eq!(list["items"][0]["id"], "project/small-commits");
    assert_eq!(list["items"][0]["kind"], "feedback");
    assert_eq!(list["items"][0]["text"], "Keep commits tiny");
    let recalled = cli.ok(&["memory", "recall", "tiny", "--cwd", &cwd]);
    assert!(recalled.contains("Keep commits tiny"), "{recalled}");
    assert!(
        cli.ok(&["memory", "recall", "tiny", "--cwd", &cwd, "--scope", "user"])
            .contains("nothing recalled")
    );

    cli.ok(&["memory", "forget", "project/small-commits", "--cwd", &cwd]);
    assert!(!file.exists());
    let index = std::fs::read_to_string(project.join(".dreamer/memory/MEMORY.md")).expect("index");
    assert_eq!(index, "");
    let out = cli.on_tmux(&["memory", "get", "project/small-commits", "--cwd", &cwd]);
    assert!(!out.status.success());
}

#[test]
fn app_check_reports_type_mistakes_in_an_app_ts_with_their_places() {
    let root = PathBuf::from(format!("/tmp/drm-cli-types-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let _scratch = support::Scratch(root.clone());
    let pkg = root.join("panes");
    std::fs::create_dir_all(&pkg).expect("package");
    std::fs::write(
        pkg.join("app.toml"),
        "schema_version = 2\nid = \"local.panes\"\nversion = \"0.1.0\"\ntitle = \"Panes\"\n\
         capabilities = [\"tmux.topology\", \"terminal.read\"]\nall_panes = true\n\n\
         [script]\nsource = \"app.ts\"\n",
    )
    .expect("manifest");
    let good = "import { app, ui, dreamer } from \"dreamer\";\n\
                app({\n\
                \x20 async load() {\n\
                \x20   const t = await dreamer.tmux.topology();\n\
                \x20   return await dreamer.terminal.read({ pane: 1 });\n\
                \x20 },\n\
                \x20 view: () => ui.text(\"panes\"),\n\
                });\n";
    let bad = good
        .replace("tmux.topology()", "tmux.topolgy()")
        .replace("pane: 1", "pane: \"1\"");
    // Checking starts no daemon; the guards are there in case it would.
    let dream = |args: &[&str]| {
        Command::new(DREAM)
            .args(args)
            .env("DREAMER_RUNTIME_DIR", root.join("rt"))
            .env("DREAMER_STATE_DIR", root.join("st"))
            .env("DREAMER_CONFIG_DIR", root.join("config"))
            .env("DREAMER_FORBID_DEFAULT_TMUX", "1")
            .output()
            .expect("dream")
    };
    let path = pkg.display().to_string();

    std::fs::write(pkg.join("app.ts"), &bad).expect("app.ts");
    let out = dream(&["app", "check", &path, "--json"]);
    assert!(!out.status.success(), "{out:?}");
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(v["ok"], false, "{v}");
    let problems = v["problems"].as_array().expect("problems");
    assert_eq!(problems.len(), 2, "{v}");
    let at = |p: &serde_json::Value| {
        (
            p["file"].as_str().unwrap_or_default().to_owned(),
            p["line"].as_u64().unwrap_or_default(),
            p["column"].as_u64().unwrap_or_default(),
        )
    };
    assert_eq!(at(&problems[0]), ("app.ts".into(), 4, 34), "{v}");
    let said = problems[0]["message"].as_str().unwrap_or_default();
    assert!(
        said.contains("dreamer.tmux.topolgy") && said.contains("`topology`"),
        "{said}"
    );
    assert_eq!(at(&problems[1]), ("app.ts".into(), 5, 48), "{v}");
    let said = problems[1]["message"].as_str().unwrap_or_default();
    assert!(
        said.contains("`pane`") && said.contains("not a string"),
        "{said}"
    );

    // Plain output names the same places.
    let out = dream(&["app", "check", &path]);
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{out:?}");
    assert!(
        text.contains("app.ts:4:34: ") && text.contains("app.ts:5:48: "),
        "{text}"
    );

    std::fs::write(pkg.join("app.ts"), good).expect("app.ts");
    let out = dream(&["app", "check", &path, "--json"]);
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(v["problems"], serde_json::json!([]), "{v}");
    assert_eq!(v["ok"], true, "{v}");

    // The declarations an editor reads.
    assert!(dream(&["app", "types", &path]).status.success());
    let dts = std::fs::read_to_string(pkg.join("types/dreamer.d.ts")).expect("d.ts");
    assert!(dts.contains("topology(params?: In<TopologyParams>): Promise<Topology>;"));
    assert!(pkg.join("tsconfig.json").is_file());
}

#[test]
fn each_template_checks_previews_and_passes_its_test_straight_after_new() {
    let root = PathBuf::from(format!("/tmp/drm-cli-new-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let _scratch = support::Scratch(root.clone());
    std::fs::create_dir_all(&root).expect("root");
    // None of this starts a daemon; the guards are there in case it would.
    let dream = |args: &[&str]| {
        Command::new(DREAM)
            .args(args)
            .env("DREAMER_RUNTIME_DIR", root.join("rt"))
            .env("DREAMER_STATE_DIR", root.join("st"))
            .env("DREAMER_CONFIG_DIR", root.join("config"))
            .env("DREAMER_FORBID_DEFAULT_TMUX", "1")
            .output()
            .expect("dream")
    };
    let said = |o: &Output| {
        format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        )
    };
    for (template, shows) in [
        ("table", "cargo"),
        ("form", "Rename a Window"),
        ("monitor", "Memory 18.2 of 24.0 GiB"),
        ("browse", "Panes (3)"),
        ("chat", "Type a message"),
        ("window", "count 0"),
    ] {
        let dir = root.join(template);
        let path = dir.display().to_string();
        let name = format!("my-{template}");
        let made = dream(&["app", "new", &name, "--template", template, "--dir", &path]);
        assert!(made.status.success(), "{template}: {}", said(&made));
        assert!(dir.join("types/dreamer.d.ts").is_file());
        let checked = dream(&["app", "check", &path]);
        assert!(checked.status.success(), "{template}: {}", said(&checked));
        assert!(said(&checked).contains(&format!("local.my-{template}")));
        let preview = dream(&["app", "preview", &path, "--text"]);
        assert!(
            preview.status.success() && said(&preview).contains(shows),
            "{template}: {}",
            said(&preview)
        );
        let tested = dream(&["app", "test", &path]);
        assert!(tested.status.success(), "{template}: {}", said(&tested));
        assert!(said(&tested).starts_with("ok: "), "{}", said(&tested));
        // A template is what apps are written from: it follows the design
        // guide, so the check has no advice for it.
        assert!(!said(&checked).contains("advice:"), "{}", said(&checked));
    }

    // Design advice: the check names what the guide would change, by the
    // node's key, and still passes. Here the monitor's chart loses its
    // title and gains a button that does not say what it does.
    let monitor = root.join("monitor");
    let path = monitor.display().to_string();
    let source = std::fs::read_to_string(monitor.join("app.ts")).expect("app.ts");
    assert!(source.contains("            title: \"CPU\",\n"));
    std::fs::write(
        monitor.join("app.ts"),
        source.replace("            title: \"CPU\",\n", "").replace(
            "          ui.chart({",
            "          ui.button({ key: \"go\", label: \"OK\" }),\n          ui.chart({",
        ),
    )
    .expect("app.ts");
    let advised = dream(&["app", "check", &path]);
    assert!(advised.status.success(), "{}", said(&advised));
    assert!(
        said(&advised).contains("advice: `trend`: a chart with no `title`")
            && said(&advised).contains("advice: `go`: the button `OK` does not say what it does"),
        "{}",
        said(&advised)
    );
    let json = dream(&["app", "check", &path, "--json"]);
    let v: serde_json::Value = serde_json::from_slice(&json.stdout).expect("json");
    assert_eq!(v["ok"], true, "{v}");
    let nodes: Vec<&str> = v["advice"]
        .as_array()
        .expect("advice")
        .iter()
        .filter_map(|a| a["node"].as_str())
        .collect();
    assert_eq!(nodes, ["go", "trend"], "{v}");

    // The window template is a window app: its layout is there and
    // checked, and its second view is previewed by name.
    let window = root.join("window");
    assert!(window.join("window.yaml").is_file());
    let path = window.display().to_string();
    let pad = dream(&["app", "preview", &path, "--text", "--view", "pad"]);
    assert!(
        pad.status.success() && said(&pad).contains("Add one"),
        "{}",
        said(&pad)
    );
    std::fs::write(
        window.join("window.yaml"),
        "panes:\n  - view: main\n  - roll: work\n",
    )
    .expect("window.yaml");
    let bad = dream(&["app", "check", &path]);
    assert!(
        !bad.status.success() && said(&bad).contains("window.yaml:3"),
        "{}",
        said(&bad)
    );

    // The examples in the source tree pass the same three, as written:
    // copies are checked, so nothing is built into the tree.
    let examples = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/apps");
    for (example, view, shows) in [
        ("charts", None, "train"),
        ("usage", None, "memory 27.0 of 36.0 GiB"),
        ("train-monitor", Some("charts"), "run 2"),
    ] {
        let dir = root.join(format!("example-{example}"));
        std::fs::create_dir_all(dir.join("fixtures/expect")).expect("dir");
        for sub in ["", "fixtures", "fixtures/expect"] {
            for e in std::fs::read_dir(examples.join(example).join(sub))
                .unwrap_or_else(|e| panic!("{example}/{sub}: {e}"))
                .flatten()
            {
                if e.path().is_file() {
                    std::fs::copy(e.path(), dir.join(sub).join(e.file_name())).expect("copy");
                }
            }
        }
        let path = dir.display().to_string();
        let checked = dream(&["app", "check", &path]);
        assert!(checked.status.success(), "{example}: {}", said(&checked));
        let mut args = vec!["app", "preview", &path, "--text", "--size", "80x24"];
        if let Some(v) = view {
            args.extend(["--view", v]);
        }
        let preview = dream(&args);
        assert!(
            preview.status.success() && said(&preview).contains(shows),
            "{example}: {}",
            said(&preview)
        );
        let tested = dream(&["app", "test", &path]);
        assert!(tested.status.success(), "{example}: {}", said(&tested));
    }

    // The table's test walks to the second row and presses Enter, whose
    // call is answered from fixtures/calls.json.
    let table = root.join("table");
    let last = std::fs::read_to_string(table.join("fixtures/expect/002.txt")).expect("expect");
    assert!(
        last.contains("selected %2") && last.contains("--- panes: row 2 selected"),
        "{last}"
    );

    // A deliberately broken expectation fails with the rows that differ.
    let broken = last.replace("selected %2", "selected %3");
    std::fs::write(table.join("fixtures/expect/002.txt"), &broken).expect("break");
    let path = table.display().to_string();
    let failed = dream(&["app", "test", &path]);
    let text = said(&failed);
    assert!(!failed.status.success(), "{text}");
    assert!(
        text.contains(r#"after event 2 {"kind":"key","key":"Enter"}"#)
            && text.contains("- selected %3")
            && text.contains("+ selected %2")
            && text.contains("1 of 3 screens differ"),
        "{text}"
    );
    // --update records what it draws now, and the test passes again.
    assert!(dream(&["app", "test", &path, "--update"]).status.success());
    assert!(dream(&["app", "test", &path]).status.success());

    // There is no plain web template yet: said, not faked.
    let web_dir = root.join("web");
    let web = dream(&[
        "app",
        "new",
        "site",
        "--template",
        "web",
        "--dir",
        &web_dir.display().to_string(),
    ]);
    assert!(!web.status.success() && said(&web).contains("no plain web template"));
    assert!(!web_dir.exists());

    // The Rust page template writes a package that says it is not built
    // yet, and how to build it; nothing is built for it here.
    let rust_dir = root.join("rust");
    let rust = rust_dir.display().to_string();
    let made = dream(&[
        "app",
        "new",
        "my-view",
        "--template",
        "web-rust",
        "--dir",
        &rust,
    ]);
    assert!(made.status.success(), "{}", said(&made));
    let cargo = std::fs::read_to_string(rust_dir.join("wasm/Cargo.toml")).expect("Cargo.toml");
    assert!(cargo.contains("name = \"my-view\"") && cargo.contains("crate-type = [\"cdylib\"]"));
    let page = std::fs::read_to_string(rust_dir.join("web/index.html")).expect("index.html");
    assert!(page.contains("from \"./pkg/my_view.js\""), "{page}");
    let unbuilt = dream(&["app", "check", &rust]);
    assert!(
        !unbuilt.status.success()
            && said(&unbuilt).contains("build: web/pkg is not built yet; run `dream app build "),
        "{}",
        said(&unbuilt)
    );
}

/// A page written in Rust, from the template to a built package, with
/// stand-ins for `rustc`, `cargo` and `wasm-bindgen` so that nothing is
/// compiled or fetched: the build names what is missing and installs
/// nothing, records what it built, and `check` and `pack` refuse built
/// files that are not the sources' any more. `check` says what isolated
/// pages give up when the package also reaches other origins.
#[cfg(unix)]
#[test]
fn a_rust_page_is_built_with_the_tools_there_are_and_checked_against_its_sources() {
    use std::os::unix::fs::PermissionsExt as _;
    let root = std::env::temp_dir().join(format!("drm-cli-rust-page-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let _scratch = support::Scratch(root.clone());
    let tools = root.join("tools");
    std::fs::create_dir_all(&tools).expect("tools");
    let tool = |name: &str, script: &str| {
        let file = tools.join(name);
        std::fs::write(&file, format!("#!/bin/sh\n{script}")).expect("tool");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).expect("mode");
    };
    let dream = |args: &[&str]| {
        Command::new(DREAM)
            .args(args)
            .env("PATH", format!("{}:/usr/bin:/bin", tools.display()))
            .env("TOOLS", &tools)
            .env_remove("DREAMER_WASM_BINDGEN")
            .env("DREAMER_RUNTIME_DIR", root.join("rt"))
            .env("DREAMER_STATE_DIR", root.join("st"))
            .env("DREAMER_CONFIG_DIR", root.join("config"))
            .env("DREAMER_FORBID_DEFAULT_TMUX", "1")
            .output()
            .expect("dream")
    };
    let said = |o: &Output| {
        format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        )
    };
    let dir = root.join("app");
    let path = dir.display().to_string();
    let made = dream(&[
        "app",
        "new",
        "my-view",
        "--template",
        "web-rust",
        "--dir",
        &path,
    ]);
    assert!(made.status.success(), "{}", said(&made));
    // The bridge comes with it, as a module of the crate.
    let bridge = dir.join("wasm/src/dreamer.rs");
    let module = std::fs::read_to_string(&bridge).expect("dreamer.rs");
    assert!(
        module.contains("pub mod tmux {") && module.contains("pub async fn topology("),
        "the bridge has no tmux::topology"
    );
    let lib = std::fs::read_to_string(dir.join("wasm/src/lib.rs")).expect("lib.rs");
    assert!(
        lib.contains("mod dreamer;") && lib.contains("dreamer::tmux::topology("),
        "{lib}"
    );
    // `dream app types` writes it again, and no TypeScript beside it.
    std::fs::remove_file(&bridge).expect("remove");
    let typed = dream(&["app", "types", &path]);
    assert!(
        typed.status.success() && said(&typed).contains("wasm/src/dreamer.rs"),
        "{}",
        said(&typed)
    );
    assert_eq!(
        std::fs::read_to_string(&bridge).expect("dreamer.rs"),
        module
    );
    assert!(!dir.join("types").exists());

    // No wasm target: said, with the command that adds it; cargo is not run.
    tool("rustc", "exit 1\n");
    tool("cargo", "echo ran >> \"$TOOLS/cargo-ran\"\nexit 1\n");
    let build = dream(&["app", "build", &path]);
    assert!(
        !build.status.success()
            && said(&build).contains("add it with `rustup target add wasm32-unknown-unknown`"),
        "{}",
        said(&build)
    );
    assert!(!tools.join("cargo-ran").exists());

    // The target is there and wasm-bindgen is not: cargo builds, and the
    // build stops with the version the crate needs.
    tool("rustc", "echo \"$TOOLS\"\n");
    tool(
        "cargo",
        "case \"$1\" in\n\
         build) mkdir -p target/wasm32-unknown-unknown/release\n\
         : > target/wasm32-unknown-unknown/release/my_view.wasm\n\
         printf 'version = 4\\n\\n[[package]]\\nname = \"wasm-bindgen\"\\nversion = \"0.2.130\"\\n' > Cargo.lock;;\n\
         metadata) printf '{\"target_directory\":\"%s/target\"}' \"$PWD\";;\n\
         *) echo \"$@\" >> \"$TOOLS/cargo-other\";;\n\
         esac\n",
    );
    let build = dream(&["app", "build", &path]);
    assert!(
        !build.status.success()
            && said(&build).contains("wasm-bindgen is not installed")
            && said(&build).contains("`cargo install wasm-bindgen-cli --version 0.2.130 --locked`"),
        "{}",
        said(&build)
    );

    // Another version of it is not the crate's.
    tool(
        "wasm-bindgen",
        "if [ \"$1\" = --version ]; then echo \"wasm-bindgen $(cat \"$TOOLS/version\")\"; exit 0; fi\n\
         mkdir -p \"$4\" && echo 'export default function init() {}' > \"$4/my_view.js\" && : > \"$4/my_view_bg.wasm\"\n",
    );
    std::fs::write(tools.join("version"), "0.2.131").expect("version");
    let build = dream(&["app", "build", &path]);
    assert!(
        !build.status.success()
            && said(&build)
                .contains("wasm-bindgen 0.2.131 is installed, and the crate uses 0.2.130"),
        "{}",
        said(&build)
    );
    assert!(!dir.join("web/pkg").exists(), "a refused build left files");

    // Both there: built into web/pkg, with the record of its sources.
    std::fs::write(tools.join("version"), "0.2.130").expect("version");
    let build = dream(&["app", "build", &path, "--json"]);
    assert!(build.status.success(), "{}", said(&build));
    let built: serde_json::Value = serde_json::from_slice(&build.stdout).expect("json");
    assert_eq!(built["out"], "web/pkg", "{built}");
    assert_eq!(built["wasm_bindgen"], "0.2.130", "{built}");
    assert!(dir.join("web/pkg/my_view.js").is_file());
    assert!(dir.join("web/pkg/dreamer-build.json").is_file());
    // Nothing was installed or fetched by the build itself.
    assert!(!tools.join("cargo-other").exists());
    let checked = dream(&["app", "check", &path]);
    assert!(
        checked.status.success() && !said(&checked).contains("advice:"),
        "{}",
        said(&checked)
    );

    // Isolated pages that also reach other origins: the check says what
    // that costs, and still passes.
    let manifest = dir.join("app.toml");
    let plain = std::fs::read_to_string(&manifest).expect("app.toml");
    assert!(plain.contains("[web]\n# isolated = true"), "{plain}");
    std::fs::write(
        &manifest,
        plain.replacen(
            "[web]\n# isolated = true",
            "[web]\nallow = [\"https://example.com\"]\nisolated = true",
            1,
        ),
    )
    .expect("app.toml");
    let checked = dream(&["app", "check", &path]);
    assert!(
        checked.status.success()
            && said(&checked)
                .contains("advice: web.isolated with web.allow (https://example.com): "),
        "{}",
        said(&checked)
    );
    std::fs::write(
        dir.join("web/help.html"),
        "<iframe src=\"https://example.com/\"></iframe>",
    )
    .expect("help.html");
    let checked = dream(&["app", "check", &path, "--json"]);
    let v: serde_json::Value = serde_json::from_slice(&checked.stdout).expect("json");
    let advice: Vec<&str> = v["advice"]
        .as_array()
        .expect("advice")
        .iter()
        .filter_map(|a| a["message"].as_str())
        .collect();
    assert!(
        v["ok"] == true
            && advice.len() == 2
            && advice[1].starts_with("web.isolated with a frame (web/help.html): "),
        "{v}"
    );
    std::fs::write(&manifest, &plain).expect("app.toml");
    std::fs::remove_file(dir.join("web/help.html")).expect("remove");

    // What changes how the crate builds is one of its sources: the built
    // files are no longer theirs, for check and for pack, until built again.
    std::fs::create_dir_all(dir.join("wasm/.cargo")).expect(".cargo");
    std::fs::write(
        dir.join("wasm/.cargo/config.toml"),
        "[build]\nrustflags = [\"-C\", \"target-feature=+simd128\"]\n",
    )
    .expect("config.toml");
    for command in ["check", "pack"] {
        let stale = dream(&["app", command, &path]);
        assert!(
            !stale.status.success()
                && said(&stale).contains(
                    "build: web/pkg was built from other sources than the crate has now; run `dream app build "
                ),
            "{command}: {}",
            said(&stale)
        );
    }
    let build = dream(&["app", "build", &path]);
    assert!(build.status.success(), "{}", said(&build));
    let checked = dream(&["app", "check", &path]);
    assert!(checked.status.success(), "{}", said(&checked));
}

#[test]
fn a_preview_pane_follows_saves_and_an_image_needs_a_desktop() {
    let cli = Cli::new();
    let dir = cli.root.join("demo");
    let path = dir.display().to_string();
    let made = cli.run(&["app", "new", "demo", "--template", "table", "--dir", &path]);
    assert!(made.status.success(), "{made:?}");
    let png = cli.root.join("demo.png");
    let png_path = png.display().to_string();
    let no_desktop = "no Dreamer window is running; --png needs one";
    // No daemon at all: no desktop either, and none is started for it.
    let out = cli.run(&["app", "preview", &path, "--png", &png_path]);
    assert!(
        !out.status.success() && String::from_utf8_lossy(&out.stderr).contains(no_desktop),
        "{out:?}"
    );
    assert!(!cli.root.join("rt/dreamerd.sock").exists());

    // A live preview in a new tmux window: the host draws the fixtures.
    let out = cli.ok(&["app", "preview", &path, "--open"]);
    assert!(out.contains("no Dreamer window is running"), "{out}");
    let pane = out
        .split_whitespace()
        .find(|w| w.starts_with('%'))
        .expect("pane")
        .trim_end_matches(';')
        .to_owned();
    cli.wait_pane(&pane, "cargo");
    cli.wait_pane(&pane, "preview from fixtures");

    // A save rebuilds the app and the pane follows.
    let ts = std::fs::read_to_string(dir.join("app.ts")).expect("app.ts");
    let saved = ts.replace("Enter selects the pane", "Saved once more");
    assert_ne!(ts, saved);
    std::fs::write(dir.join("app.ts"), &saved).expect("save");
    let at = Instant::now();
    let shown = cli.wait_pane(&pane, "Saved once more");
    println!("the preview pane followed the save in {:?}", at.elapsed());
    assert!(shown.contains("reloaded 1x"), "{shown}");
    // So does the tree the desktop draws from.
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let id: u32 = pane[1..].parse().expect("pane id");
    let tree = rt.block_on(async {
        let c = client::Client::connect(&cli.root.join("rt/dreamerd.sock"), "test")
            .await
            .expect("connect");
        match c
            .call(api::Request::AppsTree(api::AppTreeQuery {
                pane: id,
                after: 0,
                seq: 0,
                wait_ms: Some(0),
                view: String::new(),
                instance: String::new(),
            }))
            .await
            .expect("tree")
        {
            api::Response::AppsTree(t) => t,
            other => panic!("{other:?}"),
        }
    });
    assert_eq!(tree.app_id, "local.demo.preview");
    assert!(tree.tree.contains("Saved once more"), "{}", tree.tree);

    // A save that does not build says why and keeps the last good app.
    std::fs::write(dir.join("app.ts"), format!("{saved}\nlet b: = 3;\n")).expect("break");
    let shown = cli.wait_pane(&pane, "not built: app.ts:");
    assert!(shown.contains("cargo"), "{shown}");

    // A daemon with no desktop: still no image, and nothing written.
    let out = cli.on_tmux(&["app", "preview", &path, "--png", &png_path]);
    assert!(
        !out.status.success() && String::from_utf8_lossy(&out.stderr).contains(no_desktop),
        "{out:?}"
    );
    assert!(!png.exists());
}

#[test]
fn skills_install_writes_where_each_agent_looks_opencode_under_its_config_dir() {
    let root = PathBuf::from(format!("/tmp/drm-skills-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let _scratch = support::Scratch(root.clone());
    let home = root.join("home");
    let xdg = root.join("xdg");
    std::fs::create_dir_all(&home).expect("home");
    let dream = |args: &[&str], xdg: Option<&PathBuf>| {
        let mut c = Command::new(DREAM);
        c.args(args)
            .env("HOME", &home)
            .env_remove("XDG_CONFIG_HOME");
        if let Some(x) = xdg {
            c.env("XDG_CONFIG_HOME", x);
        }
        let out = c.output().expect("dream");
        assert!(
            out.status.success(),
            "dream {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    let names = |dir: &PathBuf| -> Vec<String> {
        let mut n: Vec<String> = std::fs::read_dir(dir)
            .map(|d| {
                d.flatten()
                    .filter(|e| e.path().join("SKILL.md").is_file())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        n.sort();
        n
    };

    // opencode alone, under $XDG_CONFIG_HOME: nothing else is written.
    dream(&["skills", "install", "--opencode"], Some(&xdg));
    let opencode = names(&xdg.join("opencode/skills"));
    assert!(
        opencode.contains(&"dreamer-config".to_owned()),
        "{opencode:?}"
    );
    // opencode loads a skill only when its name is lowercase words
    // joined by single hyphens.
    for n in &opencode {
        assert!(
            n.split('-').all(|w| !w.is_empty()
                && w.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())),
            "{n}"
        );
    }
    assert!(std::fs::read_dir(&home).expect("home").next().is_none());

    // Without an option, all three agents; opencode's under ~/.config.
    dream(&["skills", "install"], None);
    for dir in [".claude/skills", ".codex/skills", ".config/opencode/skills"] {
        assert_eq!(names(&home.join(dir)), opencode, "{dir}");
    }

    // `status` writes nothing and says which installed skills are not this
    // version's; installing again changes only those.
    let said = |args: &[&str]| {
        let out = Command::new(DREAM)
            .args(args)
            .env("HOME", &home)
            .env_remove("XDG_CONFIG_HOME")
            .output()
            .expect("dream");
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    let (ok, out, _) = said(&["skills", "status"]);
    assert!(
        ok && out.lines().all(|l| l.starts_with("up to date ")),
        "{out}"
    );
    let old = home.join(".codex/skills/dreamer-config/SKILL.md");
    std::fs::write(&old, "old\n").expect("write");
    std::fs::remove_dir_all(home.join(".claude/skills/dreamer-apps")).expect("remove");
    let (ok, out, err) = said(&["skills", "status"]);
    assert!(!ok && err.contains("1 installed skill(s) are not"), "{err}");
    assert!(
        out.contains(&format!("out of date {}", old.display())),
        "{out}"
    );
    assert_eq!(out.matches("not installed ").count(), 1, "{out}");
    assert_eq!(std::fs::read_to_string(&old).expect("skill"), "old\n");
    let (ok, out, _) = said(&["skills", "install"]);
    assert!(ok, "{out}");
    let count = |what: &str| out.lines().filter(|l| l.starts_with(what)).count();
    assert_eq!((count("updated "), count("installed ")), (1, 1), "{out}");
    assert!(said(&["skills", "status"]).0);
}

#[test]
fn app_preview_draws_a_named_view_of_a_tree_app_and_of_a_script_app() {
    let root = PathBuf::from(format!("/tmp/drm-cli-views-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let _scratch = support::Scratch(root.clone());
    let dream = |args: &[&str]| {
        Command::new(DREAM)
            .args(args)
            .env("DREAMER_RUNTIME_DIR", root.join("rt"))
            .env("DREAMER_STATE_DIR", root.join("st"))
            .env("DREAMER_CONFIG_DIR", root.join("config"))
            .env("DREAMER_FORBID_DEFAULT_TMUX", "1")
            .output()
            .expect("dream")
    };
    let text = |o: &std::process::Output| {
        format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        )
    };

    // A tree manifest: its main view and a named one.
    let tree = root.join("tree");
    std::fs::create_dir_all(&tree).expect("package");
    let manifest = "schema_version = 2\nid = \"local.tree\"\nversion = \"0.1.0\"\ntitle = \"Tree\"\n\
         root = \"main\"\n\n[views]\ncharts = \"big\"\n\n\
         [nodes.main]\ntype = \"button\"\nlabel = \"MAIN VIEW\"\n\n\
         [nodes.big]\ntype = \"button\"\nlabel = \"CHARTS VIEW\"\n";
    std::fs::write(tree.join("app.toml"), manifest).expect("manifest");
    let path = tree.display().to_string();
    let out = dream(&["app", "check", &path]);
    assert!(out.status.success(), "{}", text(&out));
    let out = dream(&["app", "preview", &path, "--text"]);
    assert!(
        text(&out).contains("MAIN VIEW") && !text(&out).contains("CHARTS"),
        "{}",
        text(&out)
    );
    let out = dream(&["app", "preview", &path, "--text", "--view", "charts"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(
        text(&out).contains("CHARTS VIEW") && !text(&out).contains("MAIN"),
        "{}",
        text(&out)
    );
    let out = dream(&["app", "preview", &path, "--text", "--view", "nope"]);
    assert!(!out.status.success());
    assert!(
        text(&out).contains("no view `nope`") && text(&out).contains("charts"),
        "{}",
        text(&out)
    );

    // A view that is not a view: refused by check, with the key.
    for (bad, said) in [
        ("[views]\nmain = \"big\"\n", "views.main"),
        (
            "[views]\ncharts = \"gone\"\n",
            "views.charts: no node `gone`",
        ),
        ("[views]\n\"two words\" = \"big\"\n", "views.two words"),
    ] {
        std::fs::write(
            tree.join("app.toml"),
            manifest.replace("[views]\ncharts = \"big\"\n", bad),
        )
        .expect("manifest");
        let out = dream(&["app", "check", &path]);
        assert!(!out.status.success(), "{bad}");
        assert!(text(&out).contains(said), "{bad}: {}", text(&out));
    }

    // A script app's named view.
    let script = root.join("script");
    std::fs::create_dir_all(&script).expect("package");
    std::fs::write(
        script.join("app.toml"),
        "schema_version = 2\nid = \"local.script\"\nversion = \"0.1.0\"\ntitle = \"Script\"\n\n\
         [script]\nsource = \"app.js\"\n",
    )
    .expect("manifest");
    std::fs::write(
        script.join("app.js"),
        "app({\n  view: () => ui.text({ key: \"m\", text: \"SCRIPT MAIN\" }),\n  \
         views: { log: () => ui.text({ key: \"l\", text: \"SCRIPT LOG\" }) },\n});\n",
    )
    .expect("app.js");
    let path = script.display().to_string();
    let out = dream(&["app", "preview", &path, "--text", "--view", "log"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(text(&out).contains("SCRIPT LOG"), "{}", text(&out));
    let out = dream(&["app", "preview", &path, "--text"]);
    assert!(text(&out).contains("SCRIPT MAIN"), "{}", text(&out));
}

/// `dream ... | head`: when the reader of its output is gone, `dream`
/// ends quietly, as a program stopped by SIGPIPE does, with no panic.
#[test]
fn a_closed_output_pipe_ends_dream_quietly() {
    let (reader, writer) = std::io::pipe().expect("pipe");
    drop(reader);
    let out = Command::new(DREAM)
        .arg("--version")
        .stdout(writer)
        .stderr(std::process::Stdio::piped())
        .output()
        .expect("dream");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!err.contains("panicked"), "{err}");
    assert_eq!(out.status.code(), Some(141), "{err}");
    // With a reader it prints and succeeds, as before.
    let out = Command::new(DREAM)
        .arg("--version")
        .output()
        .expect("dream");
    assert!(out.status.success() && !out.stdout.is_empty());
}

/// A running session is saved as a workspace file and brought up again
/// from it: its split, each pane's folder, and the program in front.
#[test]
fn a_session_is_saved_and_restored_with_its_splits_folders_and_programs() {
    let cli = Cli::new();
    let (a, b) = (cli.root.join("left"), cli.root.join("right dir"));
    std::fs::create_dir_all(&a).expect("a");
    std::fs::create_dir_all(&b).expect("b");
    let tmux = |args: &[&str]| cli.tmux.run_checked(args).expect("tmux");
    let (a_s, b_s) = (a.display().to_string(), b.display().to_string());
    tmux(&[
        "new-session",
        "-d",
        "-s",
        "work",
        "-x",
        "120",
        "-y",
        "40",
        "-c",
        &a_s,
    ]);
    tmux(&["split-window", "-h", "-t", "=work:", "-l", "30", "-c", &b_s]);
    tmux(&["rename-window", "-t", "=work:", "code"]);
    cli.tmux.type_line("=work:", "sleep 4321").expect("type");
    let panes = |format: &str| {
        tmux(&["list-panes", "-s", "-t", "=work", "-F", format])
            .lines()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    wait_until("the program is in front", 10, || {
        panes("#{pane_current_command}").contains(&"sleep".to_owned())
    });

    let shown = cli.ok(&["workspace", "save", "work", "--print"]);
    assert!(shown.contains("run: sleep 4321"), "{shown}");
    assert!(shown.contains("name: code"), "{shown}");
    assert!(!cli.root.join("config/workspaces/work.yaml").exists());
    let said = cli.ok(&["workspace", "save", "work"]);
    assert!(said.contains("1 window(s), 2 pane(s)"), "{said}");
    let file = cli.root.join("config/workspaces/work.yaml");
    let text = std::fs::read_to_string(&file).expect("saved");
    assert!(text.contains("right dir"), "{text}");
    let before = panes("#{pane_width}");

    // Running: left as it is.
    let said = cli.ok(&["workspace", "restore"]);
    assert!(said.contains("is running"), "{said}");

    tmux(&["kill-session", "-t", "=work"]);
    cli.ok(&["workspace", "restore"]);
    let folders = panes("#{pane_current_path}");
    assert_eq!(folders.len(), 2, "{folders:?}");
    assert!(folders[0].ends_with("/left"), "{folders:?}");
    assert!(folders[1].ends_with("/right dir"), "{folders:?}");
    assert_eq!(panes("#{window_name}")[0], "code");
    wait_until("the program runs again", 10, || {
        panes("#{pane_current_command}")[1] == "sleep"
    });
    // The same shares, whatever size the new session has.
    let share = |v: &[String]| {
        let w: Vec<i32> = v.iter().map(|w| w.parse().expect("width")).collect();
        w[1] * 100 / (w[0] + w[1])
    };
    let after = panes("#{pane_width}");
    assert!(
        (share(&before) - share(&after)).abs() <= 2,
        "{before:?} {after:?}"
    );

    // A file somebody wrote is not replaced.
    std::fs::write(&file, "version: 1\nwindows:\n  - name: mine\n").expect("mine");
    let refused = cli.on_tmux(&["workspace", "save", "work"]);
    assert!(!refused.status.success());
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("--force"),
        "{refused:?}"
    );
    cli.ok(&["workspace", "save", "work", "--force"]);
    assert!(
        std::fs::read_to_string(&file)
            .expect("saved")
            .contains("sleep 4321")
    );
}

/// A workspace's `web:` pane is a web pane in its place in the layout,
/// and a saved session names the page again.
#[test]
fn a_workspace_opens_a_page_in_its_pane_and_saving_keeps_the_address() {
    let cli = Cli::new();
    let file = cli.root.join("pages.yaml");
    std::fs::write(
        &file,
        "version: 1\nname: pages\nwindows:\n  - layout:\n      split: horizontal\n      panes:\n        - title: shell\n        - web: about:blank\n          size: 40%\n",
    )
    .expect("workspace");
    let checked = cli.run(&["workspace", "check", &file.display().to_string()]);
    let said = String::from_utf8_lossy(&checked.stdout).into_owned();
    assert!(
        checked.status.success() && said.contains("web page about:blank"),
        "{checked:?}"
    );
    let said = cli.ok(&["workspace", "up", &file.display().to_string()]);
    assert!(said.contains("opened about:blank in pane %"), "{said}");

    let t = cli.topology();
    let panes = t["panes"].as_array().expect("panes");
    let pages: Vec<&serde_json::Value> = panes
        .iter()
        .filter(|p| p["web"].as_str() == Some("about:blank"))
        .collect();
    assert_eq!(pages.len(), 1, "{t}");
    // In its place: the second pane of a window of two.
    let window = &pages[0]["window"];
    assert_eq!(
        panes.iter().filter(|p| &p["window"] == window).count(),
        2,
        "{t}"
    );
    assert!(pages[0]["left"].as_u64().is_some_and(|x| x > 0), "{t}");

    let saved = cli.ok(&["workspace", "save", "pages", "--print"]);
    assert!(saved.contains("web: about:blank"), "{saved}");

    // Not with a program of its own.
    std::fs::write(
        &file,
        "version: 1\nwindows:\n  - panes:\n      - web: about:blank\n        run: ls\n",
    )
    .expect("workspace");
    let refused = cli.run(&["workspace", "check", &file.display().to_string()]);
    assert!(!refused.status.success());
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("a web pane shows the page"),
        "{refused:?}"
    );
}

/// A workspace copied to a machine without its project, its app, or the
/// script it starts says so, of that machine, before anything is created;
/// a command a shell must interpret is not checked on either machine.
#[test]
fn a_workspace_copied_to_another_machine_says_what_it_lacks_before_anything_is_created() {
    use std::os::unix::fs::PermissionsExt as _;
    let cli = Cli::new();
    let (a, b) = (cli.root.join("a"), cli.root.join("b"));
    let machine = |home: &std::path::Path| {
        [
            ("HOME", home.to_path_buf()),
            ("DREAMER_CONFIG_DIR", home.join("config")),
            ("DREAMER_DATA_DIR", home.join("data")),
        ]
    };
    let (on_a, on_b) = (machine(&a), machine(&b));
    let env = |m: &[(&'static str, PathBuf); 3]| -> Vec<(&'static str, PathBuf)> { m.to_vec() };
    let run = |m: &[(&'static str, PathBuf); 3], args: &[&str]| {
        let e = env(m);
        let e: Vec<(&str, &std::path::Path)> = e.iter().map(|(k, v)| (*k, v.as_path())).collect();
        cli.run_as(args, &e)
    };

    // The first machine has the project, its script, and the app.
    std::fs::create_dir_all(a.join("src/proj")).expect("project");
    let tool = a.join("src/proj/tool.sh");
    std::fs::write(&tool, "#!/bin/sh\n").expect("tool");
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).expect("mode");
    let pkg = cli.root.join("jobs-monitor");
    std::fs::create_dir_all(&pkg).expect("package");
    std::fs::write(
        pkg.join("app.toml"),
        "schema_version = 1\nid = \"local.jobs-monitor\"\nversion = \"0.1.0\"\ntitle = \"Jobs\"\n\
         capabilities = [\"jobs.list\"]\nall_panes = true\n\n[data.jobs]\nmethod = \"jobs.list\"\n\
         path = \"jobs\"\nevents = [\"jobs.state\"]\n\n[view]\ntype = \"table\"\nsource = \"jobs\"\n\
         row_key = \"id\"\ncolumns = [\"argv\", \"state\"]\n",
    )
    .expect("manifest");
    let installed = run(&on_a, &["app", "install", &pkg.display().to_string()]);
    assert!(installed.status.success(), "{installed:?}");
    let workspace = "version: 1\nname: bench\nroot: ~/src/proj\nwindows:\n  - name: code\n    panes:\n      \
                     - title: tool\n        exec: [./tool.sh, serve]\n      \
                     - title: logs\n        shell: sh -c true\n      \
                     - title: count\n        run: ls | wc -l\n      \
                     - title: jobs\n        app: local.jobs-monitor\n";
    for home in [&a, &b] {
        std::fs::create_dir_all(home.join("config/workspaces")).expect("workspaces");
        std::fs::write(home.join("config/workspaces/bench.yaml"), workspace).expect("workspace");
    }

    let here = run(&on_a, &["workspace", "check", "bench"]);
    let said = String::from_utf8_lossy(&here.stdout).into_owned();
    assert!(here.status.success(), "{here:?}");
    assert!(said.contains("checked on this machine ("), "{said}");
    assert!(
        said.contains("every directory, program, app, and page it names can be used here"),
        "{said}"
    );
    assert!(!said.contains("missing"), "{said}");
    // The pipeline is not said to work: it is not checked.
    let unchecked = said.split("not checked").nth(1).unwrap_or_default();
    assert!(
        unchecked.contains("window code, pane count: run \"ls | wc -l\""),
        "{said}"
    );

    let there = run(&on_b, &["workspace", "check", "bench"]);
    let said = String::from_utf8_lossy(&there.stdout).into_owned();
    let errors = String::from_utf8_lossy(&there.stderr).into_owned();
    assert!(!there.status.success(), "{there:?}");
    let gone = format!("{} does not exist", b.join("src/proj").display());
    assert!(
        said.contains("missing directories") && said.contains(&gone),
        "{said}"
    );
    assert!(
        said.contains("missing programs")
            && said.contains("./tool.sh  (window code, pane tool, exec)"),
        "{said}"
    );
    assert!(
        said.contains("apps that cannot be opened")
            && said.contains("app `local.jobs-monitor` is not installed"),
        "{said}"
    );
    assert!(!said.contains("sh  (window code, pane logs"), "{said}");
    assert!(
        said.split("not checked")
            .nth(1)
            .unwrap_or_default()
            .contains("pane count"),
        "{said}"
    );
    assert!(
        errors.contains("app `local.jobs-monitor` is not installed"),
        "{errors}"
    );

    // `up` says the same first, and creates nothing: no session, no
    // directory.
    let program = tmux_program().display().to_string();
    let up = run(
        &on_b,
        &[
            "workspace",
            "up",
            "bench",
            "-L",
            cli.tmux.socket(),
            "--tmux",
            &program,
        ],
    );
    let errors = String::from_utf8_lossy(&up.stderr).into_owned();
    assert!(!up.status.success(), "{up:?}");
    assert!(
        errors.contains(&gone) && errors.contains("./tool.sh"),
        "{errors}"
    );
    assert!(
        errors.contains("app `local.jobs-monitor` is not installed"),
        "{errors}"
    );
    assert!(
        cli.tmux
            .run_checked(&["has-session", "-t", "=bench"])
            .is_err(),
        "a session was created"
    );
    assert!(!b.join("src").exists());
}

/// A workspace whose folder and program are missing, on a machine
/// without Dreamer Web, is still created as before: `check` passes and
/// lists them, `up` says them first, and the web pane is made as `check`
/// said it would be.
#[test]
fn a_workspace_that_lacks_a_folder_a_program_and_dreamer_web_is_still_created_and_says_so() {
    let cli = Cli::new();
    let file = cli.root.join("lab.yaml");
    std::fs::write(
        &file,
        "version: 1\nname: lab\nroot: gone\nwindows:\n  - name: main\n    layout:\n      split: horizontal\n      panes:\n        \
         - title: serve\n          run: drm-absent-883 serve\n        \
         - title: page\n          web: about:blank\n",
    )
    .expect("workspace");
    let path = file.display().to_string();
    let gone = format!("{} does not exist", cli.root.join("gone").display());

    let checked = cli.run(&["workspace", "check", &path]);
    let said = String::from_utf8_lossy(&checked.stdout).into_owned();
    assert!(checked.status.success(), "{checked:?}");
    assert!(said.contains(&gone), "{said}");
    assert!(
        said.contains("drm-absent-883  (window main, pane serve, run; an alias or function"),
        "{said}"
    );
    // Where Dreamer Web is not built (ARM64 Linux), the reason says that.
    assert!(
        said.contains("about:blank  (window main, pane page): Dreamer Web is not "),
        "{said}"
    );

    let up = cli.on_tmux(&["workspace", "up", &path]);
    let (out, err) = (
        String::from_utf8_lossy(&up.stdout).into_owned(),
        String::from_utf8_lossy(&up.stderr).into_owned(),
    );
    assert!(up.status.success(), "{up:?}\n{}", cli.daemon_log());
    assert!(
        err.contains(&gone) && err.contains("drm-absent-883") && err.contains("about:blank"),
        "{err}"
    );
    assert!(out.contains("opened about:blank in pane %"), "{out}");
    assert!(out.contains("created session `lab`"), "{out}");
    let t = cli.topology();
    let pages = t["panes"]
        .as_array()
        .expect("panes")
        .iter()
        .filter(|p| p["web"].as_str() == Some("about:blank"))
        .count();
    assert_eq!(pages, 1, "{t}");
    assert!(!cli.root.join("gone").exists());
}

/// `dream config check` tells a pin whose app cannot run apart from a
/// file with a problem: the file was applied, and it says so.
#[test]
fn config_check_says_a_pinned_app_that_cannot_run_is_not_a_problem_of_the_file() {
    let cli = Cli::new();
    std::fs::create_dir_all(cli.root.join("config")).expect("config");
    std::fs::write(
        cli.root.join("config/dreamer.yaml"),
        "pinned:\n  - {app: local.absent, side: right, name: gone}\n",
    )
    .expect("settings");
    let out = cli.run(&["config", "check"]);
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!out.status.success(), "{text}");
    assert!(
        text.contains("✗ pinned `gone` (app local.absent)")
            && text.contains("1 pinned app(s) cannot run; the settings are in force"),
        "{text}"
    );
    assert!(!text.contains("file(s) with problems"), "{text}");
}
