//! `dream mcp`: an MCP server on standard input and output,
//! so an MCP client (an agent) can use Dreamer's tools.
//!
//! Every tool is one typed API call over an ordinary connection to the
//! daemon, so the daemon's checks (grants, targets, bounds) apply exactly
//! as for any client. With `--method`, `--pane`, or `--all-panes` the
//! connection first narrows its own grant (`grants.narrow`) to just that,
//! before any tool runs; it can never widen afterwards. A refused or
//! failed call is a tool error the agent can read, never a crash.
//! `tools/list` holds only the tools that grant lets it call.
//!
//! Tools act on this machine. The few that reach a connected host say so
//! in their parameters (`host`, `hosts`), and everything said about hosts
//! (`--describe`, the `initialize` instructions, a refusal's advice) is
//! read from those parameters and the grant, never from a list kept here.
//! A narrowed grant reaches the hosts `--hosts` names, and the host's
//! daemon checks each forwarded call against the same grant.
//!
//! The app tools (`app_*`) build packages with `dream app` in a directory
//! inside the apps directory (appdir.rs), which needs no daemon; an image
//! preview and launching an app are calls on this connection like the
//! rest, and installing is allowed when its grant may launch apps.

use std::sync::Arc;

use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock};
use rmcp::{ErrorData, ServiceExt, schemars, tool, tool_router};
use serde::Deserialize;
use serde_json::Value;

use crate::daemon::DaemonArgs;
use crate::remote::session;

/// Lines a read returns at most.
const MAX_LINES: u32 = 500;
/// The idle time of a lease this server takes.
const LEASE_MS: u32 = 120_000;

#[derive(Clone)]
struct Dreamer {
    client: Arc<client::Client>,
    /// Interaction leases this session holds, by pane.
    leases: Arc<tokio::sync::Mutex<Leases>>,
    /// Where the app tools work (see appdir.rs), or why they cannot.
    apps_root: Result<std::path::PathBuf, String>,
    /// Whether this server may install apps, or why not: installing
    /// needs the grant that launches them.
    install: Result<(), String>,
    /// The pane the agent runs in (`TMUX_PANE`): apps open beside it.
    own_pane: Option<u32>,
    /// This connection's grant once narrowed (`grants.current`): the
    /// tools it lists are those it may call.
    grant: api::Grant,
    /// How it was started: what an explanation of its grant quotes.
    setup: Setup,
}

/// How this server was started.
#[derive(Clone, Default)]
struct Setup {
    /// The grant options it was given, as typed.
    options: Vec<String>,
    /// Started inside an agent session: the grant is the session's.
    session: bool,
}

#[derive(Default)]
struct Leases {
    held: std::collections::HashMap<u32, String>,
    /// Panes a person typed into while this session held their lease: it
    /// does not type there again.
    taken_over: std::collections::HashSet<u32>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct ReadPane {
    /// The pane id (the number in %N).
    pane: u32,
    /// How many history lines above the screen (default 50, at most 500).
    lines: Option<u32>,
    /// A connected host's name (see list_hosts); without one, this host.
    host: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct OnHost {
    /// A connected host's name (see list_hosts); without one, this host.
    host: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct JobOnHost {
    /// The job id start_job returned.
    id: String,
    /// The host the job was started on; without one, this host.
    host: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct CreatePane {
    /// The pane to split.
    pane: u32,
    /// "horizontal" (side by side) or "vertical" (one above the other).
    direction: Option<String>,
    /// The exact program and arguments to run; empty runs the default shell.
    #[serde(default)]
    argv: Vec<String>,
    /// The working directory.
    cwd: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct StartJob {
    /// The exact program and arguments; no shell.
    argv: Vec<String>,
    cwd: Option<String>,
    /// The tmux window name.
    name: Option<String>,
    /// A connected host's name (see list_hosts) to run it on; without one,
    /// this host.
    host: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct SendInput {
    pane: u32,
    /// Text typed into the pane exactly as given; include "\n" to press Enter.
    text: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct ById {
    /// The action or job id.
    id: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct ListRuns {
    /// Connected hosts to ask too; "*" means every live host.
    #[serde(default)]
    hosts: Vec<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct MovePanes {
    /// The panes to move, in order.
    panes: Vec<u32>,
    /// The window to gather them in: an existing window with this name in
    /// the first pane's session, else a new one.
    window: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct FindLines {
    /// Plain text to find (case-insensitive), unless `regex` is set.
    text: String,
    /// Treat `text` as a regular expression.
    #[serde(default)]
    regex: bool,
    /// The panes to search; empty searches every pane the grant allows.
    #[serde(default)]
    panes: Vec<u32>,
    /// How many of each pane's newest lines to search (default 200).
    lines: Option<u32>,
    /// Connected hosts to search too (all their panes); "*" means every
    /// live host. Each match names its host.
    #[serde(default)]
    hosts: Vec<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct WatchLines {
    /// The filter's name: letters, digits, `-`, `_`, or `.`; unique.
    name: String,
    /// Plain text to match (case-insensitive), unless `regex` is set.
    text: String,
    /// Treat `text` as a regular expression.
    #[serde(default)]
    regex: bool,
    /// The panes to watch; empty watches every pane the grant allows.
    #[serde(default)]
    panes: Vec<u32>,
    /// Mark matched lines in the panes: "highlight", "dim", "fold", or
    /// "badge" (with `badge`). Without one, lines are only reported.
    mark: Option<String>,
    /// The badge's text, for mark "badge".
    badge: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct ByName {
    /// The filter's name.
    name: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct Nothing {}

/// Which panes a collector reads: exactly one of these.
#[derive(Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct CollectFrom {
    /// Every pane, including panes created later.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    all: bool,
    /// The panes of the session with this name.
    #[serde(skip_serializing_if = "Option::is_none")]
    session: Option<String>,
    /// The panes of window @N.
    #[serde(skip_serializing_if = "Option::is_none")]
    window: Option<u32>,
    /// These panes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    panes: Vec<u32>,
    /// Panes whose current command (such as cargo or pytest) matches this
    /// regular expression, while it does.
    #[serde(skip_serializing_if = "Option::is_none")]
    command: Option<String>,
}

/// What makes a row: exactly one of line, command_end, idle_ms, bell,
/// exit, or every_s.
#[derive(Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct CollectWhen {
    /// A committed output line matches this regular expression (Rust
    /// syntax); named groups (?P<name>...) become fields.
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    ignore_case: bool,
    /// A command finished (needs the shell's OSC 133 marks); the row has
    /// its exit status and the field duration_ms.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    command_end: bool,
    /// The pane wrote nothing for this many ms after writing something.
    #[serde(skip_serializing_if = "Option::is_none")]
    idle_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    bell: bool,
    /// The pane's process ended.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    exit: bool,
    /// Every this many seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    every_s: Option<u32>,
}

#[derive(Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct CollectField {
    name: String,
    /// A template: $1, ${1}, or ${name} is a group of `line`.
    value: String,
}

/// What a row keeps besides the matched line.
#[derive(Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct CollectCapture {
    /// Fields from templates over `line`'s groups.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    fields: Vec<CollectField>,
    /// The matched line is a JSON object: its members become fields.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    json: bool,
    /// Keep the pane's screen.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    screen: bool,
    /// Keep the pane's last N lines (at most 1000).
    #[serde(skip_serializing_if = "Option::is_none")]
    lines: Option<u32>,
    /// Lines before a matched line (at most 100).
    #[serde(skip_serializing_if = "Option::is_none")]
    before: Option<u32>,
    /// Lines after a matched line (at most 100).
    #[serde(skip_serializing_if = "Option::is_none")]
    after: Option<u32>,
}

#[derive(Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct CollectKeep {
    /// Rows kept (default 5000, at most 100000); the oldest go first.
    #[serde(skip_serializing_if = "Option::is_none")]
    rows: Option<u32>,
    /// Rows older than this many seconds go (default 7 days).
    #[serde(skip_serializing_if = "Option::is_none")]
    max_age_s: Option<u64>,
}

#[derive(Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct CollectorCreate {
    /// Letters, digits, `-`, `_`, or `.`; unique. Defaults to the
    /// preset's name.
    #[serde(default)]
    name: String,
    /// A shipped definition to start from: errors, test-failures,
    /// commands, urls, or paths. Each part given here replaces the
    /// preset's.
    #[serde(skip_serializing_if = "Option::is_none")]
    preset: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    from: Option<CollectFrom>,
    #[serde(skip_serializing_if = "Option::is_none")]
    when: Option<CollectWhen>,
    #[serde(skip_serializing_if = "Option::is_none")]
    capture: Option<CollectCapture>,
    #[serde(skip_serializing_if = "Option::is_none")]
    keep: Option<CollectKeep>,
    /// Rows per second per pane (default 10); more are dropped and
    /// counted.
    #[serde(skip_serializing_if = "Option::is_none")]
    per_second: Option<u32>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct CollectorQuery {
    /// The collector's name.
    name: String,
    /// Only rows from these panes.
    #[serde(default)]
    panes: Vec<u32>,
    /// Only rows with each of these fields at exactly this value, such as
    /// {"severity": "error"}.
    #[serde(default)]
    fields: std::collections::BTreeMap<String, String>,
    /// Only rows from the last this many seconds.
    since_s: Option<u64>,
    /// Only rows after this row id (the first `limit` of them): pick up
    /// where you left off.
    after: Option<u64>,
    /// Rows returned at most (default 100, at most 10000); without
    /// `after`, the newest.
    limit: Option<u32>,
    /// Count rows by a field, or by pane, session, window, cwd, command,
    /// or trigger, instead of listing them.
    group_by: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct CollectorStop {
    /// The collector's name.
    name: String,
    /// Also delete its definition and rows.
    #[serde(default)]
    delete: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct MemoryRecall {
    /// Words to look for; empty returns the newest memories.
    #[serde(default)]
    query: String,
    /// Only this scope: user, host, project, or session. Default: every
    /// scope this session reaches.
    scope: Option<String>,
    /// How many at most (default 10, at most 100).
    limit: Option<u32>,
    /// The project's directory; default the directory this server runs in.
    cwd: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct MemoryRemember {
    /// The fact, in a sentence or a short paragraph.
    text: String,
    /// What it is about: user (the user's role, preferences, knowledge),
    /// feedback (guidance on how to work), project (decisions, people,
    /// dates in the work), or reference (where to find something).
    kind: String,
    /// Who it applies to: user (everywhere), host (this machine), project
    /// (this project), or session (this session only).
    scope: String,
    /// A short title; default the text's first line.
    title: Option<String>,
    /// One line saying what it is about, for the index.
    description: Option<String>,
    /// Paths, URLs, or other memories' ids.
    #[serde(default)]
    links: Vec<String>,
    /// The project's directory; default the directory this server runs in.
    cwd: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct MemoryForget {
    /// The memory's id, such as project/small-commits.
    id: String,
    /// The project's directory; default the directory this server runs in.
    cwd: Option<String>,
}

/// The memory context of this server: `cwd` (else its own directory) and
/// the agent session it runs for (`DREAMER_SESSION_ID`).
fn memory_context(cwd: Option<String>) -> api::MemoryContext {
    let cwd = cwd
        .filter(|c| !c.is_empty())
        .or_else(|| {
            std::env::current_dir()
                .ok()
                .map(|d| d.display().to_string())
        })
        .map(|d| std::path::absolute(&d).map_or(d, |a| a.display().to_string()));
    api::MemoryContext {
        cwd,
        session: std::env::var("DREAMER_SESSION_ID")
            .ok()
            .filter(|s| !s.is_empty()),
    }
}

fn memory_scope(name: &str) -> Result<i32, String> {
    api::MemoryScope::from_name(name)
        .filter(|s| *s != api::MemoryScope::Unspecified)
        .map(|s| s as i32)
        .ok_or_else(|| format!("scope `{name}`: use user, host, project, or session"))
}

#[derive(Deserialize, schemars::JsonSchema)]
struct TerminalRead {
    /// The pane id (the number in %N).
    pane: u32,
    /// Return the last this many lines (history and screen, at most 2000)
    /// instead of the screen.
    lines: Option<u32>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct TerminalSearch {
    /// A regular expression, or plain text with `literal`.
    pattern: String,
    #[serde(default)]
    literal: bool,
    #[serde(default)]
    ignore_case: bool,
    /// The panes to search; empty searches every pane but your own.
    #[serde(default)]
    panes: Vec<u32>,
    /// How many of each pane's newest lines to search (default 200, at
    /// most 2000).
    lines: Option<u32>,
    /// Matches returned at most (default 100, at most 1000).
    max_matches: Option<u32>,
    /// Bytes of matching lines returned at most (default 65536).
    max_bytes: Option<u32>,
    /// Time budget in ms (default 2000, at most 10000).
    timeout_ms: Option<u32>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct TerminalWatch {
    pane: u32,
    /// Wait for a line matching this regular expression (or plain text with
    /// `literal`) in output written from now on.
    pattern: Option<String>,
    #[serde(default)]
    literal: bool,
    #[serde(default)]
    ignore_case: bool,
    /// Or until the pane writes nothing for this many ms.
    quiet_ms: Option<u32>,
    /// Or until the pane's program ends.
    #[serde(default)]
    exit: bool,
    /// Give up after this many ms (default 30000, at most 600000).
    timeout_ms: Option<u32>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct TerminalRun {
    /// The exact program and arguments; no shell. Give this or `command`.
    #[serde(default)]
    argv: Vec<String>,
    /// A shell command line, run with /bin/sh -c. Give this or `argv`.
    command: Option<String>,
    cwd: Option<String>,
    /// Split this pane for it instead of opening a new window.
    split: Option<u32>,
    /// For split: "vertical" (default) or "horizontal".
    direction: Option<String>,
    /// The new window's name.
    name: Option<String>,
    /// How long to wait in ms (default 60000, at most 600000); it keeps
    /// running after that.
    timeout_ms: Option<u32>,
    /// Output lines returned at most, the newest (default 200).
    lines: Option<u32>,
    /// Keep the window or pane after it ends. By default a run that ends
    /// within the wait closes it once the output is returned.
    #[serde(default)]
    keep: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct TerminalSend {
    pane: u32,
    /// Text typed exactly as given.
    text: Option<String>,
    /// Text pasted (bracketed if the program asked for that).
    paste: Option<String>,
    /// Press Enter afterwards.
    #[serde(default)]
    enter: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct LayoutSplit {
    /// The pane to split.
    pane: u32,
    /// "vertical" (one above the other, default) or "horizontal".
    direction: Option<String>,
    /// The exact program and arguments; empty runs the default shell.
    #[serde(default)]
    argv: Vec<String>,
    cwd: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct PaneOrWindow {
    /// A pane id; give this or `window`.
    pane: Option<u32>,
    /// A window id (the number in @N); give this or `pane`.
    window: Option<u32>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct LayoutRename {
    /// A window id; give this or `session`.
    window: Option<u32>,
    /// A session id (the number in $N); give this or `window`.
    session: Option<u32>,
    name: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct LayoutMove {
    pane: u32,
    /// The window to move it into; give this or `new_window`.
    window: Option<u32>,
    /// The name of a new window of its own; give this or `window`.
    new_window: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct OnePane {
    pane: u32,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct AppNew {
    /// The app's name: lowercase letters, digits, and -, starting with a
    /// letter. Its id is local.NAME.
    name: String,
    /// "table" (default), "form", "monitor", "browse", "chat", "window",
    /// or "web-rust".
    template: Option<String>,
    /// The package directory, inside the apps directory; default NAME.
    dir: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct AppDir {
    /// The package directory, inside the apps directory.
    dir: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct AppPreview {
    /// The package directory, inside the apps directory.
    dir: String,
    /// "text" (default): the app drawn from its fixtures as text. "image":
    /// the desktop's drawing of it as a PNG; needs a running Dreamer window.
    mode: Option<String>,
    /// For text: WIDTHxHEIGHT, such as 80x24.
    size: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct AppTest {
    /// The package directory, inside the apps directory.
    dir: String,
    /// Record the screens drawn now as the expected ones, after a
    /// deliberate change.
    #[serde(default)]
    update: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct AppInstall {
    /// The package directory, inside the apps directory.
    dir: String,
    /// The installed name; default the app's id.
    name: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct AppSearch {
    /// Words to look for in ids, titles and descriptions; all must
    /// match. Empty lists every app.
    #[serde(default)]
    words: Vec<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct AppVersions {
    /// The app's id (or its installed name).
    id: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct AppInfo {
    /// The app's id (or its installed name).
    id: String,
    /// A version in the registry; default the installed one.
    version: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct AppRollback {
    /// The installed name (what app_install said).
    name: String,
    /// A version in the registry; default the one installed before.
    version: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct AppRemove {
    /// The installed name (what app_install said).
    name: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct AppPrune {
    /// Keep what the environment's last this many saves hold; default 20.
    keep: Option<u32>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct AppLaunch {
    /// The installed name (what app_install said).
    name: String,
    /// Open it beside this pane; default the pane this agent runs in.
    beside: Option<u32>,
    /// Open it in a new window instead.
    #[serde(default)]
    new_window: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct BrowserOpen {
    /// The address, as typed into a browser's address bar: a URL,
    /// example.com, localhost:3000, or an absolute file path.
    url: String,
    /// Load it in this web pane (one you opened) instead of a new one.
    pane: Option<u32>,
    /// Open the new pane beside this pane; default the pane this agent
    /// runs in.
    beside: Option<u32>,
    /// Open it in a new window instead.
    #[serde(default)]
    new_window: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct WebRead {
    /// A web pane, or the pane of a web app.
    pane: u32,
    /// Also the page's accessibility tree: each node's id (for web_click
    /// and web_type), depth, role, name, and value.
    #[serde(default)]
    tree: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct WebPane {
    /// A web pane, or the pane of a web app.
    pane: u32,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct WebClick {
    /// A web pane, or the pane of a web app.
    pane: u32,
    /// The element: a node id from web_read's tree.
    node: Option<u64>,
    /// Or the element: a CSS selector (its first match).
    selector: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct WebType {
    /// A web pane, or the pane of a web app.
    pane: u32,
    /// The text, inserted at the caret.
    text: String,
    /// The element to focus first: a node id from web_read's tree.
    node: Option<u64>,
    /// Or the element to focus first: a CSS selector (its first match).
    selector: Option<String>,
    /// Then press Enter, which submits a form from one of its fields.
    #[serde(default)]
    submit: bool,
}

fn direction(d: Option<&str>) -> Result<api::SplitDirection, String> {
    match d {
        None | Some("vertical") => Ok(api::SplitDirection::Vertical),
        Some("horizontal") => Ok(api::SplitDirection::Horizontal),
        Some(other) => Err(format!("direction `{other}`: use horizontal or vertical")),
    }
}

fn text(v: Value) -> CallToolResult {
    let mut r = CallToolResult::success(vec![ContentBlock::text(v.to_string())]);
    r.structured_content = Some(v);
    r
}

fn failed(why: String) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(why)])
}

impl Dreamer {
    async fn topology(&self) -> Result<api::Topology, String> {
        match self
            .client
            .call(api::Request::TmuxTopology(api::TopologyParams::default()))
            .await
        {
            Ok(api::Response::TmuxTopology(t)) => Ok(t),
            Ok(_) => Err("tmux.topology: unexpected answer".into()),
            Err(e) => Err(format!("tmux.topology: {e}")),
        }
    }

    async fn submit(&self, kind: api::action::Kind) -> Result<api::ActionRecord, String> {
        match self
            .client
            .call(api::Request::ActionsSubmit(api::SubmitAction {
                action: Some(api::Action { kind: Some(kind) }),
                ..api::SubmitAction::default()
            }))
            .await
        {
            Ok(api::Response::ActionsSubmit(r)) => Ok(r),
            Ok(_) => Err("actions.submit: unexpected answer".into()),
            Err(e) => Err(e.to_string()),
        }
    }

    /// One typed call, here or (with `host`) forwarded to that connected
    /// host's daemon, under the same grant checks: a forwarded call is a
    /// `hosts.call`, which this connection's grant must allow for that
    /// host, and which the host's daemon checks against the same grant.
    async fn call_on(
        &self,
        host: Option<String>,
        request: api::Request,
    ) -> Result<CallToolResult, ErrorData> {
        let Some(name) = host.filter(|h| !h.is_empty()) else {
            return self.call(request).await;
        };
        let method = request.method();
        let reply = self
            .client
            .call(api::Request::HostsCall(api::HostCall {
                name: name.clone(),
                method: method.to_owned(),
                payload: request.encode(),
            }))
            .await;
        Ok(match reply {
            Ok(api::Response::HostsCall(r)) => match api::Response::decode(method, &r.payload) {
                Ok(v) => {
                    let mut j = v.to_json();
                    if let Some(o) = j.as_object_mut() {
                        o.insert("host".into(), serde_json::Value::String(name));
                    }
                    text(j)
                }
                Err(e) => failed(format!("{name}: {method}: undecodable reply: {e}")),
            },
            Ok(_) => failed("hosts.call: unexpected answer".into()),
            Err(e) => failed(self.host_refusal(&name, method, &e)),
        })
    }

    /// Why a call for the host `name` failed, with what to do about it
    /// when the cause is this server's grant or the host's connection.
    fn host_refusal(&self, name: &str, method: &str, e: &client::ClientError) -> String {
        let said = format!("{name}: {method}: {e}");
        let client::ClientError::Rpc(rpc) = e else {
            return said;
        };
        let hosts = if offers(&self.grant, false, "list_hosts") {
            "list_hosts shows the hosts Dreamer knows, which are connected, and why one is not"
        } else {
            "`dream hosts list` shows the user the hosts Dreamer knows, which are connected, and why one is not"
        };
        if rpc.code == api::code::FORBIDDEN
            && (!forwards(&self.grant) || unnamed_host(&rpc.message) == Some(name))
        {
            format!(
                "{said}. Nothing ran on `{name}`: a call with `host` is forwarded to that host's daemon, which takes `{}`, the host among those this server's grant names, and every pane in the grant. {}",
                api::method::HOSTS_CALL,
                how_to_forward(&self.grant, &self.setup, Some(name))
            )
        } else if rpc.code == api::code::NOT_FOUND
            && rpc.message == format!("no host named `{name}`")
        {
            format!(
                "{said}. Nothing ran: `host` takes the name of a connected host. {hosts}; the user connects one with `dream hosts connect {name}`. Without `host` the tool acts on this machine."
            )
        } else if rpc.code == api::code::UNAVAILABLE
            && rpc
                .message
                .starts_with(&format!("host `{name}` is not connected"))
        {
            format!("{said}. Nothing ran. {hosts}. Without `host` the tool acts on this machine.")
        } else {
            said
        }
    }

    /// Why a call failed; for a host in `hosts` that the grant does not
    /// name, with how to add it.
    fn refusal(&self, e: &client::ClientError) -> String {
        if let client::ClientError::Rpc(rpc) = e
            && rpc.code == api::code::FORBIDDEN
            && let Some(name) = unnamed_host(&rpc.message)
        {
            return format!(
                "{e}. Nothing ran: `hosts` asks only the hosts this server's grant names. {}",
                how_to_forward(&self.grant, &self.setup, Some(name))
            );
        }
        e.to_string()
    }

    /// One layout action; a tool error unless it completed.
    async fn act(&self, kind: api::action::Kind) -> Result<CallToolResult, ErrorData> {
        Ok(match self.submit(kind).await {
            Ok(r) => {
                let done = r.state == api::ActionState::Completed as i32;
                let mut out = text(serde_json::to_value(&r).unwrap_or_default());
                if !done {
                    out.is_error = Some(true);
                }
                out
            }
            Err(e) => failed(e),
        })
    }

    /// Send input events to a pane as automation: under this session's
    /// lease on the pane, taken on first use. A person typing there revokes
    /// it, and this session then leaves the pane alone.
    async fn type_into(
        &self,
        pane: u32,
        events: Vec<api::terminal_input::Event>,
    ) -> CallToolResult {
        let mut leases = self.leases.lock().await;
        if leases.taken_over.contains(&pane) {
            return failed(format!(
                "a person typed into pane %{pane} while this agent held it; ask the user before typing there again"
            ));
        }
        let mut sent = 0u64;
        let mut events = events.into_iter().peekable();
        let mut renewed = false;
        while let Some(event) = events.peek().cloned() {
            let lease = match leases.held.get(&pane) {
                Some(id) => id.clone(),
                None => match self
                    .client
                    .call(api::Request::LeasesAcquire(api::LeaseAcquire {
                        pane,
                        // Long enough to outlast waiting for an approval.
                        ttl_ms: Some(LEASE_MS),
                    }))
                    .await
                {
                    Ok(api::Response::LeasesAcquire(l)) => {
                        leases.held.insert(pane, l.id.clone());
                        l.id
                    }
                    Ok(_) => return failed("leases.acquire: unexpected answer".into()),
                    Err(e) => return failed(format!("leases.acquire: {e}")),
                },
            };
            let r = self
                .client
                .call(api::Request::TerminalInput(api::TerminalInput {
                    pane,
                    lease: Some(lease),
                    event: Some(event),
                    ..api::TerminalInput::default()
                }))
                .await;
            match r {
                Ok(api::Response::TerminalInput(r)) => {
                    sent += r.bytes;
                    events.next();
                }
                Ok(_) => return failed("terminal.input: unexpected answer".into()),
                Err(e) => {
                    let why = e.to_string();
                    leases.held.remove(&pane);
                    if why.contains("a person typed") {
                        leases.taken_over.insert(pane);
                        return failed(format!(
                            "{why}. A person took over pane %{pane}; ask the user before typing there again"
                        ));
                    }
                    // An expired lease is renewed once; anything else is
                    // the agent's to read.
                    if !renewed && why.contains("expired") {
                        renewed = true;
                        continue;
                    }
                    return failed(why);
                }
            }
        }
        text(serde_json::json!({ "pane": pane, "bytes": sent }))
    }

    /// A package directory inside the apps directory, as a path.
    fn app_dir(&self, dir: &str) -> Result<String, String> {
        let root = self.apps_root.as_ref().map_err(Clone::clone)?;
        crate::appdir::resolve(root, dir).map(|p| p.display().to_string())
    }

    /// `dream app ARGS`: what it printed and whether it succeeded, or why
    /// it could not run.
    /// `dream app <args>`, whose output is JSON, as a tool result.
    async fn app_json(&self, args: &[&str]) -> CallToolResult {
        match self.dream_app(args).await {
            Err(e) => failed(e),
            Ok(r) if !r.ok => failed(r.stderr),
            Ok(r) => match serde_json::from_str::<serde_json::Value>(&r.stdout) {
                Ok(v) => text(v),
                Err(_) => text(serde_json::json!({ "output": r.stdout.trim() })),
            },
        }
    }

    async fn dream_app(&self, args: &[&str]) -> Result<crate::appdir::Ran, String> {
        let mut all = vec!["app".to_owned()];
        all.extend(args.iter().map(|a| (*a).to_owned()));
        crate::appdir::dream(all).await
    }

    /// One typed call; its result as JSON, or a tool error saying why.
    async fn call(&self, request: api::Request) -> Result<CallToolResult, ErrorData> {
        Ok(match self.client.call(request).await {
            Ok(r) => text(r.to_json()),
            Err(e) => CallToolResult::error(vec![ContentBlock::text(self.refusal(&e))]),
        })
    }

    /// A search of panes' output. One of every pane leaves out the pane
    /// this agent runs in: it shows the question and the agent's own
    /// answers, which would match. Naming that pane still searches it.
    async fn search(&self, query: api::TerminalQuery) -> Result<CallToolResult, ErrorData> {
        let own = self.own_pane.filter(|_| query.panes.is_empty());
        Ok(
            match self.client.call(api::Request::TerminalQuery(query)).await {
                Ok(api::Response::TerminalQuery(mut r)) if own.is_some() => {
                    r.matches
                        .retain(|m| m.host.is_some() || Some(m.pane) != own);
                    text(api::Response::TerminalQuery(r).to_json())
                }
                Ok(r) => text(r.to_json()),
                Err(e) => CallToolResult::error(vec![ContentBlock::text(self.refusal(&e))]),
            },
        )
    }
}

/// What a tool needs from the server's grant to be listed.
enum Needs {
    /// No daemon method: it works on files in the apps directory.
    Nothing,
    /// Installing, which this server allows when its grant launches apps.
    Install,
    /// Every one of these methods.
    All(&'static [&'static str]),
    /// One of these methods.
    Any(&'static [&'static str]),
    /// This method, here or forwarded to a connected host (`hosts.call`
    /// forwards only what the grant allows here).
    OnHost(&'static str),
    /// Managing filters: `filters.manage` and content read.
    Filters,
}

/// What each tool calls. A tool missing here is never listed.
fn needs(tool: &str) -> Option<Needs> {
    use api::method as m;
    Some(match tool {
        "app_new" | "app_check" | "app_preview" | "app_test" | "app_versions" | "app_info"
        | "app_search" => Needs::Nothing,
        "app_install" | "app_rollback" | "app_remove" | "app_prune" => Needs::Install,
        "list_panes" => Needs::OnHost(m::TMUX_TOPOLOGY),
        "read_pane" => Needs::OnHost(m::TERMINAL_READ),
        "check_job" => Needs::OnHost(m::JOBS_GET),
        "list_jobs" => Needs::OnHost(m::JOBS_LIST),
        "start_job" => Needs::OnHost(m::JOBS_START),
        "list_hosts" => Needs::All(&[m::HOSTS_LIST]),
        "list_runs" => Needs::All(&[m::AGENTS_RUNS]),
        "terminals_list" => Needs::All(&[m::TERMINAL_LIST]),
        "terminal_read" => Needs::All(&[m::TERMINAL_READ]),
        "find_lines" | "terminal_search" => Needs::All(&[m::TERMINAL_QUERY]),
        "terminal_watch" => Needs::All(&[m::TERMINAL_WATCH]),
        "terminal_run" => Needs::All(&[m::TERMINAL_RUN]),
        "send_input" | "terminal_send" => Needs::All(&[m::TERMINAL_INPUT]),
        "create_pane" | "layout_split" | "layout_select" | "layout_rename" | "layout_move"
        | "layout_zoom" | "layout_close" => Needs::All(&[m::ACTIONS_SUBMIT]),
        "move_panes" => Needs::All(&[m::TMUX_TOPOLOGY, m::ACTIONS_SUBMIT]),
        "check_action" => Needs::All(&[m::ACTIONS_GET]),
        "cancel_job" => Needs::All(&[m::JOBS_CANCEL]),
        "watch_lines" | "list_filters" | "stop_filter" => Needs::Filters,
        "collector_create" => Needs::All(&[m::COLLECT_CREATE]),
        "collector_query" => Needs::All(&[m::COLLECT_QUERY]),
        "collector_list" => Needs::All(&[m::COLLECT_LIST]),
        "collector_stop" => Needs::All(&[m::COLLECT_STOP]),
        "memory_recall" => Needs::All(&[m::MEMORY_RECALL]),
        "memory_remember" => Needs::All(&[m::MEMORY_REMEMBER]),
        "memory_forget" => Needs::All(&[m::MEMORY_FORGET]),
        "browser_open" => Needs::Any(&[m::WEB_OPEN, m::WEB_NAVIGATE]),
        "web_read" => Needs::All(&[m::WEB_READ]),
        "web_click" => Needs::All(&[m::WEB_CLICK]),
        "web_type" => Needs::All(&[m::WEB_TYPE]),
        "web_screenshot" => Needs::All(&[m::WEB_SCREENSHOT]),
        "app_launch" => Needs::All(&[m::APPS_LAUNCH, m::TMUX_TOPOLOGY]),
        _ => return None,
    })
}

/// Methods that act on panes, which the `observe` level refuses.
const ACTING: [&str; 10] = [
    api::method::TERMINAL_INPUT,
    api::method::TERMINAL_RUN,
    api::method::ACTIONS_SUBMIT,
    api::method::JOBS_START,
    api::method::JOBS_CANCEL,
    api::method::APPS_LAUNCH,
    api::method::WEB_OPEN,
    api::method::WEB_NAVIGATE,
    api::method::WEB_CLICK,
    api::method::WEB_TYPE,
];

/// Methods only an agent's grant at `own` or `elsewhere` may call, of
/// the connections that are not the owner.
const AGENT_ACTING: [&str; 5] = [
    api::method::APPS_LAUNCH,
    api::method::APPS_TREE,
    api::method::APPS_CAPTURE,
    api::method::WEB_OPEN,
    api::method::WEB_NAVIGATE,
];

/// Whether `grant` allows `method`, as the daemon checks it: by name or
/// `service.*`, the page methods through `web.inspect`, and the act level.
fn may_call(grant: &api::Grant, method: &str) -> bool {
    if grant.owner {
        return true;
    }
    if AGENT_ACTING.contains(&method) && grant.level < api::ActLevel::Own as i32 {
        return false;
    }
    if ACTING.contains(&method) && grant.level == api::ActLevel::Observe as i32 {
        return false;
    }
    if api::INSPECT_METHODS.contains(&method) {
        return lists(&grant.methods, api::INSPECT_WEB);
    }
    lists(&grant.methods, method)
}

/// Whether this server lists `tool`: its grant allows what it calls.
fn offers(grant: &api::Grant, install: bool, tool: &str) -> bool {
    match needs(tool) {
        None => false,
        Some(Needs::Nothing) => true,
        Some(Needs::Install) => install,
        Some(Needs::All(ms)) => ms.iter().all(|m| may_call(grant, m)),
        Some(Needs::Any(ms)) => ms.iter().any(|m| may_call(grant, m)),
        Some(Needs::OnHost(m)) => may_call(grant, m),
        Some(Needs::Filters) => {
            grant.owner
                || (lists(&grant.methods, api::MANAGE_FILTERS)
                    && [
                        api::method::TERMINAL_QUERY,
                        api::method::TERMINAL_READ,
                        api::method::TAPS_SUBSCRIBE,
                    ]
                    .iter()
                    .any(|m| lists(&grant.methods, m)))
        }
    }
}

/// How a tool reaches a connected host, as its own parameters say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    /// `host`: the call is forwarded to that host's daemon (`hosts.call`).
    Forwarded,
    /// `hosts`: the daemon asks those hosts too, in the same call.
    Asked,
}

fn reach(tool: &rmcp::model::Tool) -> Option<Reach> {
    let takes = |name: &str| {
        tool.input_schema
            .get("properties")
            .and_then(Value::as_object)
            .is_some_and(|p| p.contains_key(name))
    };
    if takes("host") {
        Some(Reach::Forwarded)
    } else if takes("hosts") {
        Some(Reach::Asked)
    } else {
        None
    }
}

/// The names of the tools that take `host`, and of those that take
/// `hosts`, of every tool this server defines.
pub(crate) fn host_tools() -> (Vec<String>, Vec<String>) {
    let (mut host, mut hosts) = (Vec::new(), Vec::new());
    for t in Dreamer::tool_router().list_all() {
        match reach(&t) {
            Some(Reach::Forwarded) => host.push(t.name.to_string()),
            Some(Reach::Asked) => hosts.push(t.name.to_string()),
            None => {}
        }
    }
    (host, hosts)
}

/// Whether every pane is in the grant's scope, which every call that
/// leaves this machine needs.
fn every_pane(grant: &api::Grant) -> bool {
    grant.owner || grant.all_panes
}

/// The hosts `grant` reaches: every host for the owner, else those its
/// host scope names. A grant made without a scope (an agent session's,
/// from before grants named hosts) reaches every host when it holds
/// `hosts.call`, as the daemon decides.
fn named(grant: &api::Grant) -> api::HostScope {
    match &grant.hosts {
        _ if grant.owner => api::HostScope {
            all: true,
            names: Vec::new(),
        },
        Some(s) => s.clone(),
        None => api::HostScope {
            all: may_call(grant, api::method::HOSTS_CALL),
            names: Vec::new(),
        },
    }
}

/// Whether `grant` names any host at all.
fn names_a_host(grant: &api::Grant) -> bool {
    let s = named(grant);
    s.all || !s.names.is_empty()
}

/// The hosts `grant` names, in words.
fn named_words(grant: &api::Grant) -> String {
    let s = named(grant);
    if s.all {
        "every host".to_owned()
    } else if s.names.is_empty() {
        "no host".to_owned()
    } else {
        s.names.join(", ")
    }
}

/// Whether a call with `host` is forwarded under `grant`, to one of the
/// hosts it names.
fn forwards(grant: &api::Grant) -> bool {
    every_pane(grant) && may_call(grant, api::method::HOSTS_CALL) && names_a_host(grant)
}

/// Whether `hosts` asks the hosts `grant` names.
fn asks(grant: &api::Grant) -> bool {
    every_pane(grant) && names_a_host(grant)
}

/// The host the daemon refused because the grant does not name it.
fn unnamed_host(message: &str) -> Option<&str> {
    message
        .strip_prefix("host `")?
        .strip_suffix("` is not one this connection's grant names")
}

/// What `--hosts` says in the options of `dream mcp`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HostsOption {
    /// Not given.
    Absent,
    /// `--hosts all`, or `--hosts` with no value: every host.
    All,
    /// `--hosts NAME[,NAME...]`.
    Names(Vec<String>),
}

impl HostsOption {
    /// As the options say. A value is the next word unless it is another
    /// option; several `--hosts` add up.
    pub(crate) fn of(options: &[String]) -> HostsOption {
        let mut found = HostsOption::Absent;
        let mut it = options.iter().peekable();
        while let Some(a) = it.next() {
            if a != "--hosts" {
                continue;
            }
            let value = it.next_if(|v| !v.starts_with('-'));
            let mut names: Vec<String> = value
                .map(|v| {
                    v.split(',')
                        .map(str::trim)
                        .filter(|n| !n.is_empty())
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            if names.is_empty() || names.iter().any(|n| n == "all") {
                return HostsOption::All;
            }
            if let HostsOption::Names(before) = found {
                names.splice(0..0, before);
            }
            names.dedup();
            found = HostsOption::Names(names);
        }
        found
    }
}

/// The command that starts this server with what `host` needs added to
/// the grant it has now, if a command can: `hosts.call`, every pane, and
/// `host` among the hosts it names (`NAME` when no host is meant).
fn forwarding_command(grant: &api::Grant, setup: &Setup, host: Option<&str>) -> Option<String> {
    if setup.session {
        return None;
    }
    let scope = named(grant);
    let reaches = match host {
        Some(h) => scope.all || scope.names.iter().any(|n| n == h),
        None => names_a_host(grant),
    };
    if reaches && forwards(grant) {
        return None;
    }
    let mut words = vec!["dream".to_owned(), "mcp".to_owned()];
    // The options as typed, with any `--hosts` taken out: it is written
    // once, at the end, with the hosts it should name.
    let mut it = setup.options.iter().peekable();
    while let Some(a) = it.next() {
        if a == "--hosts" {
            it.next_if(|v| !v.starts_with('-'));
        } else {
            words.push(a.clone());
        }
    }
    if !every_pane(grant) {
        words.push("--all-panes".into());
    }
    words.push("--hosts".into());
    let value = match HostsOption::of(&setup.options) {
        HostsOption::All => "all".to_owned(),
        HostsOption::Names(mut names) => {
            if let Some(h) = host.filter(|h| !names.iter().any(|n| n == h)) {
                names.push(h.to_owned());
            }
            names.join(",")
        }
        HostsOption::Absent => host.unwrap_or("NAME").to_owned(),
    };
    words.push(value);
    Some(words.join(" "))
}

/// What a forwarded call may do on the host, said wherever hosts are
/// offered.
const THERE: &str = "A call forwarded to a host is checked by that host's daemon against this server's grant: its methods, act level, and approvals apply there as they do on this machine. Pages stay separate (`web.inspect`, `web.forward`, `web.proxy`).";

/// What to change so that `host` reaches connected hosts (`host`, when
/// one is meant), keeping what the grant holds now. For a grant that does
/// not forward to it.
fn how_to_forward(grant: &api::Grant, setup: &Setup, host: Option<&str>) -> String {
    let Some(command) = forwarding_command(grant, setup, host) else {
        return format!(
            "This server runs in an agent session, whose grant was set when the session was created and is never widened afterwards: ask the user for a session whose grant lists `{}`, names the host, and has every pane. {THERE}",
            api::method::HOSTS_CALL
        );
    };
    let hosts = format!(
        "`--hosts NAME[,NAME...]` names the hosts this server reaches (`--hosts all`: every host) and adds `{}` and `{}`, nothing else",
        api::method::HOSTS_LIST,
        api::method::HOSTS_CALL
    );
    let what = if every_pane(grant) {
        format!("{hosts}.")
    } else {
        format!(
            "{hosts}; `--all-panes` puts every pane of this machine in scope, which every call to a host needs."
        )
    };
    format!(
        "To add it and keep every tool this server has now, the user registers the server with this command in place of the current one: `{command}`. {what} {THERE}"
    )
}

/// Where this server's tools act, for whoever reads its grant: the user
/// (`dream mcp --describe`) and the agent (the `initialize` instructions).
#[derive(serde::Serialize)]
struct Scope {
    /// Listed tools that take `host`.
    host: Vec<String>,
    /// Listed tools that take `hosts`.
    hosts: Vec<String>,
    /// Listed tools that act on this machine only.
    local: Vec<String>,
    /// Whether a call with `host` is forwarded to that host, when the
    /// grant names it.
    forwards: bool,
    /// Whether a call with `hosts` asks those hosts, when the grant names
    /// them.
    asks: bool,
    /// The hosts the grant names: `every host`, `no host`, or the names.
    named: String,
    /// What the grant lacks for `forwards`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    missing: Vec<&'static str>,
    /// The command that adds it and keeps the rest of the grant.
    #[serde(skip_serializing_if = "Option::is_none")]
    add: Option<String>,
}

impl Scope {
    fn of(grant: &api::Grant, install: bool, setup: &Setup) -> Scope {
        let (mut host, mut hosts, mut local) = (Vec::new(), Vec::new(), Vec::new());
        for t in Dreamer::tool_router().list_all() {
            if !offers(grant, install, &t.name) {
                continue;
            }
            match reach(&t) {
                Some(Reach::Forwarded) => host.push(t.name.to_string()),
                Some(Reach::Asked) => hosts.push(t.name.to_string()),
                None => local.push(t.name.to_string()),
            }
        }
        let mut missing = Vec::new();
        if !may_call(grant, api::method::HOSTS_CALL) {
            missing.push(api::method::HOSTS_CALL);
        }
        if !names_a_host(grant) {
            missing.push("a host named");
        }
        if !every_pane(grant) {
            missing.push("every pane");
        }
        Scope {
            host,
            hosts,
            local,
            forwards: forwards(grant),
            asks: asks(grant),
            named: named_words(grant),
            missing,
            add: forwarding_command(grant, setup, None),
        }
    }

    /// What the grant lacks for `host`, in words.
    fn lacking(&self) -> String {
        self.missing
            .iter()
            .map(|m| {
                if m.contains('.') {
                    format!("`{m}`")
                } else {
                    (*m).to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join(" and ")
    }

    /// What an agent is told when it connects.
    fn instructions(&self) -> String {
        let names = |tools: &[String]| tools.join(", ");
        let mut s = String::from(
            "Dreamer's tools act on the tmux panes of the machine this server runs on. A pane id means a pane of this machine unless the call names a host.",
        );
        let of = if self.named == "every host" {
            "a connected host (list_hosts names them)".to_owned()
        } else {
            format!(
                "a connected host this server's grant names ({})",
                self.named
            )
        };
        if !self.host.is_empty() {
            if self.forwards {
                s.push_str(&format!(
                    "\n`host` on {} sends that one call to {of}. The host's daemon checks it against this server's grant: what the grant allows on this machine is what it allows there.",
                    names(&self.host)
                ));
            } else {
                s.push_str(&format!(
                    "\n`host` on {} is refused: this server's grant lacks {}. {}",
                    names(&self.host),
                    self.lacking(),
                    match &self.add {
                        Some(command) => format!(
                            "The user adds it, and keeps every tool this server has now, by registering `{command}` in place of the current command (NAME: a host's name, several with commas, or `all`); the refusal of such a call says what that gives."
                        ),
                        None => "The grant is the agent session's and is not widened from here.".to_owned(),
                    }
                ));
            }
        }
        if !self.hosts.is_empty() {
            if self.asks {
                s.push_str(&format!(
                    "\n`hosts` on {} asks, in the same call, {}.",
                    names(&self.hosts),
                    if self.named == "every host" {
                        "the connected hosts it lists".to_owned()
                    } else {
                        format!("those of {} it lists", self.named)
                    }
                ));
            } else {
                s.push_str(&format!(
                    "\n`hosts` on {} is refused: this server's grant names no host, or not every pane.",
                    names(&self.hosts)
                ));
            }
        }
        s.push_str("\nEvery other tool acts on this machine only.");
        s
    }
}

#[rmcp::tool_handler(router = Self::tool_router())]
impl rmcp::ServerHandler for Dreamer {
    /// The server, and where its tools act under its grant.
    fn get_info(&self) -> rmcp::model::ServerConfig {
        let scope = Scope::of(&self.grant, self.install.is_ok(), &self.setup);
        rmcp::model::ServerConfig::new(
            rmcp::model::ServerCapabilities::builder()
                .enable_tools()
                .build(),
        )
        .with_server_info(rmcp::model::Implementation::from_build_env())
        .with_instructions(scope.instructions())
    }

    /// Only the tools this server's grant lets it call; a call to another
    /// is still refused, as before.
    async fn list_tools(
        &self,
        _request: Option<rmcp::model::PaginatedRequestParams>,
        context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::ListToolsResult, ErrorData> {
        let cache_hints = context
            .protocol_version()
            .is_some_and(|v| v >= rmcp::model::ProtocolVersion::V_2026_07_28);
        let install = self.install.is_ok();
        Ok(rmcp::model::ListToolsResult {
            result_type: Some(rmcp::model::ResultType::COMPLETE),
            tools: Self::tool_router()
                .list_all()
                .into_iter()
                .filter(|t| offers(&self.grant, install, &t.name))
                .collect(),
            meta: None,
            next_cursor: None,
            ttl_ms: cache_hints.then_some(0),
            cache_scope: cache_hints.then_some(rmcp::model::CacheScope::Public),
        })
    }
}

#[tool_router]
impl Dreamer {
    #[tool(
        description = "List the tmux sessions, windows, and panes on this host, or on a connected host."
    )]
    async fn list_panes(
        &self,
        Parameters(p): Parameters<OnHost>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call_on(
            p.host,
            api::Request::TmuxTopology(api::TopologyParams::default()),
        )
        .await
    }

    #[tool(
        description = "List the remote hosts Dreamer knows: each one's name, whether it is connected (live), and why not. Tools that take `host` act on a live one."
    )]
    async fn list_hosts(&self, _: Parameters<Nothing>) -> Result<CallToolResult, ErrorData> {
        self.call(api::Request::HostsList(api::Empty::default()))
            .await
    }

    #[tool(
        description = "A job's record: its state, exit status, and window. Pass the host it was started on."
    )]
    async fn check_job(
        &self,
        Parameters(p): Parameters<JobOnHost>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call_on(p.host, api::Request::JobsGet(api::JobRef { id: p.id }))
            .await
    }

    #[tool(
        description = "List the managed jobs on this host, or on a connected host: each one's id, program, state (running, succeeded, failed, killed, lost), exit status or signal, and pane."
    )]
    async fn list_jobs(
        &self,
        Parameters(p): Parameters<OnHost>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call_on(p.host, api::Request::JobsList(api::Empty::default()))
            .await
    }

    #[tool(
        description = "List agent runs (Claude Code, Codex) here and on connected hosts, with the evidence for each. Their state says only what is known."
    )]
    async fn list_runs(
        &self,
        Parameters(p): Parameters<ListRuns>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(api::Request::AgentsRuns(api::AgentRunQuery {
            hosts: p.hosts,
            provider: None,
        }))
        .await
    }

    #[tool(description = "Read a pane's screen and up to 500 lines of history as text.")]
    async fn read_pane(
        &self,
        Parameters(p): Parameters<ReadPane>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call_on(
            p.host,
            api::Request::TerminalRead(api::ReadParams {
                pane: p.pane,
                history: Some(p.lines.unwrap_or(50).min(MAX_LINES)),
                endpoint: None,
            }),
        )
        .await
    }

    #[tool(
        description = "Split a pane, optionally running an exact program in the new pane. Returns the action record with the new pane."
    )]
    async fn create_pane(
        &self,
        Parameters(p): Parameters<CreatePane>,
    ) -> Result<CallToolResult, ErrorData> {
        let direction = match p.direction.as_deref() {
            None | Some("vertical") => api::SplitDirection::Vertical,
            Some("horizontal") => api::SplitDirection::Horizontal,
            Some(other) => {
                return Ok(CallToolResult::error(vec![ContentBlock::text(format!(
                    "direction `{other}`: use horizontal or vertical"
                ))]));
            }
        };
        self.call(api::Request::ActionsSubmit(api::SubmitAction {
            action: Some(api::Action {
                kind: Some(api::action::Kind::SplitPane(api::SplitPane {
                    pane: p.pane,
                    direction: direction as i32,
                    argv: p.argv,
                    cwd: p.cwd,
                    ..api::SplitPane::default()
                })),
            }),
            ..api::SubmitAction::default()
        }))
        .await
    }

    #[tool(
        description = "Start an exact program as a job in its own tmux window, on this host or a connected one; it keeps running if the daemon stops. Returns the job record; follow it with check_job on the same host."
    )]
    async fn start_job(
        &self,
        Parameters(p): Parameters<StartJob>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call_on(
            p.host,
            api::Request::JobsStart(api::JobStart {
                argv: p.argv,
                cwd: p.cwd,
                name: p.name,
                ..api::JobStart::default()
            }),
        )
        .await
    }

    #[tool(
        description = "Type text into a pane, exactly as given (\"\\n\" presses Enter). This is explicit input to whatever program is in the pane."
    )]
    async fn send_input(
        &self,
        Parameters(p): Parameters<SendInput>,
    ) -> Result<CallToolResult, ErrorData> {
        Ok(self
            .type_into(
                p.pane,
                vec![api::terminal_input::Event::Text(api::TextInput {
                    text: p.text,
                })],
            )
            .await)
    }

    #[tool(
        description = "Move panes, with their programs, into one window with the given name: an existing window of that name in the first pane's session, else a new one. Returns each pane's action record; it stops at the first move that does not complete."
    )]
    async fn move_panes(
        &self,
        Parameters(p): Parameters<MovePanes>,
    ) -> Result<CallToolResult, ErrorData> {
        use api::action::Kind;
        if p.panes.is_empty() || p.window.trim().is_empty() {
            return Ok(failed("move_panes needs panes and a window name".into()));
        }
        let top = match self.topology().await {
            Ok(t) => t,
            Err(e) => return Ok(failed(e)),
        };
        let Some(first) = top.panes.iter().find(|x| x.id == p.panes[0]) else {
            return Ok(failed(format!("pane %{} does not exist", p.panes[0])));
        };
        let session = top
            .windows
            .iter()
            .find(|w| w.id == first.window)
            .and_then(|w| w.sessions.first().copied());
        let mut target = top
            .windows
            .iter()
            .find(|w| w.name == p.window && session.is_some_and(|s| w.sessions.contains(&s)))
            .map(|w| w.id);
        let mut records = Vec::new();
        for &pane in &p.panes {
            let here = top.panes.iter().find(|x| x.id == pane).map(|x| x.window);
            if target.is_some() && here == target {
                continue;
            }
            let kind = Kind::MovePane(api::MovePane {
                pane,
                window: target,
                new_window: target.is_none().then(|| p.window.clone()),
            });
            let r = match self.submit(kind).await {
                Ok(r) => r,
                Err(e) => {
                    records.push(serde_json::json!({ "pane": pane, "error": e }));
                    break;
                }
            };
            let ok = r.state == api::ActionState::Completed as i32;
            records.push(serde_json::to_value(&r).unwrap_or_default());
            if !ok {
                break;
            }
            if target.is_none() {
                target = match self.topology().await {
                    Ok(t) => t.panes.iter().find(|x| x.id == pane).map(|x| x.window),
                    Err(e) => return Ok(failed(e)),
                };
            }
        }
        // Stopping early always leaves a failed or unfinished record last.
        let failed_move = records
            .iter()
            .any(|r| r.get("error").is_some() || r["state"] != "completed");
        let mut r = text(serde_json::json!({ "window": target, "moves": records }));
        if failed_move {
            r.is_error = Some(true);
        }
        Ok(r)
    }

    #[tool(
        description = "Find lines in panes' recent output: which panes show this text, and the matching lines. Bounded; a cut-short answer says so."
    )]
    async fn find_lines(
        &self,
        Parameters(p): Parameters<FindLines>,
    ) -> Result<CallToolResult, ErrorData> {
        self.search(api::TerminalQuery {
            pattern: p.text,
            literal: !p.regex,
            ignore_case: true,
            panes: p.panes,
            lines: p.lines,
            hosts: p.hosts,
            max_matches: Some(100),
            ..api::TerminalQuery::default()
        })
        .await
    }

    #[tool(
        description = "Install a filter: watch panes for lines that match, from now on, and report each one (and mark it in the pane, if asked). It only reads; it never changes what a program wrote. Returns its status; list_filters shows its counts."
    )]
    async fn watch_lines(
        &self,
        Parameters(p): Parameters<WatchLines>,
    ) -> Result<CallToolResult, ErrorData> {
        use api::DecorationStyle as D;
        let decorate = match p.mark.as_deref() {
            None => D::Unspecified,
            Some("highlight") => D::Highlight,
            Some("dim") => D::Dim,
            Some("fold") => D::Fold,
            Some("badge") => D::Badge,
            Some(other) => {
                return Ok(failed(format!(
                    "mark `{other}` is not highlight, dim, fold, or badge"
                )));
            }
        };
        let every = p.panes.is_empty();
        self.call(api::Request::FiltersInstall(api::FilterSpec {
            name: p.name,
            panes: p.panes.clone(),
            every_pane: every,
            pattern: p.text,
            literal: !p.regex,
            ignore_case: true,
            event: true,
            decorate: decorate as i32,
            badge: p.badge,
            grant: Some(api::ScriptGrant {
                methods: vec![api::method::TAPS_SUBSCRIBE.into()],
                panes: p.panes,
                all_panes: every,
            }),
            ..api::FilterSpec::default()
        }))
        .await
    }

    #[tool(
        description = "The filters you may manage, with their state and counts (matched, dropped)."
    )]
    async fn list_filters(
        &self,
        Parameters(_): Parameters<Nothing>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(api::Request::FiltersList(api::Empty {})).await
    }

    #[tool(description = "Remove a filter you installed.")]
    async fn stop_filter(
        &self,
        Parameters(p): Parameters<ByName>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(api::Request::FiltersRemove(api::FilterRef { name: p.name }))
            .await
    }

    #[tool(description = "The record of an action: its state and what was observed.")]
    async fn check_action(
        &self,
        Parameters(p): Parameters<ById>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(api::Request::ActionsGet(api::ActionQuery { id: p.id }))
            .await
    }

    #[tool(
        description = "List every terminal pane: its session, window, command, directory, title, size, tier, how long it has been quiet, and whether you created it (you may act there without asking)."
    )]
    async fn terminals_list(&self, _: Parameters<Nothing>) -> Result<CallToolResult, ErrorData> {
        self.call(api::Request::TerminalList(api::TopologyParams::default()))
            .await
    }

    #[tool(
        description = "Read a pane as text: its screen, or with `lines` the last that many lines of history and screen."
    )]
    async fn terminal_read(
        &self,
        Parameters(p): Parameters<TerminalRead>,
    ) -> Result<CallToolResult, ErrorData> {
        let history = p.lines.map(|n| n.min(2000));
        let r = self
            .client
            .call(api::Request::TerminalRead(api::ReadParams {
                pane: p.pane,
                history,
                endpoint: None,
            }))
            .await;
        Ok(match r {
            Ok(api::Response::TerminalRead(t)) => {
                let mut lines = t.lines;
                if let Some(n) = history {
                    while lines.last().is_some_and(|l| l.trim().is_empty()) {
                        lines.pop();
                    }
                    let keep = (n as usize).max(1);
                    if lines.len() > keep {
                        lines.drain(..lines.len() - keep);
                    }
                } else {
                    lines.drain(..(t.history_lines as usize).min(lines.len()));
                }
                text(serde_json::json!({
                    "pane": t.pane,
                    "cols": t.cols,
                    "rows": t.rows,
                    "cursor": [t.cursor_x, t.cursor_y],
                    "lines": lines,
                }))
            }
            Ok(_) => failed("terminal.read: unexpected answer".into()),
            Err(e) => failed(e.to_string()),
        })
    }

    #[tool(
        description = "Search panes' recent output with a regular expression: one pane or every pane. Bounded in lines, matches, bytes, and time; a cut-short answer says so."
    )]
    async fn terminal_search(
        &self,
        Parameters(p): Parameters<TerminalSearch>,
    ) -> Result<CallToolResult, ErrorData> {
        self.search(api::TerminalQuery {
            pattern: p.pattern,
            literal: p.literal,
            ignore_case: p.ignore_case,
            panes: p.panes,
            lines: p.lines,
            max_matches: p.max_matches,
            max_bytes: p.max_bytes,
            timeout_ms: p.timeout_ms,
            ..api::TerminalQuery::default()
        })
        .await
    }

    #[tool(
        description = "Wait until a pattern appears in a pane's new output, the pane goes quiet for quiet_ms, or (exit) its program ends; whichever comes first, or the timeout. Returns what happened and the matching line."
    )]
    async fn terminal_watch(
        &self,
        Parameters(p): Parameters<TerminalWatch>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(api::Request::TerminalWatch(api::TerminalWatch {
            pane: p.pane,
            pattern: p.pattern,
            literal: p.literal,
            ignore_case: p.ignore_case,
            quiet_ms: p.quiet_ms,
            exit: p.exit,
            timeout_ms: p.timeout_ms,
        }))
        .await
    }

    #[tool(
        description = "Run a command in a new window (or a pane split from `split`) that you then own, wait for it, and return its exit status and output. A run that ends within the wait closes its window or pane afterwards unless `keep` is set. If it outlasts the timeout it keeps running in its window: follow it with terminal_watch (exit) and terminal_read, then close it with layout_close."
    )]
    async fn terminal_run(
        &self,
        Parameters(p): Parameters<TerminalRun>,
    ) -> Result<CallToolResult, ErrorData> {
        let argv = match (p.argv.is_empty(), p.command) {
            (false, None) => p.argv,
            (true, Some(c)) => vec!["/bin/sh".into(), "-c".into(), c],
            _ => return Ok(failed("give either argv or command".into())),
        };
        let direction = match direction(p.direction.as_deref()) {
            Ok(d) => d,
            Err(e) => return Ok(failed(e)),
        };
        self.call(api::Request::TerminalRun(api::TerminalRun {
            argv,
            cwd: p.cwd,
            name: p.name,
            split: p.split,
            direction: direction as i32,
            timeout_ms: p.timeout_ms,
            lines: p.lines,
            keep: p.keep,
            ..api::TerminalRun::default()
        }))
        .await
    }

    #[tool(
        description = "Type or paste into a pane, under an interaction lease: a person typing there takes it back, and you then stop. In a pane you did not create this may wait for the user's approval."
    )]
    async fn terminal_send(
        &self,
        Parameters(p): Parameters<TerminalSend>,
    ) -> Result<CallToolResult, ErrorData> {
        use api::terminal_input::Event;
        let mut events = Vec::new();
        if let Some(t) = p.text {
            events.push(Event::Text(api::TextInput { text: t }));
        }
        if let Some(t) = p.paste {
            events.push(Event::Paste(api::PasteInput {
                data: t.into_bytes(),
                more: false,
                id: 1,
            }));
        }
        if p.enter {
            events.push(Event::Key(api::KeyInput {
                key: "Enter".into(),
                ..api::KeyInput::default()
            }));
        }
        if events.is_empty() {
            return Ok(failed("give text, paste, or enter".into()));
        }
        Ok(self.type_into(p.pane, events).await)
    }

    #[tool(
        description = "Split a pane, optionally running an exact program in the new pane, which you then own. Returns the action record with the new pane."
    )]
    async fn layout_split(
        &self,
        Parameters(p): Parameters<LayoutSplit>,
    ) -> Result<CallToolResult, ErrorData> {
        let direction = match direction(p.direction.as_deref()) {
            Ok(d) => d,
            Err(e) => return Ok(failed(e)),
        };
        self.act(api::action::Kind::SplitPane(api::SplitPane {
            pane: p.pane,
            direction: direction as i32,
            argv: p.argv,
            cwd: p.cwd,
            ..api::SplitPane::default()
        }))
        .await
    }

    #[tool(description = "Select (focus) a pane, or a window.")]
    async fn layout_select(
        &self,
        Parameters(p): Parameters<PaneOrWindow>,
    ) -> Result<CallToolResult, ErrorData> {
        use api::action::Kind;
        let kind = match (p.pane, p.window) {
            (Some(pane), None) => Kind::SelectPane(api::SelectPane { pane }),
            (None, Some(window)) => Kind::SelectWindow(api::SelectWindow { window }),
            _ => return Ok(failed("give a pane or a window".into())),
        };
        self.act(kind).await
    }

    #[tool(description = "Rename a window or a session.")]
    async fn layout_rename(
        &self,
        Parameters(p): Parameters<LayoutRename>,
    ) -> Result<CallToolResult, ErrorData> {
        use api::action::Kind;
        let kind = match (p.window, p.session) {
            (Some(window), None) => Kind::RenameWindow(api::RenameWindow {
                window,
                name: p.name,
            }),
            (None, Some(session)) => Kind::RenameSession(api::RenameSession {
                session,
                name: p.name,
            }),
            _ => return Ok(failed("give a window or a session".into())),
        };
        self.act(kind).await
    }

    #[tool(
        description = "Move a pane, with its program, into another window or into a new window of its own."
    )]
    async fn layout_move(
        &self,
        Parameters(p): Parameters<LayoutMove>,
    ) -> Result<CallToolResult, ErrorData> {
        self.act(api::action::Kind::MovePane(api::MovePane {
            pane: p.pane,
            window: p.window,
            new_window: p.new_window,
        }))
        .await
    }

    #[tool(description = "Toggle zoom of a pane: it fills its window, or stops filling it.")]
    async fn layout_zoom(
        &self,
        Parameters(p): Parameters<OnePane>,
    ) -> Result<CallToolResult, ErrorData> {
        self.act(api::action::Kind::ZoomPane(api::ZoomPane { pane: p.pane }))
            .await
    }

    #[tool(
        description = "Close a pane or a window, ending its programs. Outside what you created, this always asks the user."
    )]
    async fn layout_close(
        &self,
        Parameters(p): Parameters<PaneOrWindow>,
    ) -> Result<CallToolResult, ErrorData> {
        use api::action::Kind;
        let kind = match (p.pane, p.window) {
            (Some(pane), None) => Kind::KillPane(api::KillPane { pane }),
            (None, Some(window)) => Kind::KillWindow(api::KillWindow { window }),
            _ => return Ok(failed("give a pane or a window".into())),
        };
        self.act(kind).await
    }

    #[tool(description = "Cancel a managed job (SIGTERM to its program). Returns its record.")]
    async fn cancel_job(
        &self,
        Parameters(p): Parameters<ById>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(api::Request::JobsCancel(api::JobRef { id: p.id }))
            .await
    }

    #[tool(
        description = "Create a collector: a standing rule in the daemon that turns terminal output into rows, kept across restarts. Start from a preset (errors, test-failures, commands, urls, paths) or give from (which panes), when (a line regex, command_end, idle_ms, bell, exit, every_s), capture, and keep; parts you give replace the preset's. It only reads panes. Read its rows with collector_query."
    )]
    async fn collector_create(
        &self,
        Parameters(p): Parameters<CollectorCreate>,
    ) -> Result<CallToolResult, ErrorData> {
        if p.name.is_empty() && p.preset.is_none() {
            return Ok(failed("give a name or a preset".into()));
        }
        let spec = match serde_json::to_value(&p).and_then(serde_json::from_value) {
            Ok(s) => s,
            Err(e) => return Ok(failed(format!("collector_create: {e}"))),
        };
        self.call(api::Request::CollectCreate(spec)).await
    }

    #[tool(
        description = "Rows a collector recorded, oldest first: filter by panes, exact field values, time (since_s), or row id (after); or with group_by count rows per value of a field (or pane, session, window, cwd, command, trigger), most first."
    )]
    async fn collector_query(
        &self,
        Parameters(p): Parameters<CollectorQuery>,
    ) -> Result<CallToolResult, ErrorData> {
        let since_unix_ms = p.since_s.map(|s| {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as u64);
            now.saturating_sub(s.saturating_mul(1000))
        });
        self.call(api::Request::CollectQuery(api::CollectQuery {
            name: p.name,
            panes: p.panes,
            fields: p
                .fields
                .into_iter()
                .map(|(name, value)| api::CollectField { name, value })
                .collect(),
            since_unix_ms,
            after: p.after,
            limit: p.limit,
            group_by: p.group_by,
            ..api::CollectQuery::default()
        }))
        .await
    }

    #[tool(
        description = "List collectors: each one's definition, whether it runs, rows kept, rows collected and dropped, the panes it follows, and its last error."
    )]
    async fn collector_list(&self, _: Parameters<Nothing>) -> Result<CallToolResult, ErrorData> {
        self.call(api::Request::CollectList(api::Empty::default()))
            .await
    }

    #[tool(
        description = "Stop a collector; its rows stay queryable. With delete, also remove its definition and rows."
    )]
    async fn collector_stop(
        &self,
        Parameters(p): Parameters<CollectorStop>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(api::Request::CollectStop(api::CollectRef {
            name: p.name,
            delete: p.delete,
        }))
        .await
    }

    #[tool(
        description = "Recall durable memory: notes kept across sessions and agents about the user, this host, this project, and this session. Finds memories by words (no query: the newest), best first, each with its id, kind, title, and text. Recall before asking the user something they may have told an agent before."
    )]
    async fn memory_recall(
        &self,
        Parameters(p): Parameters<MemoryRecall>,
    ) -> Result<CallToolResult, ErrorData> {
        let scope = match p.scope.as_deref().map(memory_scope).transpose() {
            Ok(s) => s.unwrap_or_default(),
            Err(why) => return Ok(failed(why)),
        };
        self.call(api::Request::MemoryRecall(api::MemoryRecall {
            query: p.query,
            scope,
            limit: p.limit,
            context: Some(memory_context(p.cwd)),
        }))
        .await
    }

    #[tool(
        description = "Remember a fact worth having in a later session, with any agent: something the user told you about themselves or how to work, a decision in this project, or where to find something. One fact per memory; do not store secrets or what the code or git history already records. Returns the new memory's id."
    )]
    async fn memory_remember(
        &self,
        Parameters(p): Parameters<MemoryRemember>,
    ) -> Result<CallToolResult, ErrorData> {
        let kind = match api::MemoryKind::from_name(&p.kind)
            .filter(|k| *k != api::MemoryKind::Unspecified)
        {
            Some(k) => k as i32,
            None => {
                return Ok(failed(format!(
                    "kind `{}`: use user, feedback, project, or reference",
                    p.kind
                )));
            }
        };
        let scope = match memory_scope(&p.scope) {
            Ok(s) => s,
            Err(why) => return Ok(failed(why)),
        };
        self.call(api::Request::MemoryRemember(api::MemoryRemember {
            text: p.text,
            kind,
            scope,
            title: p.title,
            description: p.description,
            links: p.links,
            context: Some(memory_context(p.cwd)),
        }))
        .await
    }

    #[tool(
        description = "Forget a memory that is wrong or no longer true: deletes it. Only when the user asks, or a memory you kept turned out wrong. Needs a grant from `own` up."
    )]
    async fn memory_forget(
        &self,
        Parameters(p): Parameters<MemoryForget>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(api::Request::MemoryForget(api::MemoryRef {
            id: p.id,
            context: Some(memory_context(p.cwd)),
        }))
        .await
    }

    #[tool(
        description = "Create a working app package to start from: app.toml, app.ts (TypeScript), fixtures to preview and test it, and types/dreamer.d.ts. Templates: table (a list of rows), form (fields and a button), monitor (a state line, gauges, and a trend chart, refreshed), browse (a filter, a list, and the selected item's detail), chat (a log and an input). Pick the closest and change it; do not start from an empty file. Directories are inside the apps directory (the working directory unless DREAMER_APPS_ROOT says otherwise). Then edit app.ts and run app_check."
    )]
    async fn app_new(
        &self,
        Parameters(p): Parameters<AppNew>,
    ) -> Result<CallToolResult, ErrorData> {
        let dir = match self.app_dir(p.dir.as_deref().unwrap_or(&p.name)) {
            Ok(d) => d,
            Err(e) => return Ok(failed(e)),
        };
        let template = p.template.unwrap_or_else(|| "table".into());
        let ran = match self
            .dream_app(&["new", &p.name, "--template", &template, "--dir", &dir])
            .await
        {
            Ok(r) => r,
            Err(e) => return Ok(failed(e)),
        };
        if !ran.ok {
            return Ok(failed(ran.stderr));
        }
        Ok(text(serde_json::json!({
            "dir": dir,
            "id": format!("local.{}", p.name),
            "output": ran.stdout.trim(),
        })))
    }

    #[tool(
        description = "Check an app package: build its app.ts, then the manifest, the grant it needs, TypeScript type errors, and the view tree. Returns ok, and problems as file, line, column, and message (a syntax error is in error instead); fix them in order and check again. The check does not hold the methods app.ts calls to the manifest's capabilities: add each one you call. It also returns advice: design rules the view breaks (docs/app-design.md), each with the node's key. Advice does not fail the check; follow it unless the user asked for otherwise."
    )]
    async fn app_check(
        &self,
        Parameters(p): Parameters<AppDir>,
    ) -> Result<CallToolResult, ErrorData> {
        let dir = match self.app_dir(&p.dir) {
            Ok(d) => d,
            Err(e) => return Ok(failed(e)),
        };
        let ran = match self.dream_app(&["check", &dir, "--json"]).await {
            Ok(r) => r,
            Err(e) => return Ok(failed(e)),
        };
        Ok(match serde_json::from_str::<Value>(ran.stdout.trim()) {
            Ok(v) => text(v),
            Err(_) => failed(ran.stderr),
        })
    }

    #[tool(
        description = "Preview an app from its fixtures, without the daemon's data. mode text (default) returns the screen as text, as the app host draws it in a terminal. mode image returns a PNG of the app as the Dreamer desktop draws it natively; it needs a running Dreamer window, opens the preview in a new window of its own, and closes it again."
    )]
    async fn app_preview(
        &self,
        Parameters(p): Parameters<AppPreview>,
    ) -> Result<CallToolResult, ErrorData> {
        let dir = match self.app_dir(&p.dir) {
            Ok(d) => d,
            Err(e) => return Ok(failed(e)),
        };
        match p.mode.as_deref() {
            None | Some("text") => {
                let mut args = vec!["preview", dir.as_str(), "--text"];
                if let Some(s) = p.size.as_deref() {
                    args.extend(["--size", s]);
                }
                Ok(match self.dream_app(&args).await {
                    Ok(r) if r.ok => CallToolResult::success(vec![ContentBlock::text(r.stdout)]),
                    Ok(r) => failed(r.stderr),
                    Err(e) => failed(e),
                })
            }
            Some("image") => {
                if p.size.is_some() {
                    return Ok(failed(
                        "size is for mode text; the desktop draws the pane at its size".into(),
                    ));
                }
                static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let file = std::env::temp_dir().join(format!(
                    "dreamer-mcp-preview-{}-{n}.png",
                    std::process::id()
                ));
                let shot = crate::preview::agent_png(&self.client, &dir, &file).await;
                let png = std::fs::read(&file);
                let _ = std::fs::remove_file(&file);
                Ok(match (shot, png) {
                    (Ok((got, problems)), Ok(bytes)) => {
                        let mut said =
                            format!("{}x{} as the desktop draws it", got.width, got.height);
                        for problem in &problems {
                            said.push_str(&format!("\nwarning: {problem}"));
                        }
                        CallToolResult::success(vec![
                            ContentBlock::image(crate::appdir::base64(&bytes), "image/png"),
                            ContentBlock::text(said),
                        ])
                    }
                    (Ok(_), Err(e)) => failed(format!("{}: {e}", file.display())),
                    (Err(e), _) => failed(e),
                })
            }
            Some(other) => Ok(failed(format!("mode `{other}`: use text or image"))),
        }
    }

    #[tool(
        description = "Test an app: replay fixtures/events.jsonl and compare the screen after each event with fixtures/expect/. Returns ok and what differs. With update, record the screens drawn now as the expected ones (after a deliberate change)."
    )]
    async fn app_test(
        &self,
        Parameters(p): Parameters<AppTest>,
    ) -> Result<CallToolResult, ErrorData> {
        let dir = match self.app_dir(&p.dir) {
            Ok(d) => d,
            Err(e) => return Ok(failed(e)),
        };
        let mut args = vec!["test", dir.as_str()];
        if p.update {
            args.push("--update");
        }
        Ok(match self.dream_app(&args).await {
            Ok(r) => text(serde_json::json!({
                "ok": r.ok,
                "output": if r.ok { r.stdout.trim() } else { r.stderr.as_str() },
            })),
            Err(e) => failed(e),
        })
    }

    #[tool(
        description = "Install an app package for the user: check it, draw it from its fixtures, and copy it into Dreamer's apps directory. Every version installed stays in the registry (app_rollback returns to one). Returns the installed name for app_launch."
    )]
    async fn app_install(
        &self,
        Parameters(p): Parameters<AppInstall>,
    ) -> Result<CallToolResult, ErrorData> {
        if let Err(e) = &self.install {
            return Ok(failed(e.clone()));
        }
        let dir = match self.app_dir(&p.dir) {
            Ok(d) => d,
            Err(e) => return Ok(failed(e)),
        };
        let mut args = vec!["install", dir.as_str()];
        if let Some(n) = p.name.as_deref() {
            args.extend(["--name", n]);
        }
        let ran = match self.dream_app(&args).await {
            Ok(r) => r,
            Err(e) => return Ok(failed(e)),
        };
        if !ran.ok {
            return Ok(failed(ran.stderr));
        }
        // "installed ID VERSION as NAME (DIR)"
        let name = ran
            .stdout
            .split(" as ")
            .nth(1)
            .and_then(|r| r.split_whitespace().next())
            .unwrap_or_default()
            .to_owned();
        Ok(text(serde_json::json!({
            "name": name,
            "output": ran.stdout.trim(),
        })))
    }

    #[tool(
        description = "Search the apps of the app repositories (Dreamer's own and the ones the user added): each with its id, version, tier (official, or unlisted: from a repository the user added, which nobody has looked at for them), kind, capabilities and the repository it is from. Nothing is fetched or installed; tell the user an app's id, tier and origin before proposing to install it."
    )]
    async fn app_search(
        &self,
        Parameters(p): Parameters<AppSearch>,
    ) -> Result<CallToolResult, ErrorData> {
        let mut args = vec!["search"];
        // A word is never an option.
        args.extend(
            p.words
                .iter()
                .map(String::as_str)
                .filter(|w| !w.starts_with('-')),
        );
        args.push("--json");
        Ok(self.app_json(&args).await)
    }

    #[tool(
        description = "The versions of an app in the local registry: each with its hash, when it was added, and whether it is the installed one or yanked."
    )]
    async fn app_versions(
        &self,
        Parameters(p): Parameters<AppVersions>,
    ) -> Result<CallToolResult, ErrorData> {
        Ok(self.app_json(&["versions", &p.id, "--json"]).await)
    }

    #[tool(
        description = "One version of an app in the local registry (default the installed one): its manifest, the grant it asks for, its hash, source, and size."
    )]
    async fn app_info(
        &self,
        Parameters(p): Parameters<AppInfo>,
    ) -> Result<CallToolResult, ErrorData> {
        let spec = match &p.version {
            Some(v) => format!("{}@{v}", p.id),
            None => p.id.clone(),
        };
        Ok(self.app_json(&["info", &spec, "--json"]).await)
    }

    #[tool(
        description = "Install an earlier version of an installed app: the one installed before, or `version` from the registry. Returns the version it is at now and the one it left."
    )]
    async fn app_rollback(
        &self,
        Parameters(p): Parameters<AppRollback>,
    ) -> Result<CallToolResult, ErrorData> {
        if let Err(e) = &self.install {
            return Ok(failed(e.clone()));
        }
        let mut args = vec!["rollback", p.name.as_str()];
        if let Some(v) = p.version.as_deref() {
            args.push(v);
        }
        args.push("--json");
        Ok(self.app_json(&args).await)
    }

    #[tool(
        description = "Uninstall an app for the user. Instances of it the daemon runs are stopped; its versions stay in the registry, so app_rollback's versions can be installed again."
    )]
    async fn app_remove(
        &self,
        Parameters(p): Parameters<AppRemove>,
    ) -> Result<CallToolResult, ErrorData> {
        if let Err(e) = &self.install {
            return Ok(failed(e.clone()));
        }
        Ok(self.app_json(&["remove", &p.name, "--json"]).await)
    }

    #[tool(
        description = "Drop app versions from the local registry that are not installed and that none of the environment's last `keep` saves holds. Returns what it removed and the bytes freed."
    )]
    async fn app_prune(
        &self,
        Parameters(p): Parameters<AppPrune>,
    ) -> Result<CallToolResult, ErrorData> {
        if let Err(e) = &self.install {
            return Ok(failed(e.clone()));
        }
        let keep = p.keep.map(|k| k.to_string());
        let mut args = vec!["prune"];
        if let Some(k) = keep.as_deref() {
            args.extend(["--keep", k]);
        }
        args.push("--json");
        Ok(self.app_json(&args).await)
    }

    #[tool(
        description = "Open a web page for the user in Dreamer's browser: a new pane beside the pane you run in (or `beside` another pane, or in a new window), drawn by the user's desktop; or, with `pane`, load the address in that web pane. You own a pane you opened. Splitting or loading into a pane you did not create may wait for the user's approval. The page gets no Dreamer API, and you cannot read it from here."
    )]
    async fn browser_open(
        &self,
        Parameters(p): Parameters<BrowserOpen>,
    ) -> Result<CallToolResult, ErrorData> {
        // The daemon makes the address a URL, as the address bar does.
        let url = p.url;
        if let Some(pane) = p.pane {
            let request = api::Request::WebNavigate(api::WebNavigate {
                pane,
                url: url.clone(),
                ..api::WebNavigate::default()
            });
            return Ok(match self.client.call(request).await {
                Ok(_) => text(serde_json::json!({ "pane": pane, "url": url })),
                Err(e) => failed(e.to_string()),
            });
        }
        let beside = if p.new_window {
            None
        } else {
            p.beside.or(self.own_pane)
        };
        let session = match beside {
            Some(_) => None,
            None => match crate::build::session_of(&self.client, None).await {
                Ok(s) => Some(s),
                Err(e) => return Ok(failed(e)),
            },
        };
        let request = api::Request::WebOpen(api::WebOpen {
            url: url.clone(),
            pane: beside,
            session,
            ..api::WebOpen::default()
        });
        Ok(match self.client.call(request).await {
            Ok(api::Response::WebOpen(o)) => text(serde_json::json!({
                "pane": o.pane,
                "url": url,
                "beside": beside,
            })),
            Ok(_) => failed("web.open: unexpected answer".into()),
            Err(e) => failed(e.to_string()),
        })
    }

    #[tool(
        description = "Read a page the user's Dreamer window shows, in a web pane or a web app's pane: its address, title, and text, and with `tree` its accessibility tree (each node's id, depth, role, name, and value). Needs the web.inspect capability in your grant."
    )]
    async fn web_read(
        &self,
        Parameters(p): Parameters<WebRead>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(api::Request::WebRead(api::WebRead {
            pane: p.pane,
            tree: p.tree,
            wait_ms: None,
        }))
        .await
    }

    #[tool(
        description = "Click an element of a page in a web pane or a web app's pane, named by `node` (an id from web_read's tree) or `selector` (CSS, its first match): it is scrolled into view and clicked in its middle, as with a mouse. Needs web.inspect; in a pane you did not open it may wait for the user's approval."
    )]
    async fn web_click(
        &self,
        Parameters(p): Parameters<WebClick>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(api::Request::WebClick(api::WebClick {
            pane: p.pane,
            node: p.node,
            selector: p.selector,
            wait_ms: None,
        }))
        .await
    }

    #[tool(
        description = "Type text into a page in a web pane or a web app's pane: into the element named by `node` or `selector` (focused first), else where the page's focus is; with `submit`, then press Enter, which submits a form from its field. The clipboard is not used. Needs web.inspect; in a pane you did not open it may wait for the user's approval."
    )]
    async fn web_type(
        &self,
        Parameters(p): Parameters<WebType>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(api::Request::WebType(api::WebType {
            pane: p.pane,
            node: p.node,
            selector: p.selector,
            text: p.text,
            submit: p.submit,
            wait_ms: None,
        }))
        .await
    }

    #[tool(
        description = "An image of a page in a web pane or a web app's pane, as Chromium draws it in the user's Dreamer window: the page only, at the display's scale. Needs web.inspect."
    )]
    async fn web_screenshot(
        &self,
        Parameters(p): Parameters<WebPane>,
    ) -> Result<CallToolResult, ErrorData> {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let file =
            std::env::temp_dir().join(format!("dreamer-mcp-web-{}-{n}.png", std::process::id()));
        let shot = self
            .client
            .call(api::Request::WebScreenshot(api::WebScreenshot {
                pane: p.pane,
                path: file.display().to_string(),
                wait_ms: None,
            }))
            .await;
        let png = std::fs::read(&file);
        let _ = std::fs::remove_file(&file);
        Ok(match (shot, png) {
            (Ok(api::Response::WebScreenshot(got)), Ok(bytes)) => CallToolResult::success(vec![
                ContentBlock::image(crate::appdir::base64(&bytes), "image/png"),
                ContentBlock::text(format!("{}x{} pixels", got.width, got.height)),
            ]),
            (Ok(_), Ok(_)) => failed("web.screenshot: unexpected answer".into()),
            (Ok(_), Err(e)) => failed(format!("{}: {e}", file.display())),
            (Err(e), _) => failed(e.to_string()),
        })
    }

    #[tool(
        description = "Open an installed app for the user in a pane beside the pane you run in (or `beside` another pane, or in a new window), with the grant it declares; that grant must be within yours. You own the new pane. Splitting a pane you did not create may wait for the user's approval."
    )]
    async fn app_launch(
        &self,
        Parameters(p): Parameters<AppLaunch>,
    ) -> Result<CallToolResult, ErrorData> {
        let name = p.name.clone();
        let request = tokio::task::spawn_blocking(move || crate::build::launch_request(&name))
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r);
        let mut r = match request {
            Ok(r) => r,
            Err(e) => return Ok(failed(e)),
        };
        r.split = if p.new_window {
            None
        } else {
            p.beside.or(self.own_pane)
        };
        r.session = match crate::build::session_of(&self.client, r.split).await {
            Ok(s) => s,
            Err(e) => return Ok(failed(e)),
        };
        Ok(
            match self.client.call(api::Request::AppsLaunch(r.clone())).await {
                Ok(api::Response::AppsLaunch(l)) => text(serde_json::json!({
                    "app_id": r.app_id,
                    "name": p.name,
                    "pane": l.pane,
                    "beside": r.split,
                    "launch_id": l.launch_id,
                })),
                Ok(_) => failed("apps.launch: unexpected answer".into()),
                Err(e) => failed(e.to_string()),
            },
        )
    }
}

/// `observe`, `own`, or `elsewhere` as an act level.
pub(crate) fn parse_level(v: &str) -> Result<i32, String> {
    Ok(match v {
        "observe" => api::ActLevel::Observe,
        "own" => api::ActLevel::Own,
        "elsewhere" => api::ActLevel::Elsewhere,
        _ => return Err("the level is observe, own, or elsewhere".into()),
    } as i32)
}

/// An agent's grant at `level`: every pane, and the methods of its tools.
pub(crate) fn agent_grant(level: i32) -> api::Grant {
    api::Grant {
        methods: agent_methods(level),
        all_panes: true,
        level,
        ..api::Grant::default()
    }
}

/// Whether `methods` (a grant's, `service.*` included) allow `method`.
fn lists(methods: &[String], method: &str) -> bool {
    methods.iter().any(|m| {
        m == method
            || m.strip_suffix(".*").is_some_and(|s| {
                method
                    .strip_prefix(s)
                    .is_some_and(|rest| rest.starts_with('.'))
            })
    })
}

pub use api::agent_methods;

/// Inside an agent session's harness: the registration that gives this
/// connection the session's grant (`DREAMER_SESSION_ID` and the ticket
/// file `DREAMER_SESSION_TICKET`, set by the daemon).
fn session_registration() -> Option<api::Request> {
    let id = std::env::var("DREAMER_SESSION_ID").ok()?;
    let path = std::env::var("DREAMER_SESSION_TICKET").ok()?;
    let ticket = std::fs::read_to_string(path).ok()?;
    Some(api::Request::AppsRegister(api::RegisterApp {
        launch_id: format!("session:{id}"),
        ticket: ticket.trim().to_owned(),
        ..api::RegisterApp::default()
    }))
}

/// For a command an agent runs (such as `dream memory`): inside an agent
/// session's harness, take the session's grant; else, under a harness
/// Dreamer started with an agent level (`DREAMER_AGENT_LEVEL`, set by
/// `dream agents pi`), narrow to the agent's grant at that level, as the
/// pi extension does. Run by the user, nothing changes.
pub(crate) async fn as_agent(c: &client::Client) -> Result<(), String> {
    if let Some(register) = session_registration() {
        c.call(register)
            .await
            .map_err(|e| format!("the agent session's grant: {e}"))?;
        return Ok(());
    }
    let level = match std::env::var("DREAMER_AGENT_LEVEL").as_deref() {
        Ok("observe") => api::ActLevel::Observe,
        Ok("own") => api::ActLevel::Own,
        Ok("elsewhere") => api::ActLevel::Elsewhere,
        Ok("") | Err(_) => return Ok(()),
        Ok(other) => {
            return Err(format!(
                "DREAMER_AGENT_LEVEL `{other}`: use observe, own, or elsewhere"
            ));
        }
    } as i32;
    c.call(api::Request::GrantsNarrow(api::Grant {
        methods: agent_methods(level),
        all_panes: true,
        level,
        ..api::Grant::default()
    }))
    .await
    .map_err(|e| format!("grants.narrow: {e}"))?;
    Ok(())
}

/// `dream mcp [--level L] [--method M]... [--pane %N]... [--all-panes]
/// [--web-inspect] [--hosts NAME[,NAME...]|all] [--describe [--json]]
/// [tmux options]`.
pub fn run(d: &DaemonArgs, args: &[String]) -> Result<(), String> {
    let mut grant = api::Grant::default();
    let mut narrow = false;
    let mut web = false;
    let hosts = HostsOption::of(args);
    let mut describe = false;
    let mut json = false;
    let mut it = args.iter().peekable();
    while let Some(a) = it.next() {
        match a.as_str() {
            // Adds reading and driving pages to a narrowed grant; the
            // owner's has it already.
            "--web-inspect" => {
                web = true;
                continue;
            }
            // Names the hosts a narrowed grant reaches, and adds listing
            // and calling them; the owner's reaches every host already.
            "--hosts" => {
                it.next_if(|v| !v.starts_with('-'));
                continue;
            }
            // Print the grant these options give and where its tools act,
            // and serve nothing.
            "--describe" => {
                describe = true;
                continue;
            }
            "--json" => {
                json = true;
                continue;
            }
            "--method" => grant
                .methods
                .push(it.next().ok_or("--method needs a name")?.clone()),
            "--pane" => grant.panes.push(
                it.next()
                    .ok_or("--pane needs %N")?
                    .trim_start_matches('%')
                    .parse()
                    .map_err(|_| "--pane needs %N".to_owned())?,
            ),
            "--all-panes" => grant.all_panes = true,
            "--level" => {
                grant.level = it
                    .next()
                    .ok_or("--level needs observe, own, or elsewhere")
                    .and_then(|v| {
                        parse_level(v).map_err(|_| "--level needs observe, own, or elsewhere")
                    })?;
            }
            other => return Err(format!("unknown option {other}")),
        }
        narrow = true;
    }
    if grant.level != api::ActLevel::Unspecified as i32 {
        // An agent's grant: every pane, at its level.
        if grant.panes.is_empty() {
            grant.all_panes = true;
        }
        if grant.methods.is_empty() {
            grant.methods = agent_methods(grant.level);
        }
    }
    if web && narrow {
        grant.methods.push(api::INSPECT_WEB.to_owned());
    }
    if narrow {
        // A narrowed grant always says which hosts it reaches: those
        // `--hosts` names, and none without it.
        if hosts != HostsOption::Absent {
            for m in [api::method::HOSTS_LIST, api::method::HOSTS_CALL] {
                if !lists(&grant.methods, m) {
                    grant.methods.push(m.to_owned());
                }
            }
        }
        grant.hosts = Some(match &hosts {
            HostsOption::Absent => api::HostScope::default(),
            HostsOption::All => api::HostScope {
                all: true,
                names: Vec::new(),
            },
            HostsOption::Names(names) => api::HostScope {
                all: false,
                names: names.clone(),
            },
        });
    } else if let HostsOption::Names(names) = &hosts {
        // Without a level or a method the server holds the user's own
        // authority, which reaches every host: naming some would not
        // limit it.
        return Err(format!(
            "--hosts {} goes with --level or --method: without one this server holds your full authority, on every host",
            names.join(",")
        ));
    }
    if json && !describe {
        return Err("--json goes with --describe".into());
    }
    let options: Vec<String> = args
        .iter()
        .filter(|a| !matches!(a.as_str(), "--describe" | "--json"))
        .cloned()
        .collect();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(async {
        let c = session(d).await?;
        // Started by an agent session's harness: take the session's grant
        // first, so nothing here can exceed it.
        let registered = session_registration();
        let setup = Setup {
            options,
            session: registered.is_some(),
        };
        // A description names the hosts, which the user who asks for it
        // may list; the grant described may not hold `hosts.list`.
        let known = if describe {
            Some(c.call(api::Request::HostsList(api::Empty {})).await)
        } else {
            None
        };
        // Installing writes no pane, so the daemon does not see it: this
        // server allows it exactly when its grant may launch apps.
        let install = if registered.is_some() {
            Err("an agent session's grant does not launch apps, so it does not install them".into())
        } else if narrow && !lists(&grant.methods, api::method::APPS_LAUNCH) {
            Err(format!(
                "installing an app needs `{}` in this server's grant (an agent at own or elsewhere)",
                api::method::APPS_LAUNCH
            ))
        } else {
            Ok(())
        };
        // The grant this connection ends up with, as the daemon answers
        // registering and narrowing; else (the user's own connection) as
        // `grants.current` says, which a narrowed grant need not list.
        let mut held = None;
        if let Some(register) = registered {
            let r = c
                .call(register)
                .await
                .map_err(|e| format!("the agent session's grant: {e}"))?;
            if let api::Response::AppsRegister(r) = r {
                held = r.grant;
            }
        }
        if narrow {
            let r = c
                .call(api::Request::GrantsNarrow(grant))
                .await
                .map_err(|e| format!("grants.narrow: {e}"))?;
            if let api::Response::GrantsNarrow(g) = r {
                held = Some(g);
            }
        }
        let grant = match held {
            Some(g) => g,
            // Without an answer, only the tools that need no daemon.
            None => match c.call(api::Request::GrantsCurrent(api::Empty {})).await {
                Ok(api::Response::GrantsCurrent(g)) => g,
                _ => api::Grant::default(),
            },
        };
        if let Some(known) = known {
            let known = match known {
                Ok(api::Response::HostsList(l)) => Ok(l),
                Ok(_) => Err("hosts.list: unexpected answer".to_owned()),
                Err(e) => Err(format!("hosts.list: {e}")),
            };
            print_description(&grant, install.is_ok(), &setup, known, json)?;
            return Ok(());
        }
        let server = Dreamer {
            client: Arc::new(c),
            leases: Arc::default(),
            apps_root: crate::appdir::root(),
            install,
            own_pane: std::env::var("TMUX_PANE")
                .ok()
                .and_then(|p| p.trim_start_matches('%').parse().ok()),
            grant,
            setup,
        }
        .serve(rmcp::transport::stdio())
        .await
        .map_err(|e| format!("mcp: {e}"))?;
        server.waiting().await.map_err(|e| format!("mcp: {e}"))?;
        Ok::<(), String>(())
    })?;
    Ok(())
}

/// `dream mcp OPTIONS --describe`: the grant the options give, the hosts
/// Dreamer knows, and which tools act where.
fn print_description(
    grant: &api::Grant,
    install: bool,
    setup: &Setup,
    known: Result<api::HostList, String>,
    json: bool,
) -> Result<(), String> {
    let scope = Scope::of(grant, install, setup);
    let level = match api::ActLevel::try_from(grant.level) {
        _ if grant.owner => "owner",
        Ok(api::ActLevel::Observe) => "observe",
        Ok(api::ActLevel::Own) => "own",
        Ok(api::ActLevel::Elsewhere) => "elsewhere",
        _ => "none",
    };
    let holds = |m: &str| grant.owner || lists(&grant.methods, m);
    let pages = [
        (
            "inspect",
            api::INSPECT_WEB,
            "reading and driving pages in web panes",
        ),
        (
            "forward",
            api::FORWARD_WEB,
            "a page at a host's loopback address",
        ),
        ("proxy", api::PROXY_WEB, "pages loaded through a host"),
    ];
    let mut command = vec!["dream".to_owned(), "mcp".to_owned()];
    command.extend(setup.options.iter().cloned());
    let command = command.join(" ");
    if json {
        let v = serde_json::json!({
            "command": command,
            "session": setup.session,
            "grant": {
                "owner": grant.owner,
                "level": level,
                "all_panes": every_pane(grant),
                "panes": grant.panes,
                "methods": grant.methods,
                "hosts": { "all": named(grant).all, "names": named(grant).names },
            },
            "tools": scope,
            "hosts": match &known {
                Ok(l) => serde_json::json!({
                    "known": l.hosts.iter().map(|h| serde_json::json!({
                        "name": h.name,
                        "state": api::LinkState::try_from(h.state).map_or("unknown", |s| s.name()),
                        "detail": h.detail,
                    })).collect::<Vec<_>>(),
                }),
                Err(e) => serde_json::json!({ "error": e }),
            },
            "pages": pages
                .iter()
                .map(|(key, m, _)| ((*key).to_owned(), Value::Bool(holds(m))))
                .collect::<serde_json::Map<_, _>>(),
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    let names = |tools: &[String]| tools.join(", ");
    println!("{command}");
    if setup.session {
        println!("  in an agent session: the grant is the session's");
    }
    if grant.owner {
        println!(
            "  grant:   your full authority: every method, every pane, and nothing asks before it acts"
        );
    } else {
        let panes = if every_pane(grant) {
            "every pane".to_owned()
        } else if grant.panes.is_empty() {
            "no pane".to_owned()
        } else {
            format!(
                "panes {}",
                grant
                    .panes
                    .iter()
                    .map(|p| format!("%{p}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        println!(
            "  grant:   level {level}; {panes}; {}",
            match named_words(grant).as_str() {
                "every host" => "every host".to_owned(),
                "no host" => "no host".to_owned(),
                names => format!("hosts {names}"),
            }
        );
        println!("  methods: {}", names(&grant.methods));
    }
    match &known {
        Ok(l) if l.hosts.is_empty() => println!("  hosts:   Dreamer knows none"),
        Ok(l) => println!(
            "  hosts:   {}",
            l.hosts
                .iter()
                .map(|h| {
                    let state = match api::LinkState::try_from(h.state) {
                        Ok(api::LinkState::Unspecified) => "not connected",
                        Ok(s) => s.name(),
                        Err(_) => "unknown",
                    };
                    format!("{} ({state})", h.name)
                })
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Err(e) => println!("  hosts:   not known ({e})"),
    }
    if scope.host.is_empty() {
        println!("  `host`:  no listed tool takes it");
    } else if scope.forwards {
        println!(
            "  `host`:  {}: each call is forwarded to the host it names{}, {}",
            names(&scope.host),
            if scope.named == "every host" {
                String::new()
            } else {
                format!(" (of {})", scope.named)
            },
            if grant.owner {
                "with your full authority on that host"
            } else {
                "and checked there against this grant"
            }
        );
    } else {
        println!(
            "  `host`:  {}: refused, this grant lacks {}",
            names(&scope.host),
            scope.lacking()
        );
    }
    if let Some(add) = &scope.add {
        println!("           to add it and keep the rest of this grant: {add}");
        println!("           (NAME: a host's name, several with commas, or `all` for every host)");
        if !every_pane(grant) {
            println!(
                "           (`--all-panes` puts every pane of this machine in scope, which every call to a host needs)"
            );
        }
    }
    if !grant.owner && !scope.host.is_empty() {
        println!(
            "           (a call forwarded to a host is checked by its daemon against this grant: the methods, the act level and approvals apply there too)"
        );
    }
    if scope.hosts.is_empty() {
        println!("  `hosts`: no listed tool takes it");
    } else {
        println!(
            "  `hosts`: {}: {}",
            names(&scope.hosts),
            if scope.asks {
                format!(
                    "the daemon asks the hosts listed{}, in the same call",
                    if scope.named == "every host" {
                        String::new()
                    } else {
                        format!(" (of {})", scope.named)
                    }
                )
            } else if every_pane(grant) {
                "refused, this grant names no host".to_owned()
            } else {
                "refused, asking a host needs every pane in the grant".to_owned()
            }
        );
    }
    println!(
        "  local:   the other {} tools act on this machine only",
        scope.local.len()
    );
    for (i, (_, m, what)) in pages.iter().enumerate() {
        println!(
            "  {:<9}`{m}` {}: {what}",
            if i == 0 { "pages:" } else { "" },
            if holds(m) { "held" } else { "not held" },
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a tool's parameters say about hosts is how it calls them: a
    /// tool with `host` forwards its call, and no other tool does.
    #[test]
    fn a_tool_takes_host_exactly_when_it_forwards_its_call() {
        for tool in Dreamer::tool_router().list_all() {
            assert_eq!(
                reach(&tool) == Some(Reach::Forwarded),
                matches!(needs(&tool.name), Some(Needs::OnHost(_))),
                "{}",
                tool.name
            );
        }
    }

    fn setup(options: &str) -> Setup {
        Setup {
            options: options.split_whitespace().map(str::to_owned).collect(),
            session: false,
        }
    }

    #[test]
    fn the_command_that_adds_hosts_keeps_the_options_it_was_started_with() {
        let own = agent_grant(api::ActLevel::Own as i32);
        let none = api::Grant {
            hosts: Some(api::HostScope::default()),
            ..own.clone()
        };
        assert_eq!(
            forwarding_command(&none, &setup("--level own --web-inspect"), None).as_deref(),
            Some("dream mcp --level own --web-inspect --hosts NAME")
        );
        assert_eq!(
            forwarding_command(&none, &setup("--level own"), Some("devbox")).as_deref(),
            Some("dream mcp --level own --hosts devbox")
        );
        // A grant that names panes needs every pane as well.
        let one = api::Grant {
            methods: vec!["terminal.read".into()],
            panes: vec![3],
            hosts: Some(api::HostScope::default()),
            ..api::Grant::default()
        };
        assert_eq!(
            forwarding_command(&one, &setup("--method terminal.read --pane %3"), None).as_deref(),
            Some("dream mcp --method terminal.read --pane %3 --all-panes --hosts NAME")
        );
        // A host the grant does not name joins the ones it names.
        let mut reaching = own.clone();
        reaching.methods.push("hosts.call".into());
        reaching.hosts = Some(api::HostScope {
            all: false,
            names: vec!["devbox".into()],
        });
        let started = setup("--level own --hosts devbox --web-inspect");
        assert_eq!(
            forwarding_command(&reaching, &started, Some("build")).as_deref(),
            Some("dream mcp --level own --web-inspect --hosts devbox,build")
        );
        // Nothing to add for a host it names, nor to a grant that names
        // every host, and no command widens an agent session's grant.
        assert_eq!(
            forwarding_command(&reaching, &started, Some("devbox")),
            None
        );
        assert_eq!(forwarding_command(&reaching, &started, None), None);
        reaching.hosts = Some(api::HostScope {
            all: true,
            names: Vec::new(),
        });
        assert_eq!(
            forwarding_command(&reaching, &setup("--level own --hosts"), Some("build")),
            None
        );
        let session = Setup {
            options: Vec::new(),
            session: true,
        };
        assert_eq!(forwarding_command(&none, &session, None), None);
        let said = how_to_forward(&none, &session, None);
        assert!(
            said.contains("agent session") && !said.contains("--hosts"),
            "{said}"
        );
    }

    #[test]
    fn hosts_takes_names_all_or_nothing() {
        let of = |s: &str| HostsOption::of(&setup(s).options);
        assert_eq!(of("--level own"), HostsOption::Absent);
        assert_eq!(
            of("--level own --hosts devbox,build"),
            HostsOption::Names(vec!["devbox".into(), "build".into()])
        );
        assert_eq!(
            of("--hosts devbox --level own --hosts build"),
            HostsOption::Names(vec!["devbox".into(), "build".into()])
        );
        assert_eq!(of("--level own --hosts all"), HostsOption::All);
        // As registered before hosts were named: every host.
        assert_eq!(of("--level own --hosts"), HostsOption::All);
        assert_eq!(of("--hosts --level own"), HostsOption::All);
    }

    #[test]
    fn a_grant_reaches_the_hosts_it_names() {
        let mut g = agent_grant(api::ActLevel::Observe as i32);
        // Made without a host scope and without `hosts.call`: no host.
        assert!(!forwards(&g) && !asks(&g));
        g.hosts = Some(api::HostScope {
            all: false,
            names: vec!["devbox".into()],
        });
        // Named, but `host` also takes `hosts.call`; `hosts` does not.
        assert!(!forwards(&g) && asks(&g));
        g.methods.push("hosts.call".into());
        assert!(forwards(&g));
        assert_eq!(named_words(&g), "devbox");
        // A tool that starts something is not offered at observe, here or
        // on a host.
        assert!(offers(&g, false, "read_pane") && !offers(&g, false, "start_job"));
        assert_eq!(
            unnamed_host("host `build` is not one this connection's grant names"),
            Some("build")
        );
    }

    #[test]
    fn every_tool_says_what_it_calls() {
        for tool in Dreamer::tool_router().list_all() {
            assert!(needs(&tool.name).is_some(), "{}", tool.name);
        }
    }
}
