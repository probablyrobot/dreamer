//! `dream agents check`: whether each configured harness can use Dreamer.
//!
//! Four things are told apart for a harness: its program is found, it is
//! logged in, how it reaches Dreamer (its own terminal interface in a pane,
//! or an agent session the daemon runs), and whether Dreamer's tools are
//! connected to it. A connection is reported only from a handshake: the
//! harness's own check of its MCP servers (`claude mcp get`), or this
//! command starting the server the harness has registered and listing its
//! tools. Without one the answer is "not verified". Nothing here starts a
//! model turn, reads a harness's credentials, or changes its settings.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{Value, json};
use workspace_config::agents::Harness;

use crate::harness::HarnessCheck;

pub const USAGE: &str = "usage: dream agents check [HARNESS] [--json]";

/// How long a harness may take to answer about its MCP servers (Claude
/// Code starts each one to check it).
const ASK_LIMIT: Duration = Duration::from_secs(45);
/// How long the registered server may take to answer the handshake.
const HANDSHAKE_LIMIT: Duration = Duration::from_secs(15);

/// What the harness's check of the registered server said.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Health {
    /// The harness connected to it.
    Connected,
    /// The harness tried and failed, in its words.
    Failed(String),
    /// The harness lists it and did not connect to it, in its words.
    NotChecked(String),
    /// The harness lists it; it has no check of its own.
    Listed,
}

/// The Dreamer MCP server as a harness reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Registered {
    /// The name the harness knows it by.
    name: String,
    /// The program and its arguments.
    command: Vec<String>,
    /// Environment the harness gives the server.
    env: Vec<(String, String)>,
    /// Names of variables the harness passes on from its own environment.
    passes: Vec<String>,
    health: Health,
}

/// Whether `command` is Dreamer's server: a program named `dream` asked
/// for `mcp`.
fn is_dream_mcp(command: &[String]) -> bool {
    command.first().is_some_and(|p| {
        Path::new(p).file_name().and_then(|n| n.to_str()) == Some("dream")
            && command.get(1).map(String::as_str) == Some("mcp")
    })
}

/// `claude mcp get NAME`, read: the server's command and what Claude
/// Code's own check of it said.
fn parse_claude_get(text: &str) -> Option<Registered> {
    let mut lines = text.lines();
    let name = lines
        .by_ref()
        .find_map(|l| l.strip_suffix(':').filter(|n| !n.starts_with(' ')))?
        .to_owned();
    let mut status = None;
    let mut issue = None;
    let mut command = Vec::new();
    for l in lines {
        let Some((key, value)) = l.trim().split_once(": ") else {
            continue;
        };
        match key {
            "Status" => status = Some(value.trim().to_owned()),
            "Issue" => issue = Some(value.trim().to_owned()),
            "Command" => command.insert(0, value.trim().to_owned()),
            "Args" => command.extend(value.split_whitespace().map(str::to_owned)),
            _ => {}
        }
    }
    // The status is a mark and words: `✔ Connected`, `✘ Failed to connect`,
    // `⏸ Pending approval`, `Not checked`.
    let status = status?;
    let words = status
        .trim_start_matches(|c: char| !c.is_ascii_alphabetic())
        .to_owned();
    let health = if words == "Connected" {
        Health::Connected
    } else if words.starts_with("Failed") {
        Health::Failed(issue.unwrap_or(words))
    } else {
        Health::NotChecked(words)
    };
    Some(Registered {
        name,
        command,
        env: Vec::new(),
        passes: Vec::new(),
        health,
    })
}

/// A server with `dreamer` in its name among those Claude Code lists when
/// it has none of the name asked for (a plugin's is `plugin:dreamer:dreamer`).
fn claude_other_name(text: &str) -> Option<String> {
    let (_, names) = text.split_once("Configured servers:")?;
    names
        .split(',')
        .map(str::trim)
        .find(|n| n.contains("dreamer"))
        .map(str::to_owned)
}

/// `codex mcp list --json`, read: the entry named `dreamer`, else one that
/// runs `dream mcp`.
fn parse_codex_list(text: &str) -> Result<Option<Registered>, String> {
    let v: Value = serde_json::from_str(text.trim())
        .map_err(|e| format!("`codex mcp list --json` was not JSON ({e})"))?;
    let entries = v
        .as_array()
        .ok_or("`codex mcp list --json` was not a list")?;
    let read = |e: &Value| -> Registered {
        let t = &e["transport"];
        let mut command: Vec<String> = t["command"]
            .as_str()
            .map(str::to_owned)
            .into_iter()
            .collect();
        command.extend(
            t["args"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|a| a.as_str().map(str::to_owned)),
        );
        let health = if e["enabled"].as_bool() == Some(false) {
            Health::NotChecked(format!(
                "disabled in Codex{}",
                e["disabled_reason"]
                    .as_str()
                    .map(|r| format!(": {r}"))
                    .unwrap_or_default()
            ))
        } else if t["type"].as_str() != Some("stdio") {
            Health::NotChecked(format!(
                "its transport is {}, not a command",
                t["type"].as_str().unwrap_or("unknown")
            ))
        } else {
            Health::Listed
        };
        Registered {
            name: e["name"].as_str().unwrap_or_default().to_owned(),
            command,
            env: t["env"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                .collect(),
            passes: t["env_vars"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|a| a.as_str().map(str::to_owned))
                .collect(),
            health,
        }
    };
    let all: Vec<Registered> = entries.iter().map(read).collect();
    Ok(all
        .iter()
        .find(|r| r.name == "dreamer")
        .or_else(|| all.iter().find(|r| is_dream_mcp(&r.command)))
        .cloned())
}

/// What the registered command's options give the server
/// (`docs/mcp.md`): the act level, and the two capabilities a level does
/// not include.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Held {
    level: Level,
    /// `web.inspect`: reading and driving pages.
    pages: bool,
    /// `hosts.call`, every pane, and a host named: a call with `host`
    /// reaches a connected host the grant names.
    hosts: bool,
    /// Every pane is in scope, which a call to a host needs.
    every_pane: bool,
    /// The hosts the grant names.
    named: Named,
}

/// The hosts a registered command's grant names.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Named {
    /// The user's own authority, or `--hosts all`.
    Every,
    /// `--hosts` with no value, as registered before hosts were named:
    /// every host.
    EveryUnnamed,
    These(Vec<String>),
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Level {
    Observe,
    Own,
    Elsewhere,
    /// No option: the authority of the user who started it.
    Owner,
    /// Narrowed by `--method` or `--pane` with no level.
    Narrowed,
}

impl Level {
    fn name(self) -> &'static str {
        match self {
            Level::Observe => "observe",
            Level::Own => "own",
            Level::Elsewhere => "elsewhere",
            Level::Owner => "owner",
            Level::Narrowed => "narrowed",
        }
    }

    fn parse(s: &str) -> Option<Level> {
        Some(match s {
            "observe" => Level::Observe,
            "own" => Level::Own,
            "elsewhere" => Level::Elsewhere,
            _ => return None,
        })
    }

    /// What the level allows, and what the next one adds.
    fn explain(self) -> &'static str {
        match self {
            Level::Observe => {
                "observe: it may list, read, search, and watch panes. It cannot type, run commands, or change the layout; that takes `own` or `elsewhere`."
            }
            Level::Own => {
                "own: it may also type, run commands, and change the layout in panes it created. Acting in your panes takes `elsewhere`."
            }
            Level::Elsewhere => {
                "elsewhere: it may also act in your panes, after you approve each action or the pane (`dream approvals`)."
            }
            Level::Owner => {
                "no level: the server holds your full authority and nothing asks before it acts. Give it `--level observe`, `own`, or `elsewhere` to limit an agent."
            }
            Level::Narrowed => {
                "no level: its grant is the methods and panes its options list (`--method`, `--pane`)."
            }
        }
    }
}

/// The grant `dream mcp ARGS` asks for, from its options.
fn held(command: &[String]) -> Option<Held> {
    if !is_dream_mcp(command) {
        return None;
    }
    let args = &command[2..];
    let after = |flag: &'static str| {
        args.windows(2)
            .filter(move |w| w[0] == flag)
            .map(|w| w[1].as_str())
    };
    let level = after("--level").find_map(Level::parse);
    // `--web-inspect` and `--hosts` add to a narrowed grant and narrow
    // nothing themselves.
    let narrowed = args
        .iter()
        .any(|a| matches!(a.as_str(), "--method" | "--pane" | "--all-panes"));
    let lists = |names: &[&str]| after("--method").any(|m| names.contains(&m));
    let level = match level {
        Some(l) => l,
        None if narrowed => Level::Narrowed,
        None => Level::Owner,
    };
    let owner = level == Level::Owner;
    let has = |flag: &str| args.iter().any(|a| a == flag);
    // A level's grant is every pane unless panes are named.
    let every_pane = owner || has("--all-panes") || (level != Level::Narrowed && !has("--pane"));
    use crate::mcp::HostsOption;
    let named = match HostsOption::of(args) {
        _ if owner => Named::Every,
        HostsOption::Names(names) => Named::These(names),
        HostsOption::Absent => Named::None,
        // With a value it is `all`; without one it is the older form.
        HostsOption::All => {
            let bare = args
                .iter()
                .enumerate()
                .any(|(i, a)| a == "--hosts" && args.get(i + 1).is_none_or(|v| v.starts_with('-')));
            if bare {
                Named::EveryUnnamed
            } else {
                Named::Every
            }
        }
    };
    Some(Held {
        level,
        pages: owner || has("--web-inspect") || lists(&["web.inspect", "web.*"]),
        // `--hosts` adds `hosts.call` to a narrowed grant.
        hosts: owner || (every_pane && named != Named::None),
        every_pane,
        named,
    })
}

/// Run a harness's own command and wait at most `limit`. Its standard
/// output and error together, and whether it succeeded. API-key variables
/// are left out, as for every harness Dreamer runs.
fn ask(
    program: &Path,
    pre: &[String],
    args: &[&str],
    limit: Duration,
) -> Result<(bool, String), String> {
    let mut cmd = Command::new(program);
    cmd.args(pre)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for v in providers::session::SCRUBBED {
        cmd.env_remove(v);
    }
    let said = format!(
        "`{} {}`",
        program.file_name().unwrap_or_default().to_string_lossy(),
        args.join(" ")
    );
    let child = cmd.spawn().map_err(|e| format!("{said}: {e}"))?;
    let pid = child.id();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    match rx.recv_timeout(limit) {
        Ok(Ok(out)) => {
            let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
            text.push_str(&String::from_utf8_lossy(&out.stderr));
            Ok((out.status.success(), text))
        }
        Ok(Err(e)) => Err(format!("{said}: {e}")),
        Err(_) => {
            let _ = platform::terminate(pid);
            Err(format!("{said} did not finish within {}s", limit.as_secs()))
        }
    }
}

/// Start the registered server as the harness would and speak MCP to it:
/// `initialize`, then `tools/list`. The number of tools it offers.
fn handshake(command: &[String], env: &[(String, String)]) -> Result<usize, String> {
    let program = crate::harness::resolve(&command[0]).ok_or_else(|| {
        format!(
            "`{}` was not found; register the server with the full path of `dream`",
            command[0]
        )
    })?;
    let mut child = Command::new(&program)
        .args(&command[1..])
        .envs(env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("{}: {e}", program.display()))?;
    let mut stdin = child.stdin.take().ok_or("no stdin")?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let (tx, rx) = std::sync::mpsc::channel::<Value>();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str::<Value>(&line)
                && tx.send(v).is_err()
            {
                break;
            }
        }
    });
    let deadline = Instant::now() + HANDSHAKE_LIMIT;
    let request = |stdin: &mut std::process::ChildStdin,
                   id: u64,
                   method: &str,
                   params: Value|
     -> Result<Value, String> {
        let line = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        writeln!(stdin, "{line}").map_err(|e| format!("the server closed its input: {e}"))?;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let v = rx.recv_timeout(left).map_err(|e| match e {
                std::sync::mpsc::RecvTimeoutError::Timeout => format!(
                    "no answer to `{method}` within {}s",
                    HANDSHAKE_LIMIT.as_secs()
                ),
                std::sync::mpsc::RecvTimeoutError::Disconnected => {
                    format!("the server ended before answering `{method}`")
                }
            })?;
            if v["id"] != json!(id) {
                continue;
            }
            if let Some(e) = v.get("error") {
                return Err(format!(
                    "{method}: {}",
                    e["message"].as_str().unwrap_or("error")
                ));
            }
            return Ok(v["result"].clone());
        }
    };
    let answer = (|| {
        request(
            &mut stdin,
            1,
            "initialize",
            json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "dream-agents-check", "version": env!("CARGO_PKG_VERSION") },
            }),
        )?;
        writeln!(
            stdin,
            "{}",
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })
        )
        .map_err(|e| format!("the server closed its input: {e}"))?;
        let tools = request(&mut stdin, 2, "tools/list", json!({}))?;
        Ok(tools["tools"].as_array().map_or(0, Vec::len))
    })();
    let _ = child.kill();
    let _ = child.wait();
    answer
}

/// Whether Dreamer's tools reach a harness that runs in a pane.
#[derive(Debug, Clone, Serialize)]
pub struct Tools {
    /// `connected`, `failed`, `not_registered`, or `not_verified`.
    pub state: &'static str,
    /// The evidence, or why there is none.
    pub detail: String,
    /// The command that gave the evidence.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked_by: Option<String>,
    /// The server's name in the harness, and its command.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub command: Vec<String>,
    /// The act level: `observe`, `own`, `elsewhere`, `owner` (no option:
    /// the user's authority), or `narrowed` (methods and panes, no level).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<&'static str>,
    /// What the grant holds beyond its level.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Capabilities>,
    /// What the level allows, and what pages and hosts need.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// Capabilities a level does not include.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Capabilities {
    /// `web.inspect`: reading and driving pages in web panes.
    pub pages: bool,
    /// `hosts.call` with every pane in scope: a tool given `host` reaches
    /// that connected host.
    pub hosts: bool,
}

impl Tools {
    fn new(state: &'static str, detail: impl Into<String>) -> Tools {
        Tools {
            state,
            detail: detail.into(),
            checked_by: None,
            server: None,
            command: Vec::new(),
            level: None,
            capabilities: None,
            notes: Vec::new(),
        }
    }

    fn not_verified(detail: impl Into<String>) -> Tools {
        Tools::new("not_verified", detail)
    }

    /// Add the registration, and the level and capabilities its options
    /// give. `pages_how` says how this harness is given `web.inspect`.
    fn with(mut self, r: &Registered, pages_how: &str) -> Tools {
        self.server = Some(r.name.clone());
        self.command = r.command.clone();
        match held(&r.command) {
            Some(h) => {
                let (host, asked) = crate::mcp::host_tools();
                let command = r.command.join(" ");
                let hosts = if h.hosts {
                    let (of, more) = match &h.named {
                        Named::These(names) => (
                            format!("the connected host it names, of {}", names.join(", ")),
                            String::new(),
                        ),
                        Named::EveryUnnamed => (
                            "the connected host it names, any host".to_owned(),
                            " `--hosts` without names reaches every host; `--hosts NAME[,NAME...]` limits it to the hosts named.".to_owned(),
                        ),
                        _ => ("the connected host it names, any host".to_owned(), String::new()),
                    };
                    let checked = if h.level == Level::Owner {
                        "with your full authority on that host"
                    } else {
                        "and the host's daemon checks it against this grant: its methods, act level, and approvals apply there as here"
                    };
                    format!(
                        "hosts: `host` on {} sends that call to {of}, {checked}. `hosts` on {} asks the same hosts. Every tool without `host` or `hosts` acts on this machine only.{more}",
                        host.join(", "),
                        asked.join(", ")
                    )
                } else {
                    // The command with `--hosts NAME` in place of what it
                    // has, and every pane.
                    let mut add = String::new();
                    if !h.every_pane {
                        add.push_str(" --all-panes");
                    }
                    if h.named == Named::None {
                        add.push_str(" --hosts NAME");
                    }
                    format!(
                        "hosts: `host` on {} is refused, and so is `hosts` on {}: reaching a connected host takes {}. To add it and keep the rest of the grant, register `{command}{add}` in place of the current command{}. A call forwarded to a host is checked by its daemon against the same grant, so the level applies there too, and pages stay separate (`web.forward`, `web.proxy`). `{command} --describe` shows the whole grant and which tools act where.",
                        host.join(", "),
                        asked.join(", "),
                        match (h.every_pane, h.named == Named::None) {
                            (true, _) =>
                                "`--hosts NAME[,NAME...]`, which names the hosts the grant reaches and adds `hosts.call`; no level includes either",
                            (false, true) =>
                                "hosts named with `--hosts NAME[,NAME...]` and every pane in the grant, which this registration does not give",
                            (false, false) =>
                                "every pane in the grant, which this registration does not give",
                        },
                        if h.named == Named::None {
                            " (NAME: a host's name, several with commas, or `all`)"
                        } else {
                            ""
                        }
                    )
                };
                self = self.holding(h, pages_how, &hosts);
            }
            None => self.notes.push(
                "its command is not `dream mcp`, so the level it runs at is not known here".into(),
            ),
        }
        self
    }

    /// `hosts` says where this harness's tools act.
    fn holding(mut self, h: Held, pages_how: &str, hosts: &str) -> Tools {
        self.level = Some(h.level.name());
        self.capabilities = Some(Capabilities {
            pages: h.pages,
            hosts: h.hosts,
        });
        self.notes.push(h.level.explain().to_owned());
        if !h.pages {
            self.notes.push(format!(
                "pages: reading or driving a page in a web pane also needs `web.inspect`, which no level includes; {pages_how}."
            ));
        }
        self.notes.push(hosts.to_owned());
        self
    }
}

/// One harness, as `dream agents check` reports it.
#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub name: String,
    /// How Dreamer talks to it: pi, claude, codex, opencode, or acp.
    pub protocol: String,
    pub default: bool,
    /// `missing`, `logged_out`, `not_connected`, `failed`, `connected`, or
    /// `not_verified`: the first thing that stands in the way, else how
    /// far the check got.
    pub state: &'static str,
    /// The same in a sentence.
    pub summary: String,
    pub program: Program,
    pub login: Login,
    /// The harness's own terminal interface in a pane (`dream agents open`).
    pub pane: Tools,
    /// The harness as an agent session the daemon runs.
    pub session: Session,
    /// Commands that take the next step. Nothing here runs them.
    pub next: Vec<String>,
    /// What to do once they ran.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub then: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Program {
    pub found: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Where it was looked for.
    pub looked: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Login {
    /// `ready`, `logged_out`, or `not_verified`.
    pub state: &'static str,
    /// The harness's own words, or why it was not asked.
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Session {
    /// Where a session's tools come from.
    pub tools: &'static str,
    pub detail: String,
}

/// What stays the same for every harness of one run.
struct Context {
    /// Whether the daemon answers on its socket.
    daemon: bool,
    /// `dream` as a harness would find it: the bare name when it is on
    /// `PATH`, else this program's path.
    dream: String,
}

fn shell_word(s: &str) -> String {
    if !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-+=:".contains(c))
    {
        s.to_owned()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// The harness's program as the user would type it.
fn typed(c: &HarnessCheck, h: &Harness) -> String {
    match &h.command {
        Some(argv) => argv
            .iter()
            .map(|a| shell_word(a))
            .collect::<Vec<_>>()
            .join(" "),
        None => c.protocol.to_owned(),
    }
}

const DAEMON_DOWN: &str = "Dreamer's daemon is not running, so no server was started to check; start it with `dream ensure-running` and run this again";

/// Claude Code: its own check of the server it has registered.
fn claude_tools(program: &Path, pre: &[String], cx: &Context) -> Tools {
    if !cx.daemon {
        return Tools::not_verified(DAEMON_DOWN);
    }
    let get = |name: &str| ask(program, pre, &["mcp", "get", name], ASK_LIMIT);
    let mut name = "dreamer".to_owned();
    let mut answer = get(&name);
    if let Ok((false, text)) = &answer {
        match claude_other_name(text) {
            Some(other) => {
                name = other;
                answer = get(&name);
            }
            None if text.contains("No MCP server named") => {
                return Tools::new(
                    "not_registered",
                    "Claude Code has no MCP server named `dreamer` here (`claude mcp get dreamer`)",
                );
            }
            None => {}
        }
    }
    let by = format!("claude mcp get {name}");
    let pages = "add `--web-inspect` to the registered command";
    match answer {
        Err(e) => Tools::not_verified(e),
        Ok((_, text)) => match parse_claude_get(&text) {
            None => Tools::not_verified(format!(
                "`{by}` gave no status this version of Dreamer reads: {}",
                text.lines().next().unwrap_or_default()
            )),
            Some(r) => {
                let mut t = match &r.health {
                    Health::Connected => {
                        Tools::new("connected", "Claude Code connected to the server")
                    }
                    Health::Failed(why) => Tools::new(
                        "failed",
                        format!("Claude Code could not connect to the server: {why}"),
                    ),
                    Health::NotChecked(why) => Tools::not_verified(format!(
                        "Claude Code lists the server and did not connect to it: {why}"
                    )),
                    Health::Listed => Tools::not_verified("Claude Code lists the server"),
                }
                .with(&r, pages);
                t.checked_by = Some(by);
                t
            }
        },
    }
}

/// Codex lists its servers and does not start them outside a session, so
/// the registered command is started here.
fn codex_tools(program: &Path, pre: &[String], cx: &Context) -> Tools {
    let by = "codex mcp list --json";
    let r = match ask(program, pre, &["mcp", "list", "--json"], ASK_LIMIT) {
        Err(e) => return Tools::not_verified(e),
        Ok((false, text)) => {
            return Tools::not_verified(format!(
                "`{by}` failed: {}",
                text.lines().next().unwrap_or_default()
            ));
        }
        Ok((true, text)) => match parse_codex_list(&text) {
            Err(e) => return Tools::not_verified(e),
            Ok(None) => {
                return Tools::new(
                    "not_registered",
                    format!("Codex has no MCP server that runs `dream mcp` (`{by}`)"),
                );
            }
            Ok(Some(r)) => r,
        },
    };
    let pages = "add `--web-inspect` to the registered command";
    let listed = |t: Tools| {
        let mut t = t.with(&r, pages);
        t.checked_by = Some(by.to_owned());
        t
    };
    if let Health::NotChecked(why) = &r.health {
        return listed(Tools::not_verified(format!(
            "Codex lists the server and will not start it: {why}"
        )));
    }
    if !is_dream_mcp(&r.command) {
        return listed(Tools::not_verified(
            "Codex lists the server; Codex does not check its servers outside a session, and this command starts only `dream mcp` itself",
        ));
    }
    // Codex gives a server few of its own variables. A daemon reached
    // through `DREAMER_RUNTIME_DIR` here is not the one the server would
    // reach from Codex unless the registration carries the variable.
    let var = "DREAMER_RUNTIME_DIR";
    if std::env::var_os(var).is_some_and(|v| !v.is_empty())
        && !r.env.iter().any(|(k, _)| k == var)
        && !r.passes.iter().any(|k| k == var)
    {
        return listed(Tools::not_verified(format!(
            "this shell sets {var}, and the server Codex has registered is not given it, so from Codex it would reach another daemon; register it with `--env {var}=...` (docs/mcp.md)"
        )));
    }
    if !cx.daemon {
        return listed(Tools::not_verified(DAEMON_DOWN));
    }
    match handshake(&r.command, &r.env) {
        Ok(n) => {
            let mut t = listed(Tools::new(
                "connected",
                format!(
                    "the server Codex has registered answered an MCP handshake with {n} tools (Codex does not check its servers outside a session, so this command started it)"
                ),
            ));
            t.checked_by = Some(format!("{by}, then {}", r.command.join(" ")));
            t
        }
        Err(e) => listed(Tools::new(
            "failed",
            format!("the server Codex has registered did not answer an MCP handshake: {e}"),
        )),
    }
}

/// pi takes Dreamer's tools from the extension in its profile, and
/// connects when it starts.
fn pi_tools(h: &Harness) -> Tools {
    let dir = h
        .agent_dir
        .clone()
        .unwrap_or_else(providers::pi::profile_dir);
    if !dir.join("extensions/dreamer/index.ts").is_file() {
        return Tools::new(
            "not_registered",
            format!(
                "pi's agent directory {} has no Dreamer extension",
                dir.display()
            ),
        );
    }
    let level = std::env::var("DREAMER_AGENT_LEVEL")
        .ok()
        .and_then(|l| Level::parse(&l))
        .unwrap_or(Level::Elsewhere);
    let pages = std::env::var("DREAMER_AGENT_WEB_INSPECT").is_ok_and(|v| v == "1");
    Tools::not_verified(format!(
        "pi's agent directory {} has Dreamer's extension, which connects when pi starts through `dream agents pi`; nothing connects before that",
        dir.display()
    ))
    .holding(
        Held {
            level,
            pages,
            hosts: false,
            every_pane: true,
            named: Named::None,
        },
        "set `DREAMER_AGENT_WEB_INSPECT=1` for pi",
        "hosts: the tools of pi's Dreamer extension act on this machine only; none of them takes a host.",
    )
}

fn report(c: &HarnessCheck, h: &Harness, cx: &Context) -> Report {
    let typed = typed(c, h);
    let add = format!("mcp add dreamer -- {} mcp --level elsewhere", cx.dream);
    let managed_pi = c.protocol == "pi" && h.command.is_none();
    let pane = match (&c.program, c.protocol) {
        (None, _) => Tools::not_verified("its program was not found"),
        (Some(_), "pi") => pi_tools(h),
        (Some(p), "claude") => claude_tools(p, &c.pre, cx),
        (Some(p), "codex") => codex_tools(p, &c.pre, cx),
        (Some(_), "opencode") => Tools::not_verified(
            "this version of Dreamer does not read opencode's list of MCP servers; `opencode mcp list` shows whether it has `dreamer` and connects to it",
        ),
        (Some(_), _) => Tools::not_verified(format!(
            "Dreamer has no way to ask `{}` which MCP servers it has. If it takes MCP servers, give it one whose command is `{} mcp --level elsewhere` in its own settings (docs/mcp.md has the JSON form)",
            c.name, cx.dream
        )),
    };
    let login = match (c.program.is_some(), c.logged_in) {
        (false, _) => Login {
            state: "not_verified",
            detail: "its program was not found".into(),
        },
        (true, Some(true)) => Login {
            state: "ready",
            detail: c.login.clone(),
        },
        (true, Some(false)) => Login {
            state: "logged_out",
            detail: c.login.clone(),
        },
        (true, None) => Login {
            state: "not_verified",
            detail: c.login.clone(),
        },
    };
    let log_in = match c.protocol {
        "pi" => format!("dream agents open --harness {}", c.name),
        "claude" => format!("{typed} auth login"),
        "codex" => format!("{typed} login"),
        "opencode" => format!("{typed} auth login"),
        _ => String::new(),
    };
    let register = match c.protocol {
        "claude" | "codex" => Some(format!("{typed} {add}")),
        "opencode" => Some(format!(
            "{typed} mcp add --global dreamer -- {} mcp --level elsewhere",
            cx.dream
        )),
        _ => None,
    };
    let open = format!("dream agents open --harness {}", c.name);
    // A small thing to see the connection work.
    let try_it = "ask it to list your panes: the answer comes from Dreamer's `terminals_list` tool";
    let mut then = None;
    let mut next = Vec::new();
    let (state, summary) = if c.program.is_none() {
        if managed_pi {
            next.push("dream agents update".to_owned());
            (
                "missing",
                "pi is not installed: Dreamer installs it with `dream agents update`.".to_owned(),
            )
        } else {
            (
                "missing",
                format!(
                    "Its program was not found ({}). Install it, or set agents.{}.command in dreamer.yaml.",
                    c.looked, c.name
                ),
            )
        }
    } else if login.state == "logged_out" {
        next.push(log_in);
        if c.protocol == "pi" {
            then = Some("pi's pane runs pi's own login before pi starts".to_owned());
        }
        if pane.state == "not_registered"
            && let Some(r) = &register
        {
            next.push(r.clone());
        }
        (
            "logged_out",
            "It is logged out, so it cannot start a turn. Log in with the harness itself; Dreamer never logs in for it."
                .to_owned(),
        )
    } else {
        match pane.state {
            "connected" => {
                next.push(open);
                then = Some(try_it.to_owned());
                let level = pane.level.unwrap_or("an unknown level");
                (
                    "connected",
                    match pane.level {
                        Some("observe") => "Dreamer's tools are connected at observe: in a pane it can see your panes and cannot act in them.".to_owned(),
                        Some("own") => "Dreamer's tools are connected at own: in a pane it can see your panes and act in the ones it creates.".to_owned(),
                        Some("elsewhere") => "Dreamer's tools are connected at elsewhere: in a pane it can see your panes and act in them after you approve.".to_owned(),
                        Some("owner") => "Dreamer's tools are connected with your full authority: nothing asks before it acts.".to_owned(),
                        _ => format!("Dreamer's tools are connected ({level})."),
                    },
                )
            }
            "failed" => {
                next.push("dream status".to_owned());
                (
                    "failed",
                    "Dreamer's tools are registered and the server does not answer, so in a pane it has none of them."
                        .to_owned(),
                )
            }
            "not_registered" => {
                match (&register, c.protocol) {
                    (Some(r), _) => next.push(r.clone()),
                    (None, "pi") => next.push("dream agents profile init".to_owned()),
                    _ => {}
                }
                (
                    "not_connected",
                    "It runs, and has none of Dreamer's tools yet: in a pane it works as in any terminal and cannot see your other panes."
                        .to_owned(),
                )
            }
            _ => {
                match c.protocol {
                    "pi" => {
                        next.push(open);
                        then = Some(try_it.to_owned());
                    }
                    "opencode" => {
                        next.extend(register.clone());
                        next.push(format!("{typed} mcp list"));
                    }
                    _ => {}
                }
                (
                    "not_verified",
                    if c.protocol == "pi" {
                        "pi has Dreamer's extension in its profile; whether it connects is seen when pi starts.".to_owned()
                    } else {
                        "Whether Dreamer's tools reach it in a pane is not verified.".to_owned()
                    },
                )
            }
        }
    };
    Report {
        name: c.name.clone(),
        protocol: c.protocol.to_owned(),
        default: c.default,
        state,
        summary,
        program: Program {
            found: c.program.is_some(),
            path: c.program.as_ref().map(|p| p.display().to_string()),
            looked: c.looked.clone(),
        },
        login,
        pane,
        session: Session {
            tools: "daemon",
            detail: format!(
                "the daemon gives each session Dreamer's tools, with the session's grant (`observe` unless it is created with another); nothing is registered for it. `dream agents sessions create --harness {}` starts one",
                c.name
            ),
        },
        next,
        then,
    }
}

/// `text` wrapped to `width` columns, every line after the first indented.
fn wrapped(text: &str, indent: usize, width: usize) -> String {
    let mut out = String::new();
    let mut col = indent;
    for word in text.split_whitespace() {
        let len = word.chars().count();
        if col > indent && col + 1 + len > width {
            out.push('\n');
            out.push_str(&" ".repeat(indent));
            col = indent;
        } else if col > indent {
            out.push(' ');
            col += 1;
        }
        out.push_str(word);
        col += len;
    }
    out
}

fn print(r: &Report) {
    let field = |label: &str, text: &str| {
        println!("  {label:<15}{}", wrapped(text, 17, 100));
    };
    let star = if r.default { " (default)" } else { "" };
    let speaks = if r.name == r.protocol {
        String::new()
    } else {
        format!(" (speaks {})", r.protocol)
    };
    println!("{}{star}{speaks}", r.name);
    println!("  {}", wrapped(&r.summary, 2, 100));
    match &r.program.path {
        Some(p) => field("program:", p),
        None => field("program:", &format!("not found ({})", r.program.looked)),
    }
    if r.program.found {
        let state = r.login.state.replace('_', " ");
        // The harness's words often start with the state itself.
        if r.login.detail.starts_with(&state) || r.login.detail.is_empty() {
            field("login:", &r.login.detail);
        } else {
            field("login:", &format!("{state} ({})", r.login.detail));
        }
        let state = match r.pane.state {
            "connected" => "tools connected",
            "failed" => "tools not answering",
            "not_registered" => "no Dreamer tools",
            _ => "tools not verified",
        };
        let level = r.pane.level.map(|l| format!(" at {l}")).unwrap_or_default();
        field("in a pane:", &format!("{state}{level}: {}", r.pane.detail));
        if let Some(server) = &r.pane.server {
            field(
                "",
                &format!("registered as `{server}`: {}", r.pane.command.join(" ")),
            );
        }
        for n in &r.pane.notes {
            field("", n);
        }
        field("as a session:", &r.session.detail);
    }
    for (i, n) in r.next.iter().enumerate() {
        println!("  {:<15}{n}", if i == 0 { "next:" } else { "" });
    }
    if let Some(t) = &r.then {
        field("then:", t);
    }
}

/// `dream agents check [HARNESS] [--json]`.
pub fn run(args: &[String]) -> Result<(), String> {
    let mut json_out = false;
    let mut only = None;
    for a in args {
        match a.as_str() {
            "--json" => json_out = true,
            name if !name.starts_with('-') && only.is_none() => only = Some(name.to_owned()),
            _ => return Err(USAGE.into()),
        }
    }
    let settings = crate::harness::agent_settings()?;
    let all = settings.all();
    if let Some(name) = &only
        && !all.iter().any(|(n, _)| n == name)
    {
        return Err(format!(
            "no harness `{name}` in the settings (agents: has {})",
            all.iter()
                .map(|(n, _)| n.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    // The daemon, and the hosts it knows: where a tool given `host` can
    // act.
    let (daemon, hosts) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?
        .block_on(async {
            let Ok(c) = client::Client::connect(&platform::socket_path(), "cli").await else {
                return (false, None);
            };
            let hosts = match c.call(api::Request::HostsList(api::Empty {})).await {
                Ok(api::Response::HostsList(l)) => Some(
                    l.hosts
                        .iter()
                        .map(|h| {
                            let state = match api::LinkState::try_from(h.state) {
                                Ok(api::LinkState::Unspecified) => "not connected",
                                Ok(s) => s.name(),
                                Err(_) => "unknown",
                            };
                            (h.name.clone(), state)
                        })
                        .collect::<Vec<_>>(),
                ),
                _ => None,
            };
            (true, hosts)
        });
    let cx = Context {
        daemon,
        dream: match providers::locate_in_path("dream") {
            Some(_) => "dream".to_owned(),
            None => std::env::current_exe()
                .unwrap_or_else(|_| PathBuf::from("dream"))
                .display()
                .to_string(),
        },
    };
    let reports: Vec<Report> = crate::harness::check_named(&settings, only.as_deref())
        .iter()
        .map(|c| {
            let h = all
                .iter()
                .find(|(n, _)| *n == c.name)
                .map(|(_, h)| h.clone())
                .unwrap_or_default();
            report(c, &h, &cx)
        })
        .collect();
    let host_tools = crate::mcp::host_tools();
    if json_out {
        let v = json!({
            "default": settings.default_harness(),
            "daemon": { "running": daemon },
            "hosts": hosts.as_ref().map(|hosts| {
                hosts
                    .iter()
                    .map(|(name, state)| json!({ "name": name, "state": state }))
                    .collect::<Vec<_>>()
            }),
            "host_tools": { "host": host_tools.0, "hosts": host_tools.1 },
            "harnesses": reports,
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    println!(
        "Dreamer's daemon: {}",
        if daemon {
            "running"
        } else {
            "not running (start it with `dream ensure-running`)"
        }
    );
    if let Some(hosts) = &hosts {
        let known = if hosts.is_empty() {
            "none known; every tool acts on this machine".to_owned()
        } else {
            hosts
                .iter()
                .map(|(name, state)| format!("{name} ({state})"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        println!("{}", wrapped(&format!("Remote hosts: {known}"), 2, 100));
    }
    for r in &reports {
        println!();
        print(r);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_owned).collect()
    }

    // Claude Code 2.1.358 printed these for `claude mcp get dreamer`.
    const CLAUDE_CONNECTED: &str = "dreamer:\n  Scope: Local config (private to you in this project)\n  Status: ✔ Connected\n  Type: stdio\n  Command: /opt/dreamer/bin/dream\n  Args: mcp --level own\n\nTo remove this server, run: claude mcp remove dreamer -s local\n";
    const CLAUDE_FAILED: &str = "dreamer:\n  Scope: Local config (private to you in this project)\n  Status: ✘ Failed to connect\n  Issue: CONNECTION_CLOSED: Connection closed\n  Type: stdio\n  Command: dream\n  Args: mcp --level observe\n";

    #[test]
    fn claude_codes_own_check_is_read_as_it_prints_it() {
        let r = parse_claude_get(CLAUDE_CONNECTED).expect("connected");
        assert_eq!(r.name, "dreamer");
        assert_eq!(r.health, Health::Connected);
        assert_eq!(r.command, words("/opt/dreamer/bin/dream mcp --level own"));
        let r = parse_claude_get(CLAUDE_FAILED).expect("failed");
        assert_eq!(
            r.health,
            Health::Failed("CONNECTION_CLOSED: Connection closed".into())
        );
        // A status that is neither is never read as a connection.
        for status in ["⏸ Pending approval", "Not checked", "Disconnected"] {
            let text = CLAUDE_CONNECTED.replace("✔ Connected", status);
            let r = parse_claude_get(&text).expect("listed");
            assert!(matches!(r.health, Health::NotChecked(_)), "{status}");
        }
        assert_eq!(parse_claude_get("No MCP server named \"dreamer\".\n"), None);
        assert_eq!(
            claude_other_name(
                "No MCP server named \"dreamer\". Configured servers: github, plugin:dreamer:dreamer"
            )
            .as_deref(),
            Some("plugin:dreamer:dreamer")
        );
        assert_eq!(
            claude_other_name("No MCP server named \"dreamer\". Configured servers: github"),
            None
        );
    }

    #[test]
    fn codexs_list_gives_the_server_that_runs_dream() {
        // Codex 0.158 printed this shape for `codex mcp list --json`.
        let text = r#"[
          {"name":"github","enabled":true,"disabled_reason":null,
           "transport":{"type":"streamable_http","url":"https://example.invalid/mcp"},"auth_status":"unsupported"},
          {"name":"term","enabled":true,"disabled_reason":null,
           "transport":{"type":"stdio","command":"/opt/dreamer/bin/dream","args":["mcp","--level","observe"],
                        "env":{"DREAMER_RUNTIME_DIR":"/run/d"},"env_vars":["HOME"],"cwd":null},
           "startup_timeout_sec":null,"tool_timeout_sec":null,"auth_status":"unsupported"}
        ]"#;
        let r = parse_codex_list(text).expect("json").expect("found");
        assert_eq!(r.name, "term");
        assert_eq!(r.health, Health::Listed);
        assert_eq!(
            r.env,
            [("DREAMER_RUNTIME_DIR".to_owned(), "/run/d".to_owned())]
        );
        assert_eq!(r.passes, ["HOME"]);
        assert_eq!(held(&r.command).map(|h| h.level), Some(Level::Observe));
        assert_eq!(parse_codex_list("[]").expect("json"), None);
        let off = text.replace(
            "\"name\":\"term\",\"enabled\":true",
            "\"name\":\"term\",\"enabled\":false",
        );
        let r = parse_codex_list(&off).expect("json").expect("found");
        assert!(matches!(r.health, Health::NotChecked(_)));
        assert!(parse_codex_list("WARNING: not json").is_err());
    }

    #[test]
    fn the_registered_options_say_the_level_and_what_it_lacks() {
        let h = |s: &str| held(&words(s)).expect("dream mcp");
        let own = h("dream mcp --level own");
        assert_eq!(
            (own.level, own.pages, own.hosts),
            (Level::Own, false, false)
        );
        let web = h("/usr/local/bin/dream mcp --level elsewhere --web-inspect");
        assert_eq!((web.level, web.pages), (Level::Elsewhere, true));
        // No option at all is the user's own authority.
        let owner = h("dream mcp");
        assert_eq!(
            (owner.level, owner.pages, owner.hosts),
            (Level::Owner, true, true)
        );
        // Reaching a host takes hosts named with `--hosts` and every pane;
        // `hosts.call` alone names none.
        let narrow = h("dream mcp --method terminal.read --method hosts.call --pane %3");
        assert_eq!(
            (narrow.level, narrow.pages, narrow.hosts),
            (Level::Narrowed, false, false)
        );
        assert!(!h("dream mcp --method terminal.read --method hosts.call --all-panes").hosts);
        let reaching = h("dream mcp --level observe --hosts devbox,build");
        assert_eq!(
            (reaching.level, reaching.pages, reaching.hosts),
            (Level::Observe, false, true)
        );
        assert_eq!(
            reaching.named,
            Named::These(vec!["devbox".into(), "build".into()])
        );
        assert_eq!(
            h("dream mcp --level observe --hosts all").named,
            Named::Every
        );
        // As registered before hosts were named: every host, and said so.
        let bare = h("dream mcp --level observe --hosts");
        assert!(bare.hosts);
        assert_eq!(bare.named, Named::EveryUnnamed);
        assert!(!h("dream mcp --level own --pane %3 --hosts devbox").hosts);
        // `--hosts` alone narrows nothing.
        assert_eq!(h("dream mcp --hosts").level, Level::Owner);
        // Another program's level is not guessed.
        assert_eq!(held(&words("wrapper mcp --level own")), None);
    }
}
