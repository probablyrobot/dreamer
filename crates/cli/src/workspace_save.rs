//! `dream workspace save` and `restore`: the running sessions written as
//! workspace files, and brought up again from them.
//!
//! A saved file is an ordinary workspace file (`dream workspace up` reads
//! it): each window's splits with their shares, and every pane's folder,
//! title and the program in its foreground. It is read from tmux as it is
//! now; nothing in tmux is changed.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use domain::{LayoutNode, SplitDirection, WindowLayout};
use serde_norway::{Mapping, Value};
use tmux_backend::Socket;

/// The first line of a file `save` wrote: only such a file is replaced by
/// another save, or brought up by a `restore` that names nothing.
const MARK: &str = "# Saved by `dream workspace save`.";

/// One window of a session, as tmux lists it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Win {
    pub id: u32,
    pub index: u32,
    pub active: bool,
    /// tmux names it after its program (`automatic-rename`): the name is
    /// not somebody's, and is not saved.
    pub auto: bool,
    pub layout: String,
    pub name: String,
}

/// One pane, as tmux lists it.
#[derive(Debug, Clone, Default)]
pub(crate) struct PaneRow {
    pub pid: u32,
    pub active: bool,
    pub dead: bool,
    pub cwd: String,
    pub title: String,
    /// What the pane was started with; empty for the default shell.
    pub start: String,
    /// A pinned pane, a view pane or a drawer: Dreamer's, put back by the
    /// daemon, never by a workspace file.
    pub ours: bool,
    /// `web:<URL>` for a web pane.
    pub surface: String,
}

/// What is running, by process: its terminal's foreground group and its
/// command line.
pub(crate) type Procs = HashMap<u32, (u32, String)>;

/// The apps the daemon runs: a pane app by pane, a window app by window.
#[derive(Debug, Default)]
pub(crate) struct Apps {
    pub panes: HashMap<u32, String>,
    pub windows: HashMap<u32, String>,
}

pub(crate) struct Opts<'a> {
    /// Save the program in each pane's foreground.
    pub commands: bool,
    pub home: &'a str,
    /// This machine's name: tmux's title for a pane nobody titled.
    pub host: &'a str,
}

/// What `compose` wrote: the file's text, how much it holds, and what it
/// could not hold.
#[derive(Debug)]
pub(crate) struct Saved {
    pub text: String,
    pub windows: usize,
    pub panes: usize,
    pub notes: Vec<String>,
}

fn key(m: &mut Mapping, k: &str, v: impl Into<Value>) {
    m.insert(Value::String(k.to_owned()), v.into());
}

/// `path` with the home folder written `~`.
fn tilde(path: &str, home: &str) -> String {
    if home.is_empty() || home == "/" {
        return path.to_owned();
    }
    match path.strip_prefix(home) {
        Some("") => "~".to_owned(),
        Some(rest) if rest.starts_with('/') => format!("~{rest}"),
        _ => path.to_owned(),
    }
}

struct Composer<'a> {
    panes: &'a HashMap<u32, PaneRow>,
    procs: &'a Procs,
    apps: &'a Apps,
    opts: &'a Opts<'a>,
    notes: Vec<String>,
    count: usize,
}

impl Composer<'_> {
    /// One pane as a workspace pane; `None` for one that is Dreamer's.
    fn pane(&mut self, id: u32) -> Option<Mapping> {
        let p = self.panes.get(&id)?;
        if p.ours {
            return None;
        }
        let mut m = Mapping::new();
        if let Some(app) = self.apps.panes.get(&id) {
            key(&mut m, "app", app.as_str());
            self.count += 1;
            return Some(m);
        }
        let short = self.opts.host.split('.').next().unwrap_or_default();
        if let Some(url) = p.surface.strip_prefix("web:") {
            key(&mut m, "web", url);
            self.count += 1;
            return Some(m);
        }
        if !p.title.is_empty() && p.title != self.opts.host && p.title != short {
            key(&mut m, "title", p.title.as_str());
        }
        if !p.cwd.is_empty() {
            key(&mut m, "cwd", tilde(&p.cwd, self.opts.home));
        }
        if self.opts.commands && !p.dead {
            let front = self.procs.get(&p.pid).map(|(group, _)| *group);
            let running = front
                .filter(|g| *g != p.pid)
                .and_then(|g| self.procs.get(&g))
                .map(|(_, line)| line.trim())
                .filter(|line| !line.is_empty() && !line.contains('\n'));
            match running {
                // A shell with a program in front: typed again.
                Some(line) => key(&mut m, "run", line),
                // The pane's own program, not a shell somebody types in.
                None if !p.start.trim().is_empty() => key(&mut m, "shell", p.start.trim()),
                None => {}
            }
        }
        if p.active {
            key(&mut m, "focus", true);
        }
        self.count += 1;
        Some(m)
    }

    /// A layout cell as a workspace node with its extent along `along`
    /// (the direction of the split it sits in).
    fn node(&mut self, n: &LayoutNode, along: SplitDirection) -> Option<(Mapping, u32)> {
        let extent = |n: &LayoutNode| match along {
            SplitDirection::Horizontal => u32::from(n.rect().cols),
            SplitDirection::Vertical => u32::from(n.rect().rows),
        };
        match n {
            LayoutNode::Pane { pane, .. } => Some((self.pane(pane.0)?, extent(n))),
            LayoutNode::Split {
                direction,
                children,
                ..
            } => {
                let mut kept: Vec<(Mapping, u32)> = children
                    .iter()
                    .filter_map(|c| self.node(c, *direction))
                    .collect();
                match kept.len() {
                    0 => return None,
                    // What is left of a split with Dreamer's panes gone
                    // takes the split's place.
                    1 => return kept.pop().map(|(m, _)| (m, extent(n))),
                    _ => {}
                }
                let shares = shares(&kept.iter().map(|(_, len)| *len).collect::<Vec<_>>());
                let mut m = Mapping::new();
                key(
                    &mut m,
                    "split",
                    match direction {
                        SplitDirection::Horizontal => "horizontal",
                        SplitDirection::Vertical => "vertical",
                    },
                );
                let panes: Vec<Value> = kept
                    .into_iter()
                    .zip(shares)
                    .map(|((mut child, _), share)| {
                        if let Some(s) = share {
                            key(&mut child, "size", format!("{s}%"));
                        }
                        Value::Mapping(child)
                    })
                    .collect();
                key(&mut m, "panes", Value::Sequence(panes));
                Some((m, extent(n)))
            }
        }
    }

    fn window(&mut self, w: &Win) -> Option<Mapping> {
        let mut m = Mapping::new();
        if let Some(app) = self.apps.windows.get(&w.id) {
            key(&mut m, "app", app.as_str());
            if !w.auto && !w.name.is_empty() {
                key(&mut m, "name", w.name.as_str());
            }
            if w.active {
                key(&mut m, "focus", true);
            }
            return Some(m);
        }
        if !w.auto && !w.name.is_empty() {
            key(&mut m, "name", w.name.as_str());
        }
        if w.active {
            key(&mut m, "focus", true);
        }
        match tmux_backend::layout::parse_layout(&w.layout) {
            WindowLayout::Tiled(root) => {
                let (mut node, _) = self.node(&root, SplitDirection::Horizontal)?;
                if node.contains_key("split") {
                    key(&mut m, "layout", Value::Mapping(node));
                } else {
                    // One pane: nothing to choose in its window.
                    node.remove("focus");
                    key(&mut m, "panes", Value::Sequence(vec![Value::Mapping(node)]));
                }
            }
            WindowLayout::Unsupported { reason, .. } => {
                // Its panes, in order, in a grid.
                let mut ids: Vec<u32> = root_panes(&w.layout);
                ids.dedup();
                let panes: Vec<Value> = ids
                    .into_iter()
                    .filter_map(|id| self.pane(id).map(Value::Mapping))
                    .collect();
                if panes.is_empty() {
                    return None;
                }
                self.notes.push(format!(
                    "window {}: its layout is saved as a grid ({reason})",
                    w.index
                ));
                let many = panes.len() > 1;
                key(&mut m, "panes", Value::Sequence(panes));
                if many {
                    key(&mut m, "arrange", "tiled");
                }
            }
        }
        Some(m)
    }
}

/// The pane ids a layout names, when it cannot be read as a tree: every
/// `,N` that ends a cell in the old encoding.
fn root_panes(layout: &str) -> Vec<u32> {
    let mut out = Vec::new();
    let bytes = layout.as_bytes();
    for (i, _) in layout.match_indices(',') {
        let digits: String = layout[i + 1..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        let end = i + 1 + digits.len();
        let closes = matches!(bytes.get(end), None | Some(b',' | b'}' | b']'));
        // A cell is `WxH,X,Y,ID`: the id is the third number after the
        // size.
        let before = &layout[..i];
        let cell = before
            .rsplit(['{', '[', '}', ']'])
            .next()
            .unwrap_or_default();
        let fields = cell.rsplit(',').take_while(|f| !f.contains('x')).count();
        if closes
            && fields == 2
            && let Ok(id) = digits.parse()
        {
            out.push(id);
        }
    }
    out
}

/// Each child's share of its split, in percent, from its length in cells:
/// every child but the last has one, and the last takes what is left.
fn shares(lens: &[u32]) -> Vec<Option<u32>> {
    let total: u32 = lens.iter().sum::<u32>().max(1);
    let n = lens.len();
    let mut out: Vec<u32> = lens[..n.saturating_sub(1)]
        .iter()
        .map(|l| ((l * 100 + total / 2) / total).clamp(1, 98))
        .collect();
    // The last child keeps at least one percent.
    while out.iter().sum::<u32>() > 99 {
        match out.iter_mut().max() {
            Some(most) if *most > 1 => *most -= 1,
            _ => break,
        }
    }
    let mut out: Vec<Option<u32>> = out.into_iter().map(Some).collect();
    out.push(None);
    out
}

/// The workspace file of one session: `windows` in tmux's order.
pub(crate) fn compose(
    session: &str,
    windows: &[Win],
    panes: &HashMap<u32, PaneRow>,
    procs: &Procs,
    apps: &Apps,
    opts: &Opts,
) -> Result<Saved, String> {
    let mut c = Composer {
        panes,
        procs,
        apps,
        opts,
        notes: Vec::new(),
        count: 0,
    };
    let mut list: Vec<Value> = windows
        .iter()
        .filter_map(|w| c.window(w).map(Value::Mapping))
        .collect();
    if list.is_empty() {
        return Err(format!("session `{session}` has nothing to save"));
    }
    // One window at most is the one shown.
    let mut shown = false;
    for w in &mut list {
        if let Value::Mapping(m) = w
            && m.contains_key("focus")
            && std::mem::replace(&mut shown, true)
        {
            m.remove("focus");
        }
    }
    let mut file = Mapping::new();
    key(&mut file, "version", 1u64);
    key(&mut file, "name", session);
    let count = list.len();
    key(&mut file, "windows", Value::Sequence(list));
    let body = serde_norway::to_string(&Value::Mapping(file)).map_err(|e| e.to_string())?;
    let text = format!(
        "{MARK} Saving again replaces this file;\n# remove these two lines to keep your changes.\n{body}"
    );
    // What is written is what `up` reads.
    workspace_config::parse(&text, None).map_err(|e| format!("session `{session}`: {e}"))?;
    Ok(Saved {
        text,
        windows: count,
        panes: c.count,
        notes: c.notes,
    })
}

/// The file name for a session's workspace.
fn file_name(session: &str) -> String {
    let name: String = session
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let name = name.trim_start_matches('.');
    if name.is_empty() {
        "session".to_owned()
    } else {
        name.to_owned()
    }
}

/// A file `save` wrote.
fn is_saved(path: &Path) -> bool {
    std::fs::read_to_string(path).is_ok_and(|t| t.starts_with(MARK))
}

/// The tmux server a command is about, as `dream workspace up` chooses it.
struct Server {
    tmux: PathBuf,
    socket: Socket,
    /// What starts a daemon on it, when `-L` named it.
    daemon: crate::daemon::DaemonArgs,
    /// `-L NAME --tmux PATH`, as given, to pass on.
    given: Vec<String>,
}

impl Server {
    fn command(&self) -> std::process::Command {
        let mut c = std::process::Command::new(&self.tmux);
        match &self.socket {
            Socket::Default => {}
            Socket::Name(n) => {
                c.args(["-L", n]);
            }
            Socket::Path(p) => {
                c.arg("-S").arg(p);
            }
        }
        c.stdin(std::process::Stdio::null());
        c
    }

    /// The lines one tmux command prints; `None` when no server runs.
    fn lines(&self, args: &[&str]) -> Option<Vec<String>> {
        let out = self
            .command()
            .args(args)
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        out.status.success().then(|| {
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(str::to_owned)
                .collect()
        })
    }
}

/// Take `-L NAME` and `--tmux PATH` out of `args`; the rest is returned.
fn server(args: &[&str]) -> Result<(Server, Vec<String>), String> {
    let mut socket = None;
    let mut tmux: PathBuf = std::env::var_os("DREAMER_TMUX")
        .map(PathBuf::from)
        .unwrap_or_else(|| "tmux".into());
    let mut given = Vec::new();
    let mut rest = Vec::new();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match *arg {
            "-L" => {
                let name = it.next().ok_or("-L needs a name")?;
                given.extend(["-L".to_owned(), (*name).to_owned()]);
                socket = Some(Socket::Name((*name).to_owned()));
            }
            "--tmux" => {
                let path = it.next().ok_or("--tmux needs a path")?;
                given.extend(["--tmux".to_owned(), (*path).to_owned()]);
                tmux = path.into();
            }
            other => rest.push(other.to_owned()),
        }
    }
    let settings = match socket {
        Some(_) => workspace_config::TmuxSettings::default(),
        None => workspace_config::load_settings()
            .map(|s| s.tmux)
            .unwrap_or_default(),
    };
    let daemon = crate::daemon::DaemonArgs {
        start: match &socket {
            Some(Socket::Name(n)) => vec![
                "--tmux-socket".to_owned(),
                n.clone(),
                "--tmux".to_owned(),
                tmux.display().to_string(),
            ],
            _ => Vec::new(),
        },
    };
    let chosen = tmux_backend::choose(socket, &settings);
    if let Some(why) = tmux_backend::choice::forbidden(&chosen.socket) {
        return Err(why.into());
    }
    Ok((
        Server {
            tmux,
            socket: chosen.socket.clone(),
            daemon,
            given,
        },
        rest,
    ))
}

/// `$N name` rows as `(id, name)`.
fn sessions(server: &Server) -> Result<Vec<(String, String)>, String> {
    let rows = server
        .lines(&["list-sessions", "-F", "#{session_id} #{session_name}"])
        .ok_or("no tmux server with sessions to read")?;
    Ok(rows
        .iter()
        .filter_map(|r| r.split_once(' '))
        .map(|(id, name)| (id.to_owned(), name.to_owned()))
        .collect())
}

fn num(text: &str) -> u32 {
    text.trim_start_matches(['%', '@', '$'])
        .parse()
        .unwrap_or(0)
}

/// One free-text value per pane: `%N value` rows of `format`.
fn per_pane(server: &Server, format: &str) -> HashMap<u32, String> {
    server
        .lines(&["list-panes", "-a", "-F", &format!("#{{pane_id}} {format}")])
        .unwrap_or_default()
        .iter()
        .filter_map(|r| r.split_once(' ').or(Some((r.as_str(), ""))))
        .map(|(id, v)| (num(id), v.to_owned()))
        .collect()
}

/// Every pane of the server, and the windows of each session by its id.
fn read(server: &Server) -> (HashMap<u32, PaneRow>, BTreeMap<String, Vec<Win>>) {
    let mut panes: HashMap<u32, PaneRow> = HashMap::new();
    let flags = format!(
        "#{{pane_pid}} #{{pane_active}} #{{pane_dead}} #{{?{},1,0}}#{{?{},1,0}}#{{?{},1,0}}",
        tmux_backend::ops::PIN,
        tmux_backend::ops::VIEW,
        tmux_backend::ops::DRAWER_FOR,
    );
    for (id, row) in per_pane(server, &flags) {
        let f: Vec<&str> = row.split(' ').collect();
        if let [pid, active, dead, ours] = f[..] {
            panes.insert(
                id,
                PaneRow {
                    pid: num(pid),
                    active: active == "1",
                    dead: dead == "1",
                    ours: ours.contains('1'),
                    ..PaneRow::default()
                },
            );
        }
    }
    let mut fill = |format: &str, set: fn(&mut PaneRow, String)| {
        for (id, v) in per_pane(server, format) {
            if let Some(p) = panes.get_mut(&id) {
                set(p, v);
            }
        }
    };
    fill("#{pane_current_path}", |p, v| p.cwd = v);
    fill("#{pane_title}", |p, v| p.title = v);
    fill("#{pane_start_command}", |p, v| p.start = v);
    fill(&format!("#{{{}}}", tmux_backend::ops::SURFACE), |p, v| {
        p.surface = v
    });

    let mut windows: BTreeMap<String, Vec<Win>> = BTreeMap::new();
    let rows = server
        .lines(&[
            "list-windows",
            "-a",
            "-F",
            "#{session_id} #{window_id} #{window_index} #{window_active} #{automatic-rename} #{window_layout} #{window_name}",
        ])
        .unwrap_or_default();
    for row in rows {
        let mut f = row.splitn(7, ' ');
        let (Some(session), Some(id), Some(index), Some(active), Some(auto), Some(layout)) =
            (f.next(), f.next(), f.next(), f.next(), f.next(), f.next())
        else {
            continue;
        };
        windows.entry(session.to_owned()).or_default().push(Win {
            id: num(id),
            index: num(index),
            active: active == "1",
            auto: matches!(auto, "on" | "1"),
            layout: layout.to_owned(),
            name: f.next().unwrap_or_default().to_owned(),
        });
    }
    for list in windows.values_mut() {
        list.sort_by_key(|w| w.index);
    }
    (panes, windows)
}

/// Every process with its terminal's foreground group and command line.
fn processes() -> Procs {
    let out = std::process::Command::new("ps")
        .args(["-axww", "-o", "pid=,tpgid=,args="])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output();
    let Ok(out) = out else {
        return Procs::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let l = l.trim_start();
            let (pid, rest) = l.split_once(char::is_whitespace)?;
            let rest = rest.trim_start();
            let (group, line) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            Some((
                pid.parse().ok()?,
                (group.parse().ok()?, line.trim().to_owned()),
            ))
        })
        .collect()
}

/// The apps a running daemon has on this server; none when no daemon
/// runs, or it drives another server.
async fn apps(server: &Server) -> Apps {
    let mut apps = Apps::default();
    let Some(c) = crate::remote::running(&server.daemon).await else {
        return apps;
    };
    if let Ok(api::Response::TmuxTopology(t)) = c
        .call(api::Request::TmuxTopology(api::TopologyParams::default()))
        .await
    {
        for p in &t.panes {
            if let Some(a) = &p.app
                && !a.view_pane
            {
                apps.panes.insert(p.id, a.app_id.clone());
            }
        }
    }
    if let Ok(api::Response::AppsInstances(all)) =
        c.call(api::Request::AppsInstances(api::Empty {})).await
    {
        for i in &all.instances {
            if let Some(w) = i.window {
                apps.windows.insert(w, i.app_id.clone());
            }
        }
    }
    apps
}

const SAVE_USAGE: &str = "usage: dream workspace save [SESSION]... [--no-commands] [--print] [--force] [-L socket] [--tmux PATH]";

/// `dream workspace save`: every session (or the ones named) written as a
/// workspace file in the configuration directory.
pub fn save(args: &[&str]) -> Result<(), String> {
    let (server, rest) = server(args)?;
    let (mut commands, mut print, mut force) = (true, false, false);
    let mut wanted: Vec<String> = Vec::new();
    for a in rest {
        match a.as_str() {
            "--no-commands" => commands = false,
            "--print" => print = true,
            "--force" => force = true,
            o if o.starts_with('-') => return Err(format!("unknown option `{o}`\n{SAVE_USAGE}")),
            _ => wanted.push(a),
        }
    }
    let all = sessions(&server)?;
    for w in &wanted {
        if !all.iter().any(|(_, name)| name == w) {
            return Err(format!("no session `{w}`"));
        }
    }
    let (panes, windows) = read(&server);
    let procs = if commands { processes() } else { Procs::new() };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let apps = runtime.block_on(apps(&server));
    let home = std::env::var("HOME").unwrap_or_default();
    let host = platform::host_name();
    let opts = Opts {
        commands,
        home: &home,
        host: &host,
    };
    let dir =
        workspace_config::workspace_dir().ok_or("cannot determine the configuration directory")?;
    let mut saved = 0;
    for (id, name) in &all {
        // Hidden drawers are Dreamer's, not a session of anybody's.
        if name == tmux_backend::ops::DRAWER_HOLDING {
            continue;
        }
        if !wanted.is_empty() && !wanted.contains(name) {
            continue;
        }
        let empty = Vec::new();
        let out = compose(
            name,
            windows.get(id).unwrap_or(&empty),
            &panes,
            &procs,
            &apps,
            &opts,
        )?;
        if print {
            print!("{}", out.text);
        } else {
            let path = dir.join(format!("{}.yaml", file_name(name)));
            if path.exists() && !force && !is_saved(&path) {
                return Err(format!(
                    "{} is a workspace you wrote; `--force` replaces it",
                    path.display()
                ));
            }
            std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            std::fs::write(&path, &out.text).map_err(|e| format!("{}: {e}", path.display()))?;
            println!(
                "saved session `{name}`: {} window(s), {} pane(s), in {}",
                out.windows,
                out.panes,
                path.display()
            );
        }
        for n in &out.notes {
            eprintln!("  {n}");
        }
        saved += 1;
    }
    if saved == 0 {
        return Err("no session to save".into());
    }
    Ok(())
}

const RESTORE_USAGE: &str = "usage: dream workspace restore [NAME]... [-L socket] [--tmux PATH]";

/// `dream workspace restore`: every saved workspace (or the ones named)
/// whose session is not running is brought up.
pub fn restore(args: &[&str]) -> Result<(), String> {
    let (server, rest) = server(args)?;
    if let Some(o) = rest.iter().find(|a| a.starts_with('-')) {
        return Err(format!("unknown option `{o}`\n{RESTORE_USAGE}"));
    }
    let files: Vec<PathBuf> = if rest.is_empty() {
        let dir = workspace_config::workspace_dir()
            .ok_or("cannot determine the configuration directory")?;
        let mut found: Vec<PathBuf> = std::fs::read_dir(&dir)
            .map_err(|_| format!("nothing saved in {}", dir.display()))?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "yaml" || x == "yml"))
            .filter(|p| is_saved(p))
            .collect();
        found.sort();
        if found.is_empty() {
            return Err(format!(
                "nothing saved in {} (see `dream workspace save`)",
                dir.display()
            ));
        }
        found
    } else {
        rest.iter()
            .map(|name| {
                workspace_config::workspace_path(name)
                    .ok_or_else(|| format!("no workspace `{name}`"))
            })
            .collect::<Result<_, _>>()?
    };
    let given: Vec<&str> = server.given.iter().map(String::as_str).collect();
    let mut failed = Vec::new();
    for file in files {
        let target = file.display().to_string();
        let plan = match workspace_config::load(&file) {
            Ok(p) => p,
            Err(errors) => {
                for e in errors {
                    eprintln!("{e}");
                }
                failed.push(target);
                continue;
            }
        };
        // Asked each time: the one before may have started the server.
        let running = server
            .lines(&["list-sessions", "-F", "#{session_name}"])
            .unwrap_or_default();
        if running.contains(&plan.session) {
            println!("session `{}` is running: left as it is", plan.session);
            continue;
        }
        if let Err(e) = crate::up(&target, &given) {
            eprintln!("{target}: {e}");
            failed.push(target);
        }
    }
    if failed.is_empty() {
        Ok(())
    } else {
        Err(format!("not restored: {}", failed.join(", ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts() -> Opts<'static> {
        Opts {
            commands: true,
            home: "/home/me",
            host: "quark.lan",
        }
    }

    fn pane(pid: u32, cwd: &str) -> PaneRow {
        PaneRow {
            pid,
            cwd: cwd.into(),
            title: "quark.lan".into(),
            ..PaneRow::default()
        }
    }

    /// A layout as tmux writes it, with its checksum.
    fn layout(body: &str) -> String {
        format!("{:04x},{body}", tmux_backend::layout::v1_checksum(body))
    }

    /// Three panes: one on the left, two stacked on the right.
    const BODY: &str = "200x50,0,0{120x50,0,0,1,79x50,121,0[79x30,121,0,2,79x19,121,31,3]}";

    fn window() -> Win {
        Win {
            id: 1,
            index: 0,
            active: true,
            auto: true,
            layout: layout(BODY),
            name: "zsh".into(),
        }
    }

    #[test]
    fn a_session_is_saved_as_the_workspace_that_makes_it_again() {
        let mut panes = HashMap::new();
        panes.insert(1, pane(10, "/home/me/src/app"));
        panes.insert(
            2,
            PaneRow {
                active: true,
                title: "logs".into(),
                ..pane(20, "/var/log")
            },
        );
        panes.insert(3, pane(30, "/home/me"));
        let mut procs = Procs::new();
        // An editor in front of the first shell; the others wait.
        procs.insert(10, (11, "-zsh".into()));
        procs.insert(11, (11, "nvim src/main.rs".into()));
        procs.insert(20, (20, "-zsh".into()));
        procs.insert(30, (30, "-zsh".into()));
        let named = Win {
            id: 2,
            index: 1,
            active: false,
            auto: false,
            layout: layout("200x50,0,0,4"),
            name: "notes: today".into(),
        };
        panes.insert(4, pane(40, "/home/me"));
        let saved = compose(
            "quark",
            &[window(), named],
            &panes,
            &procs,
            &Apps::default(),
            &opts(),
        )
        .expect("composed");
        assert_eq!((saved.windows, saved.panes), (2, 4));
        assert!(saved.text.starts_with(MARK));
        let file = workspace_config::parse(&saved.text, None).expect("a workspace file");
        assert_eq!(file.name.as_deref(), Some("quark"));
        let first = &file.windows[0];
        // tmux's own name for a window is not saved; somebody's is.
        assert_eq!(first.name, None);
        assert!(first.focus);
        assert_eq!(file.windows[1].name.as_deref(), Some("notes: today"));
        let root = first.layout.as_ref().expect("a split");
        assert_eq!(root.split, Some(workspace_config::Direction::Horizontal));
        let kids = root.panes.as_ref().expect("children");
        assert_eq!(
            kids[0].size,
            Some(workspace_config::Size::Text("60%".into()))
        );
        assert_eq!(kids[0].run.as_deref(), Some("nvim src/main.rs"));
        assert_eq!(kids[0].cwd.as_deref(), Some("~/src/app"));
        // The machine's name is tmux's title, not one to keep.
        assert_eq!(kids[0].title, None);
        assert_eq!(kids[1].size, None);
        assert_eq!(kids[1].split, Some(workspace_config::Direction::Vertical));
        let stacked = kids[1].panes.as_ref().expect("stacked");
        assert_eq!(
            stacked[0].size,
            Some(workspace_config::Size::Text("61%".into()))
        );
        assert_eq!(stacked[0].title.as_deref(), Some("logs"));
        assert!(stacked[0].focus);
        assert_eq!(stacked[0].run, None);
        assert_eq!(stacked[1].cwd.as_deref(), Some("~"));
        // A window of one pane keeps its folder.
        let one = file.windows[1].panes.as_ref().expect("one pane");
        assert_eq!(one[0].cwd.as_deref(), Some("~"));
    }

    #[test]
    fn dreamer_s_panes_are_left_out_and_apps_are_named() {
        let mut panes = HashMap::new();
        panes.insert(1, pane(10, "/home/me"));
        panes.insert(
            2,
            PaneRow {
                ours: true,
                ..pane(20, "/home/me")
            },
        );
        panes.insert(
            3,
            PaneRow {
                start: "tail -f /var/log/x".into(),
                ..pane(30, "/")
            },
        );
        let mut apps = Apps::default();
        apps.panes.insert(1, "local.gpu".into());
        apps.windows.insert(7, "local.tune".into());
        let tune = Win {
            id: 7,
            index: 1,
            auto: false,
            name: "tune".into(),
            ..Win::default()
        };
        let mut procs = Procs::new();
        procs.insert(30, (30, "tail -f /var/log/x".into()));
        let saved =
            compose("s", &[window(), tune], &panes, &procs, &apps, &opts()).expect("composed");
        let file = workspace_config::parse(&saved.text, None).expect("a workspace file");
        // The pinned pane is gone, and the pane beside it takes the split.
        let root = file.windows[0].layout.as_ref().expect("a split");
        let kids = root.panes.as_ref().expect("children");
        assert_eq!(kids.len(), 2);
        assert_eq!(kids[0].app.as_deref(), Some("local.gpu"));
        assert_eq!(kids[0].cwd, None);
        // A pane that is its own program, not a shell.
        assert_eq!(kids[1].shell.as_deref(), Some("tail -f /var/log/x"));
        assert_eq!(kids[1].split, None);
        assert_eq!(file.windows[1].app.as_deref(), Some("local.tune"));
        assert_eq!(file.windows[1].name.as_deref(), Some("tune"));

        // Without commands, only places.
        let quiet = Opts {
            commands: false,
            ..opts()
        };
        let saved = compose("s", &[window()], &panes, &procs, &apps, &quiet).expect("composed");
        assert!(!saved.text.contains("tail"), "{}", saved.text);
    }

    #[test]
    fn a_web_pane_is_saved_with_its_address() {
        let mut panes = HashMap::new();
        panes.insert(
            4,
            PaneRow {
                surface: "web:http://localhost:3000/".into(),
                start: "dreamer-placeholder page".into(),
                ..pane(40, "/home/me")
            },
        );
        let w = Win {
            layout: layout("200x50,0,0,4"),
            ..window()
        };
        let saved =
            compose("s", &[w], &panes, &Procs::new(), &Apps::default(), &opts()).expect("composed");
        let file = workspace_config::parse(&saved.text, None).expect("a workspace file");
        let one = &file.windows[0].panes.as_ref().expect("one pane")[0];
        assert_eq!(one.web.as_deref(), Some("http://localhost:3000/"));
        assert_eq!((one.shell.as_deref(), one.cwd.as_deref()), (None, None));
    }

    #[test]
    fn shares_leave_something_for_the_last_child() {
        assert_eq!(shares(&[120, 79]), vec![Some(60), None]);
        assert_eq!(shares(&[1, 1, 1]), vec![Some(33), Some(33), None]);
        let s = shares(&[199, 1]);
        assert!(s[0].is_some_and(|p| p <= 99));
        let s = shares(&[100, 100, 0]);
        assert!(s.iter().flatten().sum::<u32>() <= 99, "{s:?}");
    }

    #[test]
    fn a_home_folder_is_written_as_a_tilde() {
        assert_eq!(tilde("/home/me", "/home/me"), "~");
        assert_eq!(tilde("/home/me/x y", "/home/me"), "~/x y");
        assert_eq!(tilde("/home/meow", "/home/me"), "/home/meow");
        assert_eq!(tilde("/srv", ""), "/srv");
    }
}
