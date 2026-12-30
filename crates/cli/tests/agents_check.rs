//! `dream agents check` against stand-in harnesses: programs named
//! `claude` and `codex` in a private directory on `PATH` that answer the
//! status questions as the real CLIs print them, and write down every
//! command they were given. The daemon, its directories, and tmux are
//! private to each test.

use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;
use std::process::{Command, Output};

use tmux_backend::TmuxServer;
use tmux_backend::server::tmux_program;

mod support;

const DREAM: &str = env!("CARGO_BIN_EXE_dream");

struct Env {
    root: PathBuf,
    tmux: Option<TmuxServer>,
}

impl Env {
    fn new(name: &str) -> Env {
        let root = PathBuf::from(format!("/tmp/drm-check-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for d in ["config", "bin", "fx"] {
            std::fs::create_dir_all(root.join(d)).expect("root");
        }
        Env { root, tmux: None }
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

    fn dream(&self, args: &[&str]) -> Output {
        Command::new(DREAM)
            .args(args)
            .current_dir(&self.root)
            // Only the stand-ins: no harness installed on this machine.
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.root.join("bin").display()),
            )
            .env_remove("TMUX")
            .env_remove("TMUX_PANE")
            .env_remove("DREAMER_CLAUDE")
            .env_remove("DREAMER_CODEX")
            .env_remove("DREAMER_AGENT_LEVEL")
            .env("DREAMER_RUNTIME_DIR", self.root.join("rt"))
            .env("DREAMER_STATE_DIR", self.root.join("st"))
            .env("DREAMER_DATA_DIR", self.root.join("data"))
            .env("DREAMER_CONFIG_DIR", self.root.join("config"))
            .env("DREAMER_FORBID_DEFAULT_TMUX", "1")
            .env("DREAMER_DAEMON", Self::daemon())
            .output()
            .expect("dream")
    }

    /// Start this test's daemon on a tmux server of its own.
    fn start_daemon(&mut self) {
        let tmux = TmuxServer::start(100, 30, "/bin/sh").expect("tmux");
        let program = tmux_program().display().to_string();
        let out = self.dream(&["ensure-running", "-L", tmux.socket(), "--tmux", &program]);
        assert!(
            out.status.success(),
            "the daemon did not start: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        self.tmux = Some(tmux);
    }

    fn settings(&self, yaml: &str) {
        std::fs::write(self.root.join("config/dreamer.yaml"), yaml).expect("settings");
    }

    /// A file a stand-in prints.
    fn fixture(&self, name: &str, text: &str) {
        std::fs::write(self.root.join("fx").join(name), text).expect("fixture");
    }

    fn script(&self, name: &str, body: &str) {
        let path = self.root.join("bin").join(name);
        let text = format!(
            "#!/bin/sh\nfx='{}'\necho \"{name} $*\" >> \"$fx/asked\"\n{body}",
            self.root.join("fx").display()
        );
        std::fs::write(&path, text).expect("script");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }

    /// A stand-in Claude Code: `auth status --json` prints `claude-auth`,
    /// and `mcp get NAME` prints `claude-mcp`, or says it has no such
    /// server when that file is not there.
    fn claude(&self) {
        self.script(
            "claude",
            r#"case "$1 $2" in
"--version ") echo "2.1.358 (Claude Code)" ;;
"auth status") cat "$fx/claude-auth" ;;
"mcp get")
  if [ -f "$fx/claude-mcp" ]; then cat "$fx/claude-mcp"
  else echo "No MCP server named \"$3\". Configured servers: github"; exit 1
  fi ;;
*) echo "a command the check must not run: $*" >&2; exit 64 ;;
esac
"#,
        );
    }

    /// A stand-in Codex: `login status` prints `codex-login`, and `mcp
    /// list --json` prints `codex-mcp`.
    fn codex(&self) {
        self.script(
            "codex",
            r#"case "$1 $2" in
"--version ") echo "codex-cli 0.158.0" ;;
"login status") cat "$fx/codex-login" ;;
"mcp list") cat "$fx/codex-mcp" ;;
*) echo "a command the check must not run: $*" >&2; exit 64 ;;
esac
"#,
        );
    }

    /// Every command the stand-ins were given, in order.
    fn asked(&self) -> Vec<String> {
        std::fs::read_to_string(self.root.join("fx/asked"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// `dream agents check NAME --json`, the harness's entry.
    fn check(&self, name: &str) -> serde_json::Value {
        let out = self.dream(&["agents", "check", name, "--json"]);
        assert!(
            out.status.success(),
            "dream agents check {name}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
        v["harnesses"][0].clone()
    }

    /// The same as a person reads it.
    fn text(&self, name: &str) -> String {
        let out = self.dream(&["agents", "check", name]);
        assert!(out.status.success());
        String::from_utf8_lossy(&out.stdout).into_owned()
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        if self.tmux.is_some() {
            let _ = self.dream(&["shutdown"]);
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
        }
        support::remove_root(&self.root);
    }
}

const LOGGED_IN: &str = r#"{"loggedIn": true, "authMethod": "claude.ai"}"#;
const LOGGED_OUT: &str = r#"{"loggedIn": false, "authMethod": "none"}"#;

/// What Claude Code prints for `claude mcp get dreamer`.
fn claude_get(status: &str, args: &str) -> String {
    format!(
        "dreamer:\n  Scope: User config (available in all your projects)\n  Status: {status}\n  Type: stdio\n  Command: dream\n  Args: {args}\n\nTo remove this server, run: claude mcp remove dreamer -s user\n"
    )
}

fn strings(v: &serde_json::Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str().map(str::to_owned))
        .collect()
}

#[test]
fn each_setup_of_a_harness_gets_its_own_answer() {
    let mut env = Env::new("claude");
    env.settings("agents:\n  default: claude\n");
    env.start_daemon();

    // No program at all.
    let missing = env.check("claude");
    assert_eq!(missing["state"], "missing", "{missing}");
    assert_eq!(missing["program"]["found"], false);
    assert!(
        missing["summary"]
            .as_str()
            .is_some_and(|s| s.contains("agents.claude.command")),
        "{missing}"
    );

    // Installed and logged in, nothing registered: the fresh setup.
    env.claude();
    env.fixture("claude-auth", LOGGED_IN);
    let fresh = env.check("claude");
    assert_eq!(fresh["state"], "not_connected", "{fresh}");
    assert_eq!(fresh["login"]["state"], "ready");
    assert_eq!(fresh["pane"]["state"], "not_registered");
    let next = strings(&fresh["next"]);
    assert!(
        next.iter()
            .any(|n| n.starts_with("claude mcp add dreamer -- ")
                && n.ends_with("mcp --level elsewhere")),
        "the registration command is offered: {next:?}"
    );

    // Registered at observe, and Claude Code's own check connected.
    env.fixture(
        "claude-mcp",
        &claude_get("✔ Connected", "mcp --level observe"),
    );
    let observe = env.check("claude");
    assert_eq!(observe["state"], "connected", "{observe}");
    assert_eq!(observe["pane"]["level"], "observe");
    assert_eq!(observe["pane"]["checked_by"], "claude mcp get dreamer");
    assert_eq!(observe["pane"]["capabilities"]["pages"], false);
    let notes = strings(&observe["pane"]["notes"]).join("\n");
    assert!(notes.contains("--web-inspect"), "{notes}");
    assert!(notes.contains("hosts.call"), "{notes}");
    // Which tools take a host, and the command that adds reaching one
    // to the registration as it is.
    assert!(
        notes.contains("`host` on check_job, list_jobs, list_panes, read_pane, start_job")
            && notes.contains("is refused"),
        "{notes}"
    );
    assert!(
        notes.contains("mcp --level observe --hosts NAME` in place of the current command"),
        "{notes}"
    );

    // The same at own, with pages: another answer.
    env.fixture(
        "claude-mcp",
        &claude_get("✔ Connected", "mcp --level own --web-inspect"),
    );
    let own = env.check("claude");
    assert_eq!(own["state"], "connected", "{own}");
    assert_eq!(own["pane"]["level"], "own");
    assert_eq!(own["pane"]["capabilities"]["pages"], true);
    assert_ne!(own["summary"], observe["summary"]);
    // A first thing to try is offered.
    assert_eq!(
        strings(&own["next"]),
        ["dream agents open --harness claude"]
    );
    assert!(
        own["then"]
            .as_str()
            .is_some_and(|t| t.contains("list your panes")),
        "{own}"
    );
    let shown = env.text("claude");
    assert!(shown.contains("tools connected at own"), "{shown}");

    // Registered, and the server does not answer Claude Code.
    env.fixture(
        "claude-mcp",
        &claude_get("✘ Failed to connect", "mcp --level own").replace(
            "  Type:",
            "  Issue: CONNECTION_CLOSED: Connection closed\n  Type:",
        ),
    );
    let failed = env.check("claude");
    assert_eq!(failed["state"], "failed", "{failed}");
    assert!(
        failed["pane"]["detail"]
            .as_str()
            .is_some_and(|d| d.contains("CONNECTION_CLOSED")),
        "{failed}"
    );

    // Listed and not checked by Claude Code is not a connection.
    env.fixture("claude-mcp", &claude_get("Not checked", "mcp --level own"));
    let unchecked = env.check("claude");
    assert_eq!(unchecked["state"], "not_verified", "{unchecked}");
    assert_eq!(unchecked["pane"]["state"], "not_verified");

    // Logged out, though the tools are connected.
    env.fixture("claude-auth", LOGGED_OUT);
    env.fixture("claude-mcp", &claude_get("✔ Connected", "mcp --level own"));
    let out = env.check("claude");
    assert_eq!(out["state"], "logged_out", "{out}");
    assert_eq!(out["pane"]["state"], "connected");
    assert_eq!(strings(&out["next"]), ["claude auth login"]);

    // Every answer is a different sentence.
    let mut summaries: Vec<String> = [&missing, &fresh, &observe, &own, &failed, &unchecked, &out]
        .iter()
        .map(|r| r["summary"].as_str().unwrap_or_default().to_owned())
        .collect();
    summaries.sort();
    summaries.dedup();
    assert_eq!(summaries.len(), 7, "{summaries:?}");

    // Claude Code was asked only for its version, its login state, and its
    // own check of the server: nothing that starts a turn.
    let asked = env.asked();
    assert!(!asked.is_empty());
    for a in &asked {
        assert!(
            [
                "claude --version",
                "claude auth status --json",
                "claude mcp get dreamer"
            ]
            .contains(&a.as_str()),
            "the check ran `{a}`"
        );
    }
}

#[test]
fn a_custom_harness_is_not_verified_rather_than_unsupported_and_is_never_run() {
    let env = Env::new("custom");
    env.script("myagent", "exit 64\n");
    env.settings(&format!(
        "agents:\n  myagent:\n    protocol: acp\n    command: [{}, --acp]\n",
        env.root.join("bin/myagent").display()
    ));
    let r = env.check("myagent");
    assert_eq!(r["state"], "not_verified", "{r}");
    assert_eq!(r["program"]["found"], true);
    assert_eq!(r["login"]["state"], "not_verified");
    assert_eq!(r["pane"]["state"], "not_verified");
    // How to give it the tools is said, and that a session gets them.
    let detail = r["pane"]["detail"].as_str().unwrap_or_default();
    assert!(detail.contains("mcp --level elsewhere"), "{detail}");
    assert_eq!(r["session"]["tools"], "daemon");
    let shown = env.text("myagent").to_lowercase();
    assert!(!shown.contains("unsupported"), "{shown}");
    assert!(!shown.contains("not supported"), "{shown}");
    assert_eq!(env.asked(), Vec::<String>::new(), "the agent was started");
    // A name the settings do not have is refused, with the ones they have.
    let out = env.dream(&["agents", "check", "nobody"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("myagent"));
}

#[test]
fn without_a_daemon_nothing_is_started_and_the_tools_are_not_verified() {
    let env = Env::new("nodaemon");
    env.claude();
    env.fixture("claude-auth", LOGGED_IN);
    env.fixture("claude-mcp", &claude_get("✔ Connected", "mcp --level own"));
    let r = env.check("claude");
    assert_eq!(r["state"], "not_verified", "{r}");
    assert_eq!(r["login"]["state"], "ready");
    assert!(
        r["pane"]["detail"]
            .as_str()
            .is_some_and(|d| d.contains("dream ensure-running")),
        "{r}"
    );
    // Claude Code's check would start the server, and the server the
    // daemon: it is not asked.
    assert!(
        !env.asked().iter().any(|a| a.starts_with("claude mcp")),
        "{:?}",
        env.asked()
    );
    assert!(!env.root.join("rt/dreamerd.sock").exists());
    let out = env.dream(&["agents", "check"]);
    let shown = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(shown.contains("Dreamer's daemon: not running"), "{shown}");
    assert!(!env.root.join("rt/dreamerd.sock").exists());
}

#[test]
fn the_server_codex_has_registered_is_started_and_answers_with_its_tools() {
    let mut env = Env::new("codex");
    env.settings("agents:\n  default: codex\n");
    env.codex();
    env.fixture("codex-login", "Logged in using ChatGPT\n");
    env.start_daemon();
    let entry = |level: &str, with_env: bool| {
        let vars = if with_env {
            serde_json::json!({
                "DREAMER_RUNTIME_DIR": env.root.join("rt"),
                "DREAMER_STATE_DIR": env.root.join("st"),
            })
        } else {
            serde_json::Value::Null
        };
        serde_json::json!([{
            "name": "dreamer", "enabled": true, "disabled_reason": null,
            "transport": {
                "type": "stdio", "command": DREAM, "args": ["mcp", "--level", level],
                "env": vars, "env_vars": [], "cwd": null,
            },
            "startup_timeout_sec": null, "tool_timeout_sec": null, "auth_status": "unsupported",
        }])
        .to_string()
    };

    // Nothing registered.
    env.fixture("codex-mcp", "[]\n");
    let fresh = env.check("codex");
    assert_eq!(fresh["state"], "not_connected", "{fresh}");
    assert!(
        strings(&fresh["next"])
            .iter()
            .any(|n| n.starts_with("codex mcp add dreamer -- ")),
        "{fresh}"
    );

    // Registered at own: the real `dream mcp` answers the handshake from
    // this test's daemon.
    env.fixture("codex-mcp", &entry("own", true));
    let own = env.check("codex");
    assert_eq!(own["state"], "connected", "{own}");
    assert_eq!(own["pane"]["level"], "own");
    let detail = own["pane"]["detail"].as_str().unwrap_or_default();
    assert!(detail.contains("answered an MCP handshake"), "{detail}");

    // At observe the same server offers fewer tools.
    let tools = |r: &serde_json::Value| -> usize {
        r["pane"]["detail"]
            .as_str()
            .unwrap_or_default()
            .split_whitespace()
            .find_map(|w| w.parse().ok())
            .expect("a number of tools")
    };
    env.fixture("codex-mcp", &entry("observe", true));
    let observe = env.check("codex");
    assert_eq!(observe["state"], "connected", "{observe}");
    assert_eq!(observe["pane"]["level"], "observe");
    assert!(tools(&observe) > 0 && tools(&observe) < tools(&own));

    // A registration that would reach another daemon from Codex is not
    // reported as connected to this one.
    env.fixture("codex-mcp", &entry("own", false));
    let elsewhere = env.check("codex");
    assert_eq!(elsewhere["state"], "not_verified", "{elsewhere}");
    assert!(
        elsewhere["pane"]["detail"]
            .as_str()
            .is_some_and(|d| d.contains("DREAMER_RUNTIME_DIR")),
        "{elsewhere}"
    );

    // Logged out.
    env.fixture("codex-login", "Not logged in\n");
    let out = env.check("codex");
    assert_eq!(out["state"], "logged_out", "{out}");
    assert_eq!(strings(&out["next"])[0], "codex login");

    for a in env.asked() {
        assert!(
            [
                "codex --version",
                "codex login status",
                "codex mcp list --json"
            ]
            .contains(&a.as_str()),
            "the check ran `{a}`"
        );
    }
}
