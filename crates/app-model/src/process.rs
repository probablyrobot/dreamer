//! Hosting a process app: a package whose `[process]` program draws its
//! own view tree and speaks the app process protocol on its standard
//! input and output (`app-protocol`, `docs/app-protocol.md`).
//!
//! The host starts the program and supervises it:
//! - its view (a whole tree, then keyed patches) is drawn and published
//!   like any app pane's;
//! - input from the pane and from desktops goes to it as events;
//! - its API calls go to the daemon on the host's connection, so under
//!   the app's grant, and only for methods in its manifest's
//!   capabilities;
//! - its standard error is kept, the last lines of it;
//! - when it exits with a failure, the last view stays, marked stale,
//!   with why; `r` starts it again and `q` quits.
//!
//! All of the program's I/O runs on tasks of its own, so a program that
//! stops reading or writing never holds up drawing or input.
//!
//! A script app (`[script]`, an `app.ts`) is hosted the same way: its
//! code runs in an [`Engine`] the host is given, on a thread of its own,
//! and speaks the same protocol over channels instead of pipes. So its
//! calls pass the same capability check, and when it fails (an error the
//! engine cannot recover from, or a call that ran too long) its last view
//! stays, marked stale.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use app_protocol::{AppInfo, AppMessage, CallError, Event, HostMessage, MAX_LINE, PROTOCOL};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;
use view_tree::{Frame, Kind, Node};

use crate::manifest::{Manifest, ProcessSpec};
use crate::model::{App, Link};
use crate::run::{Conn, Endpoint, Input, connect, from_remote, host_trees, host_views, now_ms};
use app_protocol::build;

/// Messages held for a program that is not reading its input. Past this,
/// new ones are not queued and the status line says so.
const QUEUED: usize = 1024;
/// Lines of the program's standard error kept.
const TAIL: usize = 20;
/// How long a call may take (the API's own waits are at most 60 s).
const CALL_TIMEOUT: Duration = Duration::from_secs(70);
/// How long a program has to exit after it is asked to.
const GRACE: Duration = Duration::from_secs(1);

/// Methods only the host itself calls on its connection.
const HOST_ONLY: [&str; 4] = [
    "apps.register",
    "apps.publish",
    "apps.publish_tree",
    "grants.narrow",
];

/// Whether the app may call `method`: it is among `capabilities` (a
/// method, or `service.*`), and not one of the host's own.
pub fn allowed(capabilities: &[String], method: &str) -> Result<(), CallError> {
    if HOST_ONLY.contains(&method) {
        return Err(CallError {
            code: api::code::FORBIDDEN,
            message: format!("`{method}` is the app host's own"),
        });
    }
    let listed = capabilities.iter().any(|c| {
        c == method
            || c.strip_suffix(".*")
                .is_some_and(|s| method.strip_prefix(s).is_some_and(|r| r.starts_with('.')))
    });
    if listed {
        Ok(())
    } else {
        Err(CallError {
            code: api::code::FORBIDDEN,
            message: format!("`{method}` is not in this app's capabilities"),
        })
    }
}

/// Whether a script app's `fetch` is granted: by `net.fetch` in the grant
/// its host's connection holds, as the daemon says (its answer to
/// `apps.register` or `grants.narrow`, else `grants.current`), not by
/// what its manifest declares, so a launch that grants less allows no
/// `fetch`. Until the host knows the grant, `fetch` is refused. A preview
/// or a test runs the package on the user's behalf with no launch, so
/// there it is what the manifest declares ([`NetGrant::declared`]).
///
/// The host keeps one for the app's life and the engine reads it at each
/// request, so an engine started again sees the grant already known.
#[derive(Debug, Clone, Default)]
pub struct NetGrant(Arc<AtomicU8>);

// Its states; 0 (the default) is not known yet.
const NET_GRANTED: u8 = 1;
const NET_REFUSED: u8 = 2;

impl NetGrant {
    /// As the capabilities `methods` declare: for a preview or a test.
    pub fn declared(methods: &[String]) -> NetGrant {
        let g = NetGrant::default();
        g.declare(methods);
        g
    }

    fn declare(&self, methods: &[String]) {
        let on = allowed(methods, crate::manifest::NET_FETCH).is_ok();
        self.0
            .store(if on { NET_GRANTED } else { NET_REFUSED }, Ordering::SeqCst);
    }

    /// From the grant the host's connection holds; none when the daemon
    /// did not say, which grants nothing.
    pub fn set(&self, grant: Option<&api::Grant>) {
        let on = grant
            .is_some_and(|g| g.owner || allowed(&g.methods, crate::manifest::NET_FETCH).is_ok());
        self.0
            .store(if on { NET_GRANTED } else { NET_REFUSED }, Ordering::SeqCst);
    }

    /// Whether `fetch` may run; why not otherwise.
    pub fn check(&self) -> Result<(), String> {
        match self.0.load(Ordering::SeqCst) {
            NET_GRANTED => Ok(()),
            NET_REFUSED => Err(format!(
                "fetch: this app's grant does not include `{}`",
                crate::manifest::NET_FETCH
            )),
            _ => Err(
                "fetch: the app's grant is not known yet (it is not connected to the daemon)"
                    .into(),
            ),
        }
    }
}

/// What the program's output reader saw.
enum Out {
    Line(String),
    TooLong,
    End,
    /// A script app's engine stopped it, for this reason.
    Failed(String),
    /// A script app asked to quit.
    Quit,
}

/// What a script app's engine is given: the app, its JavaScript, and its
/// end of the protocol.
#[derive(Debug)]
pub struct EngineStart {
    pub app: AppInfo,
    /// The source's name, for positions in errors (`app.ts`).
    pub name: String,
    pub js: String,
    /// Data for a preview, as JSON: the app draws it instead of loading.
    pub fixture: Option<String>,
    /// The hosts its `fetch` may reach, as the manifest's `[net]` lists
    /// them; `fetch` also needs `net.fetch` in the app's grant (`net`).
    pub hosts: Vec<String>,
    /// Whether `fetch` is granted, as the host learns it.
    pub net: NetGrant,
    /// Messages from the host, one line each.
    pub input: mpsc::Receiver<String>,
    pub output: mpsc::UnboundedSender<EngineOut>,
}

/// What a script app's engine says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineOut {
    /// A protocol message, one line.
    Line(String),
    /// A line the app logged, kept like a program's standard error.
    Log(String),
    /// The app stopped and cannot go on: why.
    Failed(String),
    /// The app asked to quit.
    Quit,
}

/// Starts a script app's engine (the app host's TypeScript runtime). It
/// runs off the caller's thread and ends when its input closes.
pub type Engine = Arc<dyn Fn(EngineStart) -> Result<(), String> + Send + Sync>;

/// A script app's JavaScript and the name it goes by: the source itself,
/// or for TypeScript the JavaScript built from it, which must match it.
pub fn script_js(dir: &Path, m: &Manifest) -> Result<(String, String), String> {
    let spec = m.script.as_ref().ok_or("not a script app")?;
    let src = dir.join(&spec.source);
    let text = std::fs::read_to_string(&src).map_err(|e| format!("{}: {e}", src.display()))?;
    match build::kind(&spec.source) {
        Some(build::Kind::TypeScript) => {
            let out = build::output(&spec.source);
            let rebuild = format!(
                "run `dream app check {}` to build it from {}",
                dir.display(),
                spec.source
            );
            let js = std::fs::read_to_string(dir.join(&out))
                .map_err(|_| format!("script: {out} is not built; {rebuild}"))?;
            if !build::built_from(&js, &text) {
                return Err(format!(
                    "script: {out} was built from another {}; {rebuild}",
                    spec.source
                ));
            }
            Ok((spec.source.clone(), js))
        }
        Some(build::Kind::JavaScript) => Ok((spec.source.clone(), text)),
        None => Err(format!(
            "script.source: `{}` is not .ts or .js",
            spec.source
        )),
    }
}

/// A running program: where its input goes, what it wrote, its standard
/// error, and itself.
struct Running {
    /// The program; none for a script app, whose engine ends when its
    /// input closes.
    child: Option<tokio::process::Child>,
    to_app: Option<mpsc::Sender<String>>,
    out: mpsc::Receiver<Out>,
    tail: Arc<Mutex<VecDeque<String>>>,
    /// Reading its standard error, until it ends.
    said: tokio::task::JoinHandle<()>,
    hello: bool,
    /// Its named views' trees (its main view is kept by the caller).
    views: std::collections::BTreeMap<String, Frame>,
}

impl Running {
    /// Queue `m` for the program. False when it is not reading.
    fn send(&self, m: &HostMessage) -> bool {
        self.to_app
            .as_ref()
            .is_some_and(|t| t.try_send(app_protocol::line(m)).is_ok())
    }

    /// The last line of its standard error.
    fn last_said(&self) -> Option<String> {
        self.tail.lock().ok().and_then(|t| t.back().cloned())
    }

    /// Ask it to stop, close its input, and wait a moment for it; kill it
    /// after that.
    async fn stop(mut self) {
        self.send(&HostMessage::Quit);
        self.to_app = None;
        let Some(child) = self.child.as_mut() else {
            return;
        };
        if tokio::time::timeout(GRACE, child.wait()).await.is_err() {
            let _ = child.kill().await;
        }
    }
}

/// The program to run for `spec`, from the package directory `dir`.
fn program(dir: &Path, spec: &ProcessSpec) -> PathBuf {
    let prog = spec.command.first().map_or("", String::as_str);
    if prog.contains('/') && !Path::new(prog).is_absolute() {
        dir.join(prog)
    } else {
        PathBuf::from(prog)
    }
}

/// Start the program and its I/O tasks, or a script app's engine, and say
/// hello.
fn start(
    dir: &Path,
    m: &Manifest,
    live: bool,
    engine: Option<&Engine>,
    fixture: Option<String>,
    net: &NetGrant,
) -> Result<Running, String> {
    let running = if m.is_script() {
        start_script(dir, m, engine, fixture, net)?
    } else {
        start_program(dir, m)?
    };
    running.send(&HostMessage::Hello {
        protocol: PROTOCOL,
        app: info(m),
        methods: m.methods(),
        live,
    });
    Ok(running)
}

fn info(m: &Manifest) -> AppInfo {
    AppInfo {
        id: m.id.clone(),
        version: m.version.clone(),
        title: m.title.clone(),
        panes: crate::roles()
            .into_iter()
            .map(|(role, pane)| (role, format!("%{pane}")))
            .collect(),
    }
}

/// Keep `line` as the last of the tail.
fn keep(tail: &Mutex<VecDeque<String>>, line: &str) {
    let line: String = line.chars().take(500).collect();
    if let Ok(mut t) = tail.lock() {
        if t.len() == TAIL {
            t.pop_front();
        }
        t.push_back(line);
    }
}

/// Start a script app's engine; what it logs is kept as a program's
/// standard error is.
fn start_script(
    dir: &Path,
    m: &Manifest,
    engine: Option<&Engine>,
    fixture: Option<String>,
    net: &NetGrant,
) -> Result<Running, String> {
    let engine = engine.ok_or("this host does not run script apps")?;
    let (name, js) = script_js(dir, m)?;
    let (to_app, input) = mpsc::channel::<String>(QUEUED);
    let (output, mut said_rx) = mpsc::unbounded_channel();
    engine(EngineStart {
        app: info(m),
        name,
        js,
        fixture,
        hosts: m.net_hosts(),
        net: net.clone(),
        input,
        output,
    })?;
    let (out_tx, out) = mpsc::channel::<Out>(64);
    let tail = Arc::new(Mutex::new(VecDeque::new()));
    let kept = tail.clone();
    let said = tokio::spawn(async move {
        while let Some(o) = said_rx.recv().await {
            let msg = match o {
                EngineOut::Line(l) => Out::Line(l),
                EngineOut::Log(l) => {
                    keep(&kept, &l);
                    continue;
                }
                EngineOut::Failed(why) => Out::Failed(why),
                EngineOut::Quit => Out::Quit,
            };
            let last = !matches!(msg, Out::Line(_));
            if out_tx.send(msg).await.is_err() || last {
                return;
            }
        }
        let _ = out_tx.send(Out::End).await;
    });
    Ok(Running {
        views: std::collections::BTreeMap::new(),
        child: None,
        to_app: Some(to_app),
        out,
        tail,
        said,
        hello: false,
    })
}

/// What of the host's own environment a program is given: where things
/// are, who the user is, the locale and the display, and how to reach the
/// network. Nothing that could be somebody's secret.
const BASE_ENV: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "TERM",
    "COLORTERM",
    "LANG",
    "TZ",
    "TMPDIR",
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "XAUTHORITY",
    "SSH_AUTH_SOCK",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "no_proxy",
];

/// How long the user's shell may take to say what the named variables
/// are.
const SHELL_ENV_WAIT: Duration = Duration::from_secs(8);

/// A program's environment: the base, the host's `LC_*`, `XDG_*` and
/// `DREAMER_*` (never the launch ticket), and each name in `asked` as the
/// user's shell has it now, else as the host has it.
fn program_env(asked: &[String]) -> Vec<(String, String)> {
    env_from(asked, &platform::shell_env(asked, SHELL_ENV_WAIT))
}

/// [`program_env`], with what the shell has `now`.
fn env_from(
    asked: &[String],
    now: &std::collections::BTreeMap<String, String>,
) -> Vec<(String, String)> {
    let kept = |name: &str| {
        BASE_ENV.contains(&name)
            || name.starts_with("LC_")
            || name.starts_with("XDG_")
            || (name.starts_with("DREAMER_")
                && name != "DREAMER_LAUNCH_ID"
                && name != "DREAMER_LAUNCH_TICKET")
    };
    let mut env: Vec<(String, String)> = std::env::vars().filter(|(k, _)| kept(k)).collect();
    for name in asked {
        let value = now.get(name).cloned().or_else(|| std::env::var(name).ok());
        // One the shell does not have is not set: the program says what
        // it misses.
        if let Some(v) = value {
            env.retain(|(k, _)| k != name);
            env.push((name.clone(), v));
        }
    }
    env
}

/// The variable that names the app's settings folder.
pub const SETTINGS_ENV: &str = "DREAMER_APP_SETTINGS";

/// Where app `id` keeps what the user chose in it:
/// `<config dir>/app-settings/<id>`, which the environment versions with
/// the rest of the configuration. `None` for an id that is not a folder
/// name, or with no configuration directory.
pub fn settings_dir(id: &str) -> Option<std::path::PathBuf> {
    let plain = !id.is_empty()
        && !id.starts_with('.')
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    plain
        .then(workspace_config::config_dir)
        .flatten()
        .map(|c| c.join(SETTINGS_DIR).join(id))
}

/// The folder of the configuration directory that holds every app's
/// settings folder.
pub const SETTINGS_DIR: &str = "app-settings";

/// Start the program and its I/O tasks.
fn start_program(dir: &Path, m: &Manifest) -> Result<Running, String> {
    let spec = m.process.as_ref().ok_or("not a process app")?;
    let prog = program(dir, spec);
    let mut child = tokio::process::Command::new(&prog)
        .args(spec.command.iter().skip(1))
        .current_dir(dir)
        // Not the host's environment, which is the daemon's or tmux's
        // from whenever that started: a base every program needs, and
        // the variables the manifest names, as the user's shell has them
        // now. The launch ticket is the host's; the program never sees it.
        .env_clear()
        .envs(program_env(&spec.env))
        .env("DREAMER_APP_PROTOCOL", PROTOCOL.to_string())
        // Where it keeps the user's settings, by its id whatever name it
        // is installed under. The program makes the folder when it has
        // something to keep.
        .envs(settings_dir(&m.id).map(|d| (SETTINGS_ENV, d)))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("could not start {}: {e}", prog.display()))?;
    let (Some(mut stdin), Some(stdout), Some(stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        return Err("the program's standard streams are missing".into());
    };
    let (to_app, mut queued) = mpsc::channel::<String>(QUEUED);
    tokio::spawn(async move {
        while let Some(line) = queued.recv().await {
            if stdin.write_all(line.as_bytes()).await.is_err() || stdin.flush().await.is_err() {
                return;
            }
        }
    });
    let (out_tx, out) = mpsc::channel::<Out>(64);
    tokio::spawn(async move {
        let mut reader = BufReader::new(stdout);
        loop {
            let mut buf = Vec::new();
            let read = (&mut reader)
                .take(MAX_LINE as u64 + 1)
                .read_until(b'\n', &mut buf)
                .await;
            let msg = match read {
                Ok(0) | Err(_) => Out::End,
                Ok(_) if buf.last() != Some(&b'\n') && buf.len() > MAX_LINE => Out::TooLong,
                Ok(_) => Out::Line(String::from_utf8_lossy(&buf).trim_end().to_owned()),
            };
            let last = !matches!(msg, Out::Line(_));
            if out_tx.send(msg).await.is_err() || last {
                return;
            }
        }
    });
    let tail = Arc::new(Mutex::new(VecDeque::new()));
    let kept = tail.clone();
    let said = tokio::spawn(async move {
        let mut lines = BufReader::new(stderr).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            keep(&kept, &line);
        }
    });
    Ok(Running {
        views: std::collections::BTreeMap::new(),
        child: Some(child),
        to_app: Some(to_app),
        out,
        tail,
        said,
        hello: false,
    })
}

/// What one line from the program does to the view.
enum Said {
    Nothing,
    /// The view changed.
    Drawn,
    /// A named view changed (`Running::views`).
    Other(String),
    /// Answer this call.
    Call(u64, String, Value),
    /// A broken exchange: stop the program, for this reason.
    Broken(String),
}

/// Take one line from the program: its hello, a view, a patch, or a call.
fn take_line(line: &str, running: &mut Running, view: &mut Option<Frame>) -> Said {
    if line.is_empty() {
        return Said::Nothing;
    }
    let msg: AppMessage = match serde_json::from_str(line) {
        Ok(m) => m,
        Err(e) => return Said::Broken(format!("an unreadable message: {e}")),
    };
    if !running.hello {
        return match msg {
            AppMessage::Hello { protocol, .. } if protocol == PROTOCOL => {
                running.hello = true;
                Said::Nothing
            }
            AppMessage::Hello { protocol, .. } => Said::Broken(format!(
                "the app speaks protocol {protocol}; this host speaks {PROTOCOL}"
            )),
            _ => Said::Broken("the app did not answer the hello first".into()),
        };
    }
    match msg {
        AppMessage::Hello { .. } => Said::Broken("a second hello".into()),
        AppMessage::View {
            mut tree,
            view: named,
        } => {
            if let Err(e) = tree.check() {
                return Said::Broken(format!("a bad tree: {e}"));
            }
            tree.bound_charts();
            match named.filter(|n| n != app_protocol::MAIN_VIEW) {
                None => {
                    *view = Some(tree);
                    Said::Drawn
                }
                Some(n) if !app_protocol::valid_view_name(&n) => {
                    Said::Broken(format!("`{n}` is not a view name"))
                }
                Some(n) => {
                    running.views.insert(n.clone(), tree);
                    Said::Other(n)
                }
            }
        }
        AppMessage::Patch { ops, view: named } => {
            let named = named.filter(|n| n != app_protocol::MAIN_VIEW);
            let current = match &named {
                None => view.clone(),
                Some(n) => running.views.get(n).cloned(),
            };
            let Some(mut next) = current else {
                running.send(&HostMessage::Resync {
                    reason: "no tree yet".into(),
                    view: named,
                });
                return Said::Nothing;
            };
            match view_tree::apply(&mut next, &ops).and_then(|()| next.check()) {
                Ok(()) => match named {
                    None => {
                        *view = Some(next);
                        Said::Drawn
                    }
                    Some(n) => {
                        running.views.insert(n.clone(), next);
                        Said::Other(n)
                    }
                },
                Err(reason) => {
                    running.send(&HostMessage::Resync {
                        reason,
                        view: named,
                    });
                    Said::Nothing
                }
            }
        }
        AppMessage::Call { id, method, params } => Said::Call(id, method, params),
    }
}

/// Call `method` on the daemon; the result as JSON, or the error.
async fn call(c: &client::Client, method: &str, params: Value) -> Result<Value, CallError> {
    let req = api::Request::from_json(method, params).map_err(|e| CallError {
        code: match e {
            api::CallError::UnknownMethod(_) => api::code::METHOD_NOT_FOUND,
            _ => api::code::INVALID_PARAMS,
        },
        message: e.to_string(),
    })?;
    match tokio::time::timeout(CALL_TIMEOUT, c.call(req)).await {
        Err(_) => Err(CallError {
            code: api::code::UNAVAILABLE,
            message: "no answer in time".into(),
        }),
        Ok(Ok(r)) => Ok(r.to_json()),
        Ok(Err(client::ClientError::Rpc(e))) => Err(CallError {
            code: e.code,
            message: e.message,
        }),
        Ok(Err(e)) => Err(CallError {
            code: api::code::UNAVAILABLE,
            message: e.to_string(),
        }),
    }
}

/// The input as an event for the program.
fn event(i: Input) -> Option<Event> {
    Some(match i {
        Input::InView { input, .. } => return event(*input),
        Input::Key(key) => Event::Key { key },
        Input::Text(text) => Event::Text { text },
        Input::Select { node, index } => Event::Select {
            node,
            index: index as u64,
        },
        Input::Scroll { node, steps } => Event::Scroll { node, steps },
        Input::Redraw | Input::Quit => return None,
    })
}

/// What is drawn before the program's first view.
fn waiting(m: &Manifest, what: &str) -> Frame {
    Frame {
        title: m.title.clone(),
        status: String::new(),
        focus: None,
        root: Node::new(
            "host",
            Kind::Text {
                text: what.to_owned(),
            },
        ),
    }
}

/// A live preview of a package (`dream app preview --open`): the app runs
/// as [`preview_process`] runs it, from its fixtures, with every call
/// answered from `fixtures/calls.json` and none sent to the daemon; and it
/// starts again whenever a file of its package changes.
#[derive(Debug, Clone, Default)]
pub struct Preview {
    /// A file whose text, when there is any, is shown in the status line:
    /// what the last build of the app's TypeScript said.
    pub status_file: Option<PathBuf>,
}

/// Files a preview follows, at most this many.
const WATCHED: usize = 2000;

/// One file of a package as a preview compares it.
pub type Stamp = (PathBuf, std::time::SystemTime, u64);

/// What a preview compares to see that its package changed: every file of
/// the package directory `dir` (recursively), by path, modification time,
/// and size. Left out: hidden entries, `types/` and `node_modules/` (for
/// editors), `fixtures/expect/` (a test's screens), and `skip` (a script
/// app's TypeScript, which it runs only once it is built).
pub fn package_stamp(dir: &Path, skip: Option<&Path>) -> Vec<Stamp> {
    fn walk(dir: &Path, top: &Path, skip: Option<&Path>, out: &mut Vec<Stamp>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for e in entries {
            if out.len() >= WATCHED {
                return;
            }
            let path = e.path();
            let name = e.file_name();
            let name = name.to_string_lossy();
            let rel = path.strip_prefix(top).unwrap_or(&path);
            if name.starts_with('.')
                || (dir == top && (name == "types" || name == "node_modules"))
                || rel == Path::new("fixtures/expect")
                || Some(rel) == skip
            {
                continue;
            }
            let Ok(meta) = e.metadata() else { continue };
            if meta.is_dir() {
                walk(&path, top, skip, out);
            } else {
                let at = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
                out.push((rel.to_path_buf(), at, meta.len()));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, skip, &mut out);
    out
}

/// A script app's TypeScript source, which a preview does not follow
/// itself: it runs the JavaScript built from it.
fn typescript_source(m: &Manifest) -> Option<PathBuf> {
    m.script
        .as_ref()
        .filter(|s| build::kind(&s.source) == Some(build::Kind::TypeScript))
        .map(|s| PathBuf::from(&s.source))
}

/// What a preview runs: the manifest, its text, the script's fixture, and
/// the answers to calls.
type Previewed = (
    Manifest,
    String,
    Option<String>,
    serde_json::Map<String, Value>,
);

fn load_preview(path: &Path, dir: &Path) -> Result<Previewed, String> {
    let (m, text) = crate::run::load_with_text(&path.display().to_string())?;
    let fixture = load_fixture(dir, &m)?;
    let calls = call_fixtures(dir)?;
    Ok((m, text, fixture, calls))
}

/// Run the process app at `path` against the daemon at `endpoint`. Input
/// from `inputs` and from desktops goes to the program; `publish` gets
/// every view to draw, with what its `terminal` nodes show. Returns when
/// the user quits (Ctrl-c, or `q` once the program has stopped) or the
/// program exits successfully. With `preview`, it runs as a live
/// [`Preview`].
pub async fn run_process(
    path: PathBuf,
    endpoint: Endpoint,
    engine: Option<Engine>,
    preview: Option<Preview>,
    inputs: &mut mpsc::UnboundedReceiver<Input>,
    publish: &mut dyn FnMut(&Frame, &crate::embeds::Embeds) -> Result<(), String>,
) -> Result<(), String> {
    run_process_with(
        path,
        endpoint,
        engine,
        preview,
        inputs,
        publish,
        &crate::bound::Streams::default(),
    )
    .await
}

/// [`run_process`], following the streams the program's tree binds into
/// `streams` (for the presentation to draw them); `publish` is called
/// again when they change.
pub async fn run_process_with(
    path: PathBuf,
    endpoint: Endpoint,
    engine: Option<Engine>,
    preview: Option<Preview>,
    inputs: &mut mpsc::UnboundedReceiver<Input>,
    publish: &mut dyn FnMut(&Frame, &crate::embeds::Embeds) -> Result<(), String>,
    streams: &crate::bound::Streams,
) -> Result<(), String> {
    let mut follower = crate::bound::Follower::new(None);
    let dir = path
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let (mut manifest, mut source, mut fixture, mut calls) = if preview.is_some() {
        load_preview(&path, &dir)?
    } else {
        let (m, text) = crate::run::load_with_text(&path.display().to_string())?;
        (m, text, None, serde_json::Map::new())
    };
    let mut methods = manifest.methods();
    // A preview's package as it was when the app last started, what its
    // build said last, and how many times it started again.
    let mut stamp = package_stamp(&dir, typescript_source(&manifest).as_deref());
    let mut note: Option<String> = None;
    let mut reloads = 0u32;
    // Not launched with a ticket: the connection would be the user's
    // own, so it gives that up down to the package's capabilities.
    let endpoint = Endpoint {
        narrow: endpoint.narrow || (endpoint.ticket && crate::run::ticket().is_none()),
        ..endpoint
    };
    let mut app = App::new(manifest.clone());
    app.embeds.dir = Some(dir.clone());
    // Reads the panes `terminal` nodes show, while connected.
    let mut terminals: Option<crate::embeds::Follower> = None;
    let mut view: Option<Frame> = None;
    let mut stopped: Option<String> = None;
    let mut status: Option<String> = None;
    // `fetch`: granted by the daemon's grant once connected; in a
    // preview, as the package declares.
    let net = if preview.is_some() {
        NetGrant::declared(&methods)
    } else {
        NetGrant::default()
    };
    let mut running = match start(
        &dir,
        &manifest,
        false,
        engine.as_ref(),
        fixture.clone(),
        &net,
    ) {
        Ok(r) => Some(r),
        Err(e) => {
            stopped = Some(e);
            None
        }
    };
    let mut conn: Option<Conn> = None;
    let mut registered = false;
    let mut gave_up = false;
    let mut retry = tokio::time::Instant::now();
    let mut backoff = Duration::from_millis(500);
    let mut tick = tokio::time::interval(Duration::from_millis(200));
    let mut hosting: Option<tokio::sync::watch::Sender<String>> = None;
    let mut hosting_tree: Option<tokio::sync::watch::Sender<Option<Frame>>> = None;
    // The named views' publishers, made as each view first draws.
    let mut hosting_views: std::collections::BTreeMap<
        String,
        tokio::sync::watch::Sender<Option<Frame>>,
    > = std::collections::BTreeMap::new();
    let (answers_tx, mut answers) = mpsc::unbounded_channel::<(u64, Result<Value, CallError>)>();
    let mut dirty = true;
    loop {
        if dirty {
            let mut shown = view
                .clone()
                .unwrap_or_else(|| waiting(&manifest, "starting…"));
            if let Some(why) = &stopped {
                shown.status = format!("stale: {why}  | r restart  q quit");
            } else if let Some(s) = &status {
                shown.status = format!("{}  | {s}", shown.status);
            }
            if preview.is_some() {
                let what = match reloads {
                    0 => "preview from fixtures".to_owned(),
                    n => format!("preview from fixtures, reloaded {n}x"),
                };
                shown.status = match (&note, shown.status.is_empty()) {
                    (Some(n), _) => format!("{n}  | {what}"),
                    (None, true) => what,
                    (None, false) => format!("{}  | {what}", shown.status),
                };
            }
            app.embeds.mark(&mut shown);
            if let Some(c) = conn.as_ref()
                && follower.sync(&c.client, &shown, streams).await.is_err()
            {
                follower.reset();
            }
            if let Some(f) = &terminals {
                f.want(crate::embeds::panes_named(&shown));
            }
            publish(&shown, &app.embeds)?;
            if let Some(h) = &hosting {
                h.send_replace(app.to_published(&source));
            }
            if let Some(h) = &hosting_tree {
                h.send_replace(Some(shown));
            }
            dirty = false;
        }
        let out = async {
            match running.as_mut() {
                Some(r) => r.out.recv().await,
                None => std::future::pending().await,
            }
        };
        let pushed = async {
            match conn.as_mut() {
                Some(c) => c.pushed.recv().await,
                None => std::future::pending().await,
            }
        };
        let screens = async {
            match terminals.as_mut() {
                Some(f) => f.next().await,
                None => std::future::pending().await,
            }
        };
        let mut lost: Option<String> = None;
        let mut input: Option<Input> = None;
        tokio::select! {
            s = screens => match s {
                Some((pane, screen)) => {
                    if let crate::embeds::Screen::Refused(why) = &screen {
                        status = Some(format!("terminal %{pane}: {why}"));
                    }
                    app.embeds.panes.insert(pane, screen);
                    dirty = true;
                }
                None => terminals = None,
            },
            i = inputs.recv() => match i {
                None | Some(Input::Quit) => break,
                Some(i) => input = Some(i),
            },
            o = out => match o {
                Some(Out::Line(line)) => {
                    let Some(r) = running.as_mut() else { continue };
                    match take_line(&line, r, &mut view) {
                        Said::Nothing => {}
                        Said::Drawn => dirty = true,
                        Said::Other(n) => {
                            // Kept by the daemon for whoever shows it; the
                            // pane shows the main view.
                            if let (Some(c), Some(tree)) = (conn.as_ref().filter(|_| registered), r.views.get(&n)) {
                                // Resolved as the main view is: a page of
                                // its own, an image, a terminal it may show.
                                let mut tree = tree.clone();
                                app.embeds.mark(&mut tree);
                                hosting_views
                                    .entry(n.clone())
                                    .or_insert_with(|| host_trees(c.client.clone(), Some(n.clone())))
                                    .send_replace(Some(tree));
                            }
                        }
                        Said::Call(id, method, _) if preview.is_some() => {
                            let (result, error) = match fixture_answer(&calls, &methods, &method) {
                                Ok(v) => (Some(v), None),
                                Err(e) => (None, Some(e)),
                            };
                            r.send(&HostMessage::Result { id, result, error });
                        }
                        Said::Call(id, method, params) => {
                            let answer = allowed(&methods, &method).and_then(|()| {
                                conn.as_ref().map(|c| c.client.clone()).ok_or(CallError {
                                    code: api::code::UNAVAILABLE,
                                    message: "not connected to the daemon".into(),
                                })
                            });
                            match answer {
                                Err(error) => {
                                    r.send(&HostMessage::Result { id, result: None, error: Some(error) });
                                }
                                Ok(client) => {
                                    let tx = answers_tx.clone();
                                    tokio::spawn(async move {
                                        let _ = tx.send((id, call(&client, &method, params).await));
                                    });
                                }
                            }
                        }
                        Said::Broken(why) => {
                            if let Some(r) = running.take() {
                                r.stop().await;
                            }
                            stopped = Some(why);
                            dirty = true;
                        }
                    }
                }
                Some(Out::TooLong) => {
                    if let Some(r) = running.take() {
                        r.stop().await;
                    }
                    stopped = Some(format!("a message over {MAX_LINE} bytes"));
                    dirty = true;
                }
                Some(Out::Quit) => {
                    if let Some(r) = running.take() {
                        r.stop().await;
                    }
                    return Ok(());
                }
                Some(Out::Failed(why)) => {
                    if let Some(r) = running.take() {
                        r.stop().await;
                    }
                    app.link = Link::Stale(now_ms(), why.clone());
                    stopped = Some(why);
                    dirty = true;
                }
                Some(Out::End) | None => {
                    // Its output ended: it exits now, or is stopped.
                    let Some(mut r) = running.take() else { continue };
                    r.to_app = None;
                    let status = match r.child.as_mut() {
                        None => None,
                        Some(child) => match tokio::time::timeout(GRACE, child.wait()).await {
                            Ok(Ok(s)) => Some(s),
                            _ => {
                                let _ = child.kill().await;
                                None
                            }
                        },
                    };
                    if status.is_some_and(|s| s.success()) {
                        return Ok(());
                    }
                    // What it said last, once its standard error is read.
                    let _ = tokio::time::timeout(GRACE, &mut r.said).await;
                    let what = match status.and_then(|s| s.code()) {
                        Some(code) => format!("the app exited with status {code}"),
                        None if status.is_some() => "the app was killed by a signal".to_owned(),
                        None => "the app closed its output".to_owned(),
                    };
                    stopped = Some(match r.last_said() {
                        Some(said) => format!("{what}: {said}"),
                        None => what,
                    });
                    app.link = Link::Stale(now_ms(), stopped.clone().unwrap_or_default());
                    dirty = true;
                }
            },
            a = answers.recv() => {
                if let (Some((id, answer)), Some(r)) = (a, running.as_ref()) {
                    let (result, error) = match answer {
                        Ok(v) => (Some(v), None),
                        Err(e) => (None, Some(e)),
                    };
                    r.send(&HostMessage::Result { id, result, error });
                }
            }
            p = pushed => match p {
                Some(client::Pushed::Event { topic, payload, .. }) => {
                    match api::Notification::decode(&topic, &payload) {
                        Ok(api::Notification::AppsInput(i)) => input = from_remote(&i),
                        // A bound node's stream: drawn, not the program's.
                        Ok(n) if streams.take(&n) => dirty = true,
                        Ok(n) => {
                            if let Some(r) = running.as_ref() {
                                r.send(&HostMessage::Notify { topic, payload: n.to_json() });
                            }
                        }
                        Err(_) => {}
                    }
                }
                Some(client::Pushed::Closed { error }) => {
                    lost = Some(error.unwrap_or_else(|| "the daemon closed the connection".into()));
                }
                Some(_) => {}
                None => lost = Some("the daemon closed the connection".into()),
            },
            _ = tick.tick() => {
                if let Some(p) = &preview {
                    let said = p
                        .status_file
                        .as_ref()
                        .and_then(|f| std::fs::read_to_string(f).ok())
                        .map(|t| t.trim().to_owned())
                        .filter(|t| !t.is_empty());
                    if said != note {
                        note = said;
                        dirty = true;
                    }
                    let now = package_stamp(&dir, typescript_source(&manifest).as_deref());
                    if now != stamp {
                        stamp = now;
                        dirty = true;
                        match load_preview(&path, &dir) {
                            Ok((m, text, fx, answers)) => {
                                if let Some(r) = running.take() {
                                    r.stop().await;
                                }
                                reloads += 1;
                                status = None;
                                stopped = None;
                                net.declare(&m.methods());
                                match start(&dir, &m, false, engine.as_ref(), fx.clone(), &net) {
                                    Ok(r) => running = Some(r),
                                    Err(e) => stopped = Some(e),
                                }
                                app = App::new(m.clone());
                                app.embeds.dir = Some(dir.clone());
                                methods = m.methods();
                                (manifest, source, fixture, calls) = (m, text, fx, answers);
                            }
                            // The running version stays.
                            Err(e) => status = Some(format!("not reloaded: {e}")),
                        }
                    }
                }
                let now = tokio::time::Instant::now();
                if conn.is_none() && !gave_up && now >= retry {
                    match connect(&endpoint, &mut registered, &[], &methods).await {
                        Ok(c) => {
                            app.embeds.grant = crate::embeds::grant_of(&c).await;
                            if preview.is_none() {
                                net.set(app.embeds.grant.as_ref());
                            }
                            terminals = Some(crate::embeds::Follower::start(c.client.clone()));
                            if registered && hosting.is_none() {
                                hosting = Some(host_views(c.client.clone()));
                                hosting_tree = Some(host_trees(c.client.clone(), None));
                                // Views drawn before the connection.
                                if let Some(r) = running.as_ref() {
                                    for (n, tree) in &r.views {
                                        let h = host_trees(c.client.clone(), Some(n.clone()));
                                        let mut tree = tree.clone();
                                        app.embeds.mark(&mut tree);
                                        h.send_replace(Some(tree));
                                        hosting_views.insert(n.clone(), h);
                                    }
                                }
                            }
                            conn = Some(c);
                            app.link = Link::Live;
                            backoff = Duration::from_millis(500);
                            // A preview's app runs from fixtures, never
                            // live.
                            if let Some(r) = running.as_ref().filter(|_| preview.is_none()) {
                                r.send(&HostMessage::Link { live: true, reason: None });
                            }
                            dirty = true;
                        }
                        Err((e, over)) => {
                            gave_up = over;
                            retry = now + backoff;
                            backoff = (backoff * 2).min(Duration::from_secs(5));
                            if !matches!(app.link, Link::Stale(..)) {
                                app.link = Link::Stale(now_ms(), e);
                                dirty = true;
                            }
                        }
                    }
                }
            }
        }
        if let Some(i) = input {
            dirty = true;
            if let Input::Key(k) = &i {
                // Ctrl-c is the host's: it always quits.
                if k == "Ctrl-c" {
                    break;
                }
                if running.is_none() {
                    match k.as_str() {
                        "q" | "Esc" => break,
                        "r" => {
                            let live = conn.is_some() && preview.is_none();
                            match start(
                                &dir,
                                &manifest,
                                live,
                                engine.as_ref(),
                                fixture.clone(),
                                &net,
                            ) {
                                Ok(r) => {
                                    running = Some(r);
                                    stopped = None;
                                    status = None;
                                    app.link = if conn.is_some() {
                                        Link::Live
                                    } else {
                                        Link::Connecting
                                    };
                                }
                                Err(e) => stopped = Some(e),
                            }
                        }
                        _ => {}
                    }
                    continue;
                }
            }
            let view = match &i {
                Input::InView { view, .. } => Some(view.clone()),
                _ => None,
            };
            if let (Some(e), Some(r)) = (event(i), running.as_ref()) {
                status = (!r.send(&HostMessage::Event { event: e, view }))
                    .then(|| "the app is not reading its input; input was not sent".to_owned());
            }
        }
        if let Some(why) = lost {
            conn = None;
            // The publishers ended with the connection; the next one
            // starts them again and sends the whole views.
            hosting = None;
            hosting_tree = None;
            hosting_views.clear();
            follower.reset();
            terminals = None;
            if let Some(r) = running.as_ref() {
                r.send(&HostMessage::Link {
                    live: false,
                    reason: Some(why.clone()),
                });
            }
            app.link = Link::Stale(now_ms(), why);
            retry = tokio::time::Instant::now() + backoff;
            dirty = true;
        }
    }
    if let Some(r) = running.take() {
        r.stop().await;
    }
    Ok(())
}

/// A script app's data for a preview or a test: `fixtures/load.json`,
/// when it has one.
fn load_fixture(dir: &Path, manifest: &Manifest) -> Result<Option<String>, String> {
    Ok(
        match std::fs::read_to_string(dir.join("fixtures").join("load.json")) {
            Ok(text) if manifest.is_script() => {
                serde_json::from_str::<Value>(&text)
                    .map_err(|e| format!("fixtures/load.json: {e}"))?;
                Some(text)
            }
            _ => None,
        },
    )
}

/// The answers to calls in a preview or a test: `fixtures/calls.json`, an
/// object of each method's result by its name. None without the file.
fn call_fixtures(dir: &Path) -> Result<serde_json::Map<String, Value>, String> {
    let file = dir.join("fixtures").join("calls.json");
    match std::fs::read_to_string(&file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(serde_json::Map::new()),
        Err(e) => Err(format!("fixtures/calls.json: {e}")),
        Ok(text) => match serde_json::from_str(&text) {
            Ok(Value::Object(m)) => Ok(m),
            Ok(_) => Err("fixtures/calls.json: not an object of results by method".into()),
            Err(e) => Err(format!("fixtures/calls.json: {e}")),
        },
    }
}

/// A call's answer with no daemon: refused outside the capabilities, else
/// its method's result in `calls`, else refused as having none.
fn fixture_answer(
    calls: &serde_json::Map<String, Value>,
    methods: &[String],
    method: &str,
) -> Result<Value, CallError> {
    allowed(methods, method)?;
    calls.get(method).cloned().ok_or_else(|| CallError {
        code: api::code::UNAVAILABLE,
        message: format!("no daemon, and fixtures/calls.json has no result for `{method}`"),
    })
}

/// The process or script app at `path` as it first looks, with no daemon:
/// its first view, within five seconds. A script app draws its fixture
/// (`fixtures/load.json`) as its data, when it has one. Calls are answered
/// from `fixtures/calls.json`.
pub async fn preview_process(path: &Path, engine: Option<Engine>) -> Result<Frame, String> {
    preview_process_view(path, engine, None).await
}

/// [`preview_process`] for the named view `view` (`None` or `main`: the
/// main view).
pub async fn preview_process_view(
    path: &Path,
    engine: Option<Engine>,
    view: Option<&str>,
) -> Result<Frame, String> {
    let wanted = view.filter(|v| *v != app_protocol::MAIN_VIEW);
    let (manifest, _) = crate::run::load_with_text(&path.display().to_string())?;
    let dir = path
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let fixture = load_fixture(&dir, &manifest)?;
    let calls = call_fixtures(&dir)?;
    let methods = manifest.methods();
    let net = NetGrant::declared(&methods);
    let mut r = start(&dir, &manifest, false, engine.as_ref(), fixture, &net)?;
    let mut view = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let result = loop {
        match tokio::time::timeout_at(deadline, r.out.recv()).await {
            Err(_) => {
                break Err(match wanted {
                    None => "the app drew no view within 5 s".to_owned(),
                    Some(w) => format!("the app drew no view `{w}` within 5 s"),
                });
            }
            Ok(Some(Out::Line(line))) => match take_line(&line, &mut r, &mut view) {
                Said::Drawn if wanted.is_none() => {
                    break Ok(view.take().unwrap_or_else(|| waiting(&manifest, "")));
                }
                Said::Other(n) if wanted == Some(n.as_str()) => {
                    break Ok(r.views.remove(&n).unwrap_or_else(|| waiting(&manifest, "")));
                }
                Said::Drawn | Said::Other(_) => {}
                Said::Broken(why) => break Err(why),
                Said::Call(id, method, _) => {
                    let (result, error) = match fixture_answer(&calls, &methods, &method) {
                        Ok(v) => (Some(v), None),
                        Err(e) => (None, Some(e)),
                    };
                    r.send(&HostMessage::Result { id, result, error });
                }
                Said::Nothing => {}
            },
            Ok(Some(Out::Failed(why))) => break Err(why),
            Ok(_) => {
                let _ = tokio::time::timeout(GRACE, &mut r.said).await;
                break Err(match r.last_said() {
                    Some(s) => format!("the app ended before drawing a view: {s}"),
                    None => "the app ended before drawing a view".to_owned(),
                });
            }
        }
    };
    r.stop().await;
    // Its images, from the package; its panes wait for a daemon.
    let embeds = crate::embeds::Embeds {
        dir: Some(dir),
        ..crate::embeds::Embeds::default()
    };
    result.map(|mut f| {
        embeds.mark(&mut f);
        f
    })
}

/// Where a replayed app is after an event.
enum Settled {
    Ready,
    Quit,
}

/// Wait until the app has done everything `r` sent it: until each resync
/// asked for (`expect`) has its whole tree back, answering calls from
/// `calls` and asking for one more resync after each answer. Messages
/// are taken in order, so the tree that answers the last resync is the
/// one after the event and everything its calls led to. Before the first
/// view (`view` none), it waits for that and then asks.
async fn settle(
    r: &mut Running,
    view: &mut Option<Frame>,
    calls: &serde_json::Map<String, Value>,
    methods: &[String],
    mut expect: usize,
) -> Result<Settled, String> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let mut synced = view.is_some();
    loop {
        if !synced && view.is_some() {
            r.send(&HostMessage::Resync {
                reason: "a test takes the whole tree".into(),
                view: None,
            });
            expect += 1;
            synced = true;
        }
        if synced && expect == 0 {
            return Ok(Settled::Ready);
        }
        match tokio::time::timeout_at(deadline, r.out.recv()).await {
            Err(_) if view.is_none() => return Err("the app drew no view within 5 s".into()),
            Err(_) => {
                return Err("the app did not send its whole tree after a resync within 5 s".into());
            }
            Ok(Some(Out::Line(line))) => {
                let whole = serde_json::from_str::<Value>(&line)
                    .is_ok_and(|v| v["type"] == Value::String("view".into()));
                let was_synced = synced;
                match take_line(&line, r, view) {
                    Said::Drawn if whole && was_synced => expect = expect.saturating_sub(1),
                    Said::Drawn | Said::Other(_) | Said::Nothing => {}
                    Said::Call(id, method, _) => {
                        let (result, error) = match fixture_answer(calls, methods, &method) {
                            Ok(v) => (Some(v), None),
                            Err(e) => (None, Some(e)),
                        };
                        r.send(&HostMessage::Result { id, result, error });
                        if synced {
                            r.send(&HostMessage::Resync {
                                reason: "a test takes the whole tree".into(),
                                view: None,
                            });
                            expect += 1;
                        }
                    }
                    Said::Broken(why) => return Err(why),
                }
            }
            Ok(Some(Out::Quit)) => return Ok(Settled::Quit),
            Ok(Some(Out::Failed(why))) => return Err(format!("the app stopped: {why}")),
            Ok(Some(Out::TooLong)) => return Err(format!("a message over {MAX_LINE} bytes")),
            Ok(Some(Out::End) | None) => {
                r.to_app = None;
                if let Some(child) = r.child.as_mut()
                    && let Ok(Ok(s)) = tokio::time::timeout(GRACE, child.wait()).await
                    && s.success()
                {
                    return Ok(Settled::Quit);
                }
                let _ = tokio::time::timeout(GRACE, &mut r.said).await;
                return Err(match r.last_said() {
                    Some(s) => format!("the app ended: {s}"),
                    None => "the app ended".to_owned(),
                });
            }
        }
    }
}

/// Replay `events` against the process or script app at `path`, with its
/// fixtures and no daemon, as [`preview_process`] runs it: `each` gets its
/// first whole view and then the view after every event, once the app
/// has handled it and every call it led to (answered from
/// `fixtures/calls.json`). Timers are not waited for. An event after the
/// app quit, and an app that fails, are errors.
pub async fn replay_process(
    path: &Path,
    engine: Option<Engine>,
    events: Vec<Event>,
    each: &mut dyn FnMut(&Frame) -> Result<(), String>,
) -> Result<(), String> {
    let (manifest, _) = crate::run::load_with_text(&path.display().to_string())?;
    let dir = path
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let fixture = load_fixture(&dir, &manifest)?;
    let calls = call_fixtures(&dir)?;
    let methods = manifest.methods();
    let net = NetGrant::declared(&methods);
    let mut r = start(&dir, &manifest, false, engine.as_ref(), fixture, &net)?;
    let mut view = None;
    let result = async {
        let mut quit = matches!(
            settle(&mut r, &mut view, &calls, &methods, 0).await?,
            Settled::Quit
        );
        let shown = |v: &Option<Frame>| v.clone().unwrap_or_else(|| waiting(&manifest, ""));
        each(&shown(&view))?;
        for (n, event) in events.into_iter().enumerate() {
            if quit {
                return Err(format!("event {}: the app had quit", n + 1));
            }
            r.send(&HostMessage::Event { event, view: None });
            r.send(&HostMessage::Resync {
                reason: "a test takes the whole tree".into(),
                view: None,
            });
            quit = matches!(
                settle(&mut r, &mut view, &calls, &methods, 1)
                    .await
                    .map_err(|e| format!("event {}: {e}", n + 1))?,
                Settled::Quit
            );
            each(&shown(&view))?;
        }
        Ok(())
    }
    .await;
    r.stop().await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_outside_the_capabilities_are_refused() {
        let caps = vec!["tmux.topology".to_owned(), "jobs.*".to_owned()];
        assert!(allowed(&caps, "tmux.topology").is_ok());
        assert!(allowed(&caps, "jobs.start").is_ok());
        let e = allowed(&caps, "actions.submit").expect_err("refused");
        assert_eq!(e.code, api::code::FORBIDDEN);
        assert!(allowed(&caps, "jobsx.start").is_err());
        // The host's own methods, even when listed.
        let all = vec!["apps.*".to_owned()];
        assert!(allowed(&all, "apps.publish_tree").is_err());
        assert!(allowed(&all, "apps.view").is_ok());
    }

    /// A package of a shell script that speaks the protocol, in a fresh
    /// directory.
    fn package(name: &str, script: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("drm-proc-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(dir.join("app.sh"), script).expect("script");
        std::fs::write(
            dir.join("app.toml"),
            r#"
schema_version = 2
id = "test.crash"
version = "0.1.0"
title = "Crash"
capabilities = ["process"]

[process]
command = ["/bin/sh", "app.sh"]
"#,
        )
        .expect("manifest");
        dir.join("app.toml")
    }

    #[test]
    fn a_preview_follows_the_files_it_runs_and_not_the_editors() {
        let dir = std::env::temp_dir().join(format!("drm-stamp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for f in [
            "app.toml",
            "app.ts",
            "build/app.js",
            "fixtures/load.json",
            "fixtures/expect/000.txt",
            "types/dreamer.d.ts",
            ".swp",
        ] {
            let p = dir.join(f);
            std::fs::create_dir_all(p.parent().expect("parent")).expect("dir");
            std::fs::write(&p, "x").expect("write");
        }
        let stamp = package_stamp(&dir, Some(Path::new("app.ts")));
        let names: Vec<String> = stamp
            .iter()
            .map(|(p, ..)| p.display().to_string())
            .collect();
        assert_eq!(
            names,
            ["app.toml", "build/app.js", "fixtures/load.json"],
            "{names:?}"
        );
        // A save that changes the size changes the stamp.
        std::fs::write(dir.join("fixtures/load.json"), "xy").expect("save");
        assert_ne!(package_stamp(&dir, Some(Path::new("app.ts"))), stamp);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// No daemon: the host runs the program anyway, unconnected.
    fn nowhere() -> Endpoint {
        Endpoint {
            socket: std::env::temp_dir().join("drm-proc-no-daemon.sock"),
            role: "test",
            ticket: false,
            narrow: false,
        }
    }

    #[tokio::test]
    async fn a_failed_app_leaves_its_last_view_marked_stale() {
        let path = package(
            "crash",
            r#"read hello
echo '{"type":"hello","protocol":1}'
echo '{"type":"view","tree":{"title":"Crash","status":"ok","root":{"key":"m","type":"text","text":"before"}}}'
read event
echo "boom after $event" >&2
exit 3
"#,
        );
        let (tx, mut inputs) = mpsc::unbounded_channel();
        let frames = std::rc::Rc::new(std::cell::RefCell::new(Vec::<Frame>::new()));
        let seen = frames.clone();
        let mut publish = move |f: &Frame, _: &crate::embeds::Embeds| {
            seen.borrow_mut().push(f.clone());
            Ok(())
        };
        async fn until(
            frames: &std::cell::RefCell<Vec<Frame>>,
            what: &str,
            ok: impl Fn(&Frame) -> bool,
        ) -> Frame {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            loop {
                if let Some(f) = frames.borrow().last().filter(|f| ok(f)) {
                    return f.clone();
                }
                assert!(std::time::Instant::now() < deadline, "never {what}");
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
        let drive = async {
            until(&frames, "drew", |f| {
                f.root.kind
                    == Kind::Text {
                        text: "before".into(),
                    }
            })
            .await;
            tx.send(Input::Key("a".into())).expect("send");
            let f = until(&frames, "went stale", |f| f.status.starts_with("stale: ")).await;
            // The last view, marked stale with the exit and what it said.
            assert_eq!(
                f.root.kind,
                Kind::Text {
                    text: "before".into()
                }
            );
            assert!(
                f.status
                    .contains("the app exited with status 3: boom after")
                    && f.status
                        .contains(r#"{"type":"event","event":{"kind":"key","key":"a"}}"#),
                "{}",
                f.status
            );
            tx.send(Input::Key("q".into())).expect("send");
        };
        let (ran, ()) = tokio::join!(
            run_process(
                path.clone(),
                nowhere(),
                None,
                None,
                &mut inputs,
                &mut publish
            ),
            drive
        );
        ran.expect("quit");
        let _ = std::fs::remove_dir_all(path.parent().expect("dir"));
    }

    #[test]
    fn a_program_gets_a_base_and_what_it_named_and_nothing_else_of_its_hosts() {
        // Under `cargo test` the host's environment holds cargo's own
        // variables: none of them is the program's.
        assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some());
        let none = std::collections::BTreeMap::new();
        let env = env_from(&[], &none);
        let has = |env: &[(String, String)], k: &str| env.iter().any(|(n, _)| n == k);
        assert!(has(&env, "PATH"));
        assert!(!env.iter().any(|(k, _)| k.starts_with("CARGO")), "{env:?}");
        assert!(!has(&env, "DREAMER_LAUNCH_TICKET"));

        // A named one comes from the shell as it is now; one the shell
        // lacks, from the host; one neither has is not set.
        let mut now = std::collections::BTreeMap::new();
        now.insert("API_KEY".to_owned(), "from-the-shell".to_owned());
        let asked = [
            "API_KEY".to_owned(),
            "CARGO_MANIFEST_DIR".to_owned(),
            "DREAMER_NO_SUCH_VARIABLE".to_owned(),
        ];
        let env = env_from(&asked, &now);
        let value = |k: &str| env.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        assert_eq!(value("API_KEY"), Some("from-the-shell"));
        assert!(value("CARGO_MANIFEST_DIR").is_some());
        assert_eq!(value("DREAMER_NO_SUCH_VARIABLE"), None);
    }

    #[test]
    fn an_apps_settings_folder_is_named_by_its_id_under_the_configuration() {
        let dir = settings_dir("me.fx").expect("a folder");
        assert!(dir.ends_with("app-settings/me.fx"), "{}", dir.display());
        // An id that would leave the folder names none.
        for bad in ["", "../x", ".hidden", "a/b"] {
            assert_eq!(settings_dir(bad), None, "{bad}");
        }
    }
}
