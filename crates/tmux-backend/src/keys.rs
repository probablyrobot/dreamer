//! Key schemes on Dreamer's own tmux server: recording what the server
//! has (key tables, options, hooks, the names in its environment),
//! applying a scheme's configuration, and putting the recorded state back.
//!
//! Everything here runs `tmux` as a short-lived client of one server, with
//! its arguments as an argument vector. What is put back is written as a
//! file of tmux commands and read with `source-file`: tmux prints bindings
//! and option values in the form its own parser reads, and those parts go
//! back as tmux printed them; every other argument goes through
//! [`TmuxCommand`].
//!
//! Only Dreamer's own server is ever a [`Target`]; the daemon decides that
//! (`keys` in the server crate). Options named `@dreamer_…` are Dreamer's
//! own marks on the server and are left out of a record.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::command::TmuxCommand;
use crate::connection::Socket;

pub mod scheme;

/// Between the answers of several commands run as one client.
const MARK: &str = "=== dreamer keys 6c1f09 ===";

/// How long a command that only reads or sets may take.
const QUICK: Duration = Duration::from_secs(20);

/// How long a scheme's own configuration may run.
pub const APPLY: Duration = Duration::from_secs(120);

/// The server option that names the scheme applied to it.
const MARKER: &str = "@dreamer_keys";

/// Dreamer's own options on the server, which no scheme touches and no
/// record holds.
const OWN_OPTIONS: &str = "@dreamer_";

/// One tmux server, by the program and the socket that reach it.
#[derive(Debug, Clone)]
pub struct Target {
    pub program: PathBuf,
    pub socket: Socket,
}

/// Which run of the server a record was made from: a server started later
/// has the same socket and another identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerId {
    pub pid: u32,
    /// `#{start_time}`, seconds.
    pub start: u64,
}

/// A key binding, as `list-keys` prints it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Binding {
    pub table: String,
    /// The key's name (`C-b`, `"`), without tmux's quoting.
    pub key: String,
    pub repeat: bool,
    /// The bound command, as tmux printed it.
    pub command: String,
    /// The note `list-keys -N` shows, when the binding has one.
    pub note: Option<String>,
}

/// Where a set of options is.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Scope {
    Server,
    Sessions,
    Windows,
    /// One session, by id (`$3`).
    Session(String),
}

impl Scope {
    fn flags(&self, cmd: TmuxCommand) -> TmuxCommand {
        match self {
            Scope::Server => cmd.flag("-s"),
            Scope::Sessions => cmd.flag("-g"),
            Scope::Windows => cmd.flag("-g").flag("-w"),
            Scope::Session(id) => cmd.opt("-t", id),
        }
    }

    fn describe(&self) -> String {
        match self {
            Scope::Server => "server".into(),
            Scope::Sessions => "session (global)".into(),
            Scope::Windows => "window (global)".into(),
            Scope::Session(id) => format!("session {id}"),
        }
    }

    fn has_hooks(&self) -> bool {
        !matches!(self, Scope::Server)
    }
}

/// The options and hooks of one scope: each name (with its index, for an
/// array) and its value as tmux printed it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Options {
    pub scope: Scope,
    pub options: BTreeMap<String, String>,
    pub hooks: BTreeMap<String, String>,
}

/// What a server has that a key scheme may change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub server: ServerId,
    pub keys: Vec<Binding>,
    pub options: Vec<Options>,
    /// The names in the server's global environment. Values are not kept:
    /// an environment holds secrets, and a record is written to a file.
    pub environment: Vec<String>,
}

/// One step of applying a scheme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// `set-environment -g NAME VALUE`.
    Environment { name: String, value: String },
    /// `source-file PATH`.
    Source(PathBuf),
    /// Run a tmux plugin's script, as tpm does, with `TMUX` naming this
    /// server so the `tmux` it calls reaches no other, and `env` set over
    /// the daemon's environment.
    Script {
        path: PathBuf,
        env: Vec<(String, OsString)>,
    },
}

impl Target {
    /// `tmux` reaching this server.
    fn command(&self) -> Result<Command, String> {
        if let Some(why) = crate::choice::forbidden(&self.socket) {
            return Err(why.into());
        }
        let mut c = Command::new(&self.program);
        c.args(crate::choice::socket_args(&self.socket));
        // Never the server of a pane this process may itself run in.
        c.env_remove("TMUX").env_remove("TMUX_PANE");
        c.stdin(Stdio::null());
        Ok(c)
    }

    /// Run tmux with `args` and return what it printed.
    fn tmux(&self, args: &[OsString], wait: Duration) -> Result<String, String> {
        let mut c = self.command()?;
        c.args(args.iter().map(argument));
        let out = finish(c, wait).map_err(|e| format!("{}: {e}", self.program.display()))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            Err(said(&out.stderr, &out.stdout))
        }
    }

    /// Several commands as one client, and what each printed.
    fn several(&self, commands: &[Vec<OsString>]) -> Result<Vec<Vec<String>>, String> {
        if commands.is_empty() {
            return Ok(Vec::new());
        }
        let mut args: Vec<OsString> = Vec::new();
        for c in commands {
            args.extend(c.iter().cloned());
            args.push(";".into());
            args.extend(words(&["display-message", "-p", "--", MARK]));
            args.push(";".into());
        }
        args.pop();
        let out = self.tmux(&args, QUICK)?;
        let mut parts = vec![Vec::new()];
        for line in out.lines() {
            if line == MARK {
                parts.push(Vec::new());
            } else if let Some(last) = parts.last_mut() {
                last.push(line.to_owned());
            }
        }
        parts.pop();
        if parts.len() == commands.len() {
            Ok(parts)
        } else {
            Err(format!(
                "tmux answered {} of {} commands",
                parts.len(),
                commands.len()
            ))
        }
    }

    /// The running server's identity; an error when none runs.
    pub fn identity(&self) -> Result<ServerId, String> {
        let out = self.tmux(
            &words(&["display-message", "-p", "#{pid} #{start_time}"]),
            QUICK,
        )?;
        let mut it = out.split_whitespace();
        match (
            it.next().and_then(|p| p.parse().ok()),
            it.next().and_then(|s| s.parse().ok()),
        ) {
            (Some(pid), Some(start)) => Ok(ServerId { pid, start }),
            _ => Err(format!("tmux named its server `{}`", out.trim())),
        }
    }

    /// The path of the server's socket, as tmux gives it.
    pub fn socket_path(&self) -> Result<String, String> {
        Ok(self
            .tmux(&words(&["display-message", "-p", "#{socket_path}"]), QUICK)?
            .trim()
            .to_owned())
    }

    /// Record what the server has now.
    pub fn record(&self) -> Result<Record, String> {
        let scopes = [Scope::Server, Scope::Sessions, Scope::Windows];
        let mut ask: Vec<Vec<OsString>> = Vec::new();
        for s in &scopes {
            ask.push(show(s, false));
            ask.push(show(s, true));
        }
        ask.push(words(&["list-keys"]));
        ask.push(words(&["show-environment", "-g"]));
        ask.push(words(&["list-sessions", "-F", "#{session_id}"]));
        ask.push(words(&["display-message", "-p", "#{pid} #{start_time}"]));
        let got = self.several(&ask)?;
        let mut got = got.into_iter();
        let mut next = || got.next().unwrap_or_default();

        let mut options = Vec::new();
        for s in scopes {
            let (o, h) = (next(), next());
            options.push(options_of(s, &o, &h));
        }
        let mut keys: Vec<Binding> = next().iter().filter_map(|l| binding(l)).collect();
        let environment = environment(&next()).into_keys().collect();
        let sessions = next();
        let id = next().join(" ");
        let mut id = id.split_whitespace();
        let server = match (
            id.next().and_then(|p| p.parse().ok()),
            id.next().and_then(|s| s.parse().ok()),
        ) {
            (Some(pid), Some(start)) => ServerId { pid, start },
            _ => return Err("tmux did not name its server".into()),
        };

        // Each session's own options, and each table's notes.
        let mut tables: Vec<String> = keys.iter().map(|k| k.table.clone()).collect();
        tables.sort();
        tables.dedup();
        let mut ask: Vec<Vec<OsString>> = Vec::new();
        for id in &sessions {
            let s = Scope::Session(id.clone());
            ask.push(show(&s, false));
            ask.push(show(&s, true));
        }
        for t in &tables {
            ask.push(words(&["list-keys", "-N", "-P", "", "-T", t]));
        }
        let got = self.several(&ask)?;
        let mut got = got.into_iter();
        let mut next = || got.next().unwrap_or_default();
        for id in sessions {
            let (o, h) = (next(), next());
            options.push(options_of(Scope::Session(id), &o, &h));
        }
        for t in &tables {
            for line in next() {
                let line = line.trim_start();
                let Some((key, note)) = line.split_once(char::is_whitespace) else {
                    continue;
                };
                if let Some(b) = keys.iter_mut().find(|b| &b.table == t && b.key == key) {
                    b.note = Some(note.trim().to_owned());
                }
            }
        }
        Ok(Record {
            server,
            keys,
            options,
            environment,
        })
    }

    /// The scheme Dreamer marked the server with when it applied one. The
    /// mark is an option of the server itself, so it is there whatever
    /// became of Dreamer's files, and gone with the server.
    pub fn mark(&self) -> Option<String> {
        let out = self
            .tmux(&words(&["show-options", "-s", "-q", "-v", MARKER]), QUICK)
            .ok()?;
        Some(out.trim().to_owned()).filter(|m| !m.is_empty())
    }

    /// Mark the server as having `scheme` applied, or as having none.
    pub fn set_mark(&self, scheme: Option<&str>) -> Result<(), String> {
        let args = match scheme {
            Some(name) => words(&["set-option", "-s", MARKER, name]),
            None => words(&["set-option", "-s", "-u", MARKER]),
        };
        self.tmux(&args, QUICK).map(drop)
    }

    /// What a server of this tmux has when it has read no configuration:
    /// its default key tables, options and hooks. A server is started for
    /// it on `socket`, a path of Dreamer's own, reads nothing, and is ended
    /// again. The record has no session's own options and no environment.
    pub fn defaults(&self, socket: &Path) -> Result<Record, String> {
        let scratch = Target {
            program: self.program.clone(),
            socket: Socket::Path(socket.to_owned()),
        };
        let _ = std::fs::remove_file(socket);
        scratch.tmux(
            &words(&[
                "-f",
                "/dev/null",
                "new-session",
                "-d",
                "-s",
                "defaults",
                "sleep 120",
            ]),
            QUICK,
        )?;
        let record = scratch.record();
        let _ = scratch.tmux(&words(&["kill-server"]), QUICK);
        let _ = std::fs::remove_file(socket);
        let mut record = record?;
        record
            .options
            .retain(|o| !matches!(o.scope, Scope::Session(_)));
        record.environment.clear();
        Ok(record)
    }

    /// The server's global environment, with values. For comparing in
    /// memory; never written anywhere.
    pub fn environment(&self) -> Result<BTreeMap<String, String>, String> {
        let out = self.tmux(&words(&["show-environment", "-g"]), QUICK)?;
        let lines: Vec<String> = out.lines().map(str::to_owned).collect();
        Ok(environment(&lines))
    }

    /// Put `record` back: bindings, options, hooks, and environment names
    /// a scheme added are removed, and ones it changed or removed are set
    /// as recorded. `earlier` has the values of environment variables the
    /// scheme changed. `script` is where the commands are written (and
    /// removed from afterwards). What tmux refused is returned.
    pub fn restore(
        &self,
        record: &Record,
        earlier: &BTreeMap<String, String>,
        script: &Path,
    ) -> Result<Vec<String>, String> {
        let now = self.record()?;
        let mut lines = restore_lines(record, &now);
        let have = self.environment()?;
        for (name, value) in earlier {
            if have.get(name) != Some(value) {
                lines.push(
                    TmuxCommand::new("set-environment")
                        .flag("-g")
                        .arg(name.clone())
                        .arg(value.clone())
                        .encode(),
                );
            }
        }
        if lines.is_empty() {
            return Ok(Vec::new());
        }
        std::fs::write(script, lines.join("\n") + "\n")
            .map_err(|e| format!("{}: {e}", script.display()))?;
        let mut c = self.command()?;
        c.arg("source-file").arg(script);
        let out = finish(c, APPLY).map_err(|e| format!("{}: {e}", self.program.display()));
        let _ = std::fs::remove_file(script);
        let out = out?;
        // tmux names the file and the line of each command it refused.
        let at = format!("{}:", script.display());
        Ok(String::from_utf8_lossy(&out.stderr)
            .lines()
            .chain(String::from_utf8_lossy(&out.stdout).lines())
            .filter(|l| !l.trim().is_empty())
            .map(|l| {
                let line = l
                    .strip_prefix(&at)
                    .and_then(|r| r.split_once(':'))
                    .and_then(|(n, why)| Some((n.trim().parse::<usize>().ok()?, why.trim())));
                match line.and_then(|(n, why)| Some((lines.get(n.checked_sub(1)?)?, why))) {
                    Some((command, why)) => format!("{why}: {command}"),
                    None => l.trim().to_owned(),
                }
            })
            .collect())
    }

    /// Apply a scheme's steps in order; the first that fails stops it.
    pub fn apply(&self, steps: &[Step]) -> Result<(), String> {
        for step in steps {
            match step {
                Step::Environment { name, value } => {
                    self.tmux(
                        &[
                            "set-environment".into(),
                            "-g".into(),
                            name.into(),
                            value.into(),
                        ],
                        QUICK,
                    )?;
                }
                Step::Source(path) => {
                    self.tmux(&["source-file".into(), path.into()], APPLY)
                        .map_err(|e| format!("{}: {e}", path.display()))?;
                }
                Step::Script { path, env } => {
                    let socket = self.socket_path()?;
                    let id = self.identity()?;
                    let mut c = Command::new(path);
                    c.envs(env.iter().map(|(k, v)| (k, v)));
                    // What tmux gives a job it runs: the socket, the
                    // server's pid, and a session.
                    c.env("TMUX", format!("{socket},{},0", id.pid));
                    c.env_remove("TMUX_PANE");
                    c.stdin(Stdio::null());
                    if let Some(dir) = path.parent() {
                        c.current_dir(dir);
                    }
                    let out = finish(c, APPLY).map_err(|e| format!("{}: {e}", path.display()))?;
                    if !out.status.success() {
                        return Err(format!(
                            "{} failed ({}): {}",
                            path.display(),
                            out.status,
                            said(&out.stderr, &out.stdout)
                        ));
                    }
                }
            }
        }
        Ok(())
    }
}

/// What to put back when the record of the user's own state is lost: the
/// key tables, global options and hooks of `defaults` (tmux with no
/// configuration), over which the caller reads the configuration file
/// again. Each session keeps its own options but for `key-table`, which
/// may name a table that will be gone; the environment keeps its names
/// but for `added`, the ones schemes are known to set.
pub fn fallback(defaults: &Record, now: &Record, added: &[&str]) -> Record {
    let mut options: Vec<Options> = defaults
        .options
        .iter()
        .filter(|o| !matches!(o.scope, Scope::Session(_)))
        .cloned()
        .collect();
    for o in &now.options {
        if matches!(o.scope, Scope::Session(_)) {
            let mut o = o.clone();
            o.options.remove("key-table");
            options.push(o);
        }
    }
    Record {
        server: now.server,
        keys: defaults.keys.clone(),
        options,
        environment: now
            .environment
            .iter()
            .filter(|n| !added.contains(&n.as_str()))
            .cloned()
            .collect(),
    }
}

/// What differs between two records, one line each, for a person.
pub fn differences(want: &Record, have: &Record) -> Vec<String> {
    let mut out = Vec::new();
    let key = |b: &Binding| (b.table.clone(), b.key.clone());
    let wanted: BTreeMap<_, _> = want.keys.iter().map(|b| (key(b), b)).collect();
    let having: BTreeMap<_, _> = have.keys.iter().map(|b| (key(b), b)).collect();
    for (k, b) in &having {
        match wanted.get(k) {
            None => out.push(format!("key {} in table {} is still bound", k.1, k.0)),
            Some(w) if w != b => out.push(format!("key {} in table {} differs", k.1, k.0)),
            _ => {}
        }
    }
    for k in wanted.keys().filter(|k| !having.contains_key(*k)) {
        out.push(format!("key {} in table {} is not bound", k.1, k.0));
    }
    for w in &want.options {
        let Some(h) = have.options.iter().find(|h| h.scope == w.scope) else {
            // A session that has ended since.
            continue;
        };
        let scope = w.scope.describe();
        for (what, w, h) in [
            ("option", &w.options, &h.options),
            ("hook", &w.hooks, &h.hooks),
        ] {
            let names: std::collections::BTreeSet<&String> = w.keys().chain(h.keys()).collect();
            for n in names {
                if w.get(n) != h.get(n) {
                    out.push(format!("{scope} {what} {n} differs"));
                }
            }
        }
    }
    for n in &have.environment {
        if !want.environment.contains(n) {
            out.push(format!("environment variable {n} is still set"));
        }
    }
    for n in &want.environment {
        if !have.environment.contains(n) {
            out.push(format!("environment variable {n} is not set"));
        }
    }
    out
}

/// The tmux commands that turn `now` into `want`, one per line.
fn restore_lines(want: &Record, now: &Record) -> Vec<String> {
    let mut lines = Vec::new();
    let key = |b: &Binding| (b.table.clone(), b.key.clone());
    let wanted: BTreeMap<_, _> = want.keys.iter().map(|b| (key(b), b)).collect();
    for b in &now.keys {
        if !wanted.contains_key(&key(b)) {
            lines.push(
                TmuxCommand::new("unbind-key")
                    .opt("-T", &b.table)
                    .arg(b.key.clone())
                    .encode(),
            );
        }
    }
    let having: BTreeMap<_, _> = now.keys.iter().map(|b| (key(b), b)).collect();
    for b in &want.keys {
        if having.get(&key(b)) == Some(&b) {
            continue;
        }
        let mut cmd = TmuxCommand::new("bind-key");
        if b.repeat {
            cmd = cmd.flag("-r");
        }
        if let Some(note) = &b.note {
            cmd = cmd.opt("-N", note);
        }
        // The command goes back as tmux printed it.
        lines.push(format!(
            "{} {}",
            cmd.opt("-T", &b.table).arg(b.key.clone()).encode(),
            b.command
        ));
    }
    for w in &want.options {
        let Some(h) = now.options.iter().find(|h| h.scope == w.scope) else {
            continue;
        };
        for n in h.options.keys().filter(|n| !w.options.contains_key(*n)) {
            lines.push(
                w.scope
                    .flags(TmuxCommand::new("set-option"))
                    .flag("-u")
                    .arg(n.clone())
                    .encode(),
            );
        }
        for (n, v) in &w.options {
            if h.options.get(n) != Some(v) {
                // The value goes back as tmux printed it.
                lines.push(format!(
                    "{} {v}",
                    w.scope
                        .flags(TmuxCommand::new("set-option"))
                        .arg(n.clone())
                        .encode()
                ));
            }
        }
        for n in h.hooks.keys().filter(|n| !w.hooks.contains_key(*n)) {
            lines.push(
                w.scope
                    .flags(TmuxCommand::new("set-hook"))
                    .flag("-u")
                    .arg(n.clone())
                    .encode(),
            );
        }
        for (n, v) in &w.hooks {
            if h.hooks.get(n) != Some(v) {
                // A hook's value is printed as a command, which tmux
                // parses from one argument.
                lines.push(
                    w.scope
                        .flags(TmuxCommand::new("set-hook"))
                        .arg(n.clone())
                        .arg(v.clone())
                        .encode(),
                );
            }
        }
    }
    for n in now
        .environment
        .iter()
        .filter(|n| !want.environment.contains(n))
    {
        lines.push(
            TmuxCommand::new("set-environment")
                .flag("-g")
                .flag("-u")
                .arg(n.clone())
                .encode(),
        );
    }
    lines
}

/// `show-options` (or `show-hooks`) for a scope.
fn show(scope: &Scope, hooks: bool) -> Vec<OsString> {
    if hooks && !scope.has_hooks() {
        // Asked all the same, so every scope has two answers.
        return words(&["display-message", "-p", "--", ""]);
    }
    let mut v = vec![if hooks { "show-hooks" } else { "show-options" }.into()];
    match scope {
        Scope::Server => v.push("-s".into()),
        Scope::Sessions => v.push("-g".into()),
        Scope::Windows => v.push("-gw".into()),
        Scope::Session(id) => v.extend(["-t".into(), id.into()]),
    }
    v
}

fn words(w: &[&str]) -> Vec<OsString> {
    w.iter().map(OsString::from).collect()
}

/// An argument tmux takes as written: one that ends in `;` would end the
/// command there, so that `;` is escaped.
fn argument(a: &OsString) -> OsString {
    match a.to_str() {
        Some(s) if s != ";" && s.ends_with(';') && !s.ends_with("\\;") => {
            format!("{}\\;", &s[..s.len() - 1]).into()
        }
        _ => a.clone(),
    }
}

/// The options and hooks tmux listed for `scope`. A name alone (an array
/// with nothing in it, a hook with no command) is nothing set.
fn options_of(scope: Scope, options: &[String], hooks: &[String]) -> Options {
    let parse = |lines: &[String]| -> BTreeMap<String, String> {
        lines
            .iter()
            .filter_map(|l| l.split_once(' '))
            .filter(|(n, _)| !n.starts_with(OWN_OPTIONS))
            .map(|(n, v)| (n.to_owned(), v.to_owned()))
            .collect()
    };
    Options {
        scope,
        options: parse(options),
        hooks: parse(hooks),
    }
}

/// The variables `show-environment` listed, with their values. A line
/// that is not `NAME=…` continues the value above it.
fn environment(lines: &[String]) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    let mut last: Option<String> = None;
    for l in lines {
        let named = l.split_once('=').filter(|(n, _)| {
            !n.is_empty()
                && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && !n.starts_with(|c: char| c.is_ascii_digit())
        });
        match (named, &last) {
            (Some((n, v)), _) => {
                out.insert(n.to_owned(), v.to_owned());
                last = Some(n.to_owned());
            }
            (None, Some(n)) => {
                if let Some(v) = out.get_mut(n) {
                    v.push('\n');
                    v.push_str(l);
                }
            }
            (None, None) => {}
        }
    }
    out
}

/// One line of `list-keys`: `bind-key [-r] -T TABLE KEY COMMAND…`, padded
/// with spaces into columns.
fn binding(line: &str) -> Option<Binding> {
    let rest = line.strip_prefix("bind-key")?;
    let (mut word, mut rest) = token(rest)?;
    let repeat = word == "-r";
    if repeat {
        (word, rest) = token(rest)?;
    }
    if word != "-T" {
        return None;
    }
    let (table, rest) = token(rest)?;
    let (key, rest) = token(rest)?;
    Some(Binding {
        table: table.to_owned(),
        key: unquoted(key),
        repeat,
        command: rest.trim().to_owned(),
        note: None,
    })
}

/// The next word of `s` and what follows it.
fn token(s: &str) -> Option<(&str, &str)> {
    let s = s.trim_start_matches(' ');
    if s.is_empty() {
        return None;
    }
    let end = s.find(' ').unwrap_or(s.len());
    Some((&s[..end], &s[end..]))
}

/// A key as tmux names it, from how `list-keys` quotes it (`\"`, `\;`,
/// `"M-{"`).
fn unquoted(key: &str) -> String {
    let inner = if key.len() >= 2
        && ((key.starts_with('"') && key.ends_with('"'))
            || (key.starts_with('\'') && key.ends_with('\'')))
    {
        &key[1..key.len() - 1]
    } else {
        key
    };
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                out.push(next);
            } else {
                out.push(c);
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// What a failed command said.
fn said(stderr: &[u8], stdout: &[u8]) -> String {
    let e = String::from_utf8_lossy(stderr);
    let e = e.trim();
    if e.is_empty() {
        String::from_utf8_lossy(stdout).trim().to_owned()
    } else {
        e.to_owned()
    }
}

/// Run `c` to its end, or stop it after `wait`.
fn finish(mut c: Command, wait: Duration) -> Result<std::process::Output, String> {
    c.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().map_err(|e| e.to_string())?;
    // Read both pipes while waiting, so a full pipe never holds it up.
    let read = |pipe: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_end(&mut buf);
            }
            buf
        })
    };
    let out = read(child.stdout.take().map(|p| Box::new(p) as _));
    let err = read(child.stderr.take().map(|p| Box::new(p) as _));
    let deadline = Instant::now() + wait;
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(s) => break s,
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("no answer in {} s", wait.as_secs()));
            }
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    };
    Ok(std::process::Output {
        status,
        stdout: out.join().unwrap_or_default(),
        stderr: err.join().unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_of_list_keys_is_read_as_tmux_pads_and_quotes_it() {
        let b = binding(r#"bind-key -r -T prefix       M-Up                 resize-pane -U 5"#)
            .expect("binding");
        assert_eq!(
            (b.table.as_str(), b.key.as_str(), b.repeat),
            ("prefix", "M-Up", true)
        );
        assert_eq!(b.command, "resize-pane -U 5");
        let b = binding(r#"bind-key    -T prefix \"      split-window"#).expect("quote");
        assert_eq!((b.key.as_str(), b.repeat), ("\"", false));
        let b = binding(r#"bind-key    -T copy-mode    "M-{"   send-keys -X previous-paragraph"#)
            .expect("brace");
        assert_eq!(b.key, "M-{");
        let b = binding(r#"bind-key    -T prefix \;      last-pane"#).expect("semicolon");
        assert_eq!(b.key, ";");
        assert!(binding("unbind-key x").is_none());
    }

    #[test]
    fn what_is_put_back_removes_what_was_added_and_sets_what_changed() {
        let options = |scope: Scope, o: &[(&str, &str)], h: &[(&str, &str)]| Options {
            scope,
            options: o
                .iter()
                .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
                .collect(),
            hooks: h
                .iter()
                .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
                .collect(),
        };
        let key = |table: &str, key: &str, command: &str| Binding {
            table: table.into(),
            key: key.into(),
            repeat: false,
            command: command.into(),
            note: None,
        };
        let server = ServerId { pid: 1, start: 2 };
        let want = Record {
            server,
            keys: vec![
                key("prefix", "c", "new-window"),
                Binding {
                    note: Some("Split".into()),
                    repeat: true,
                    ..key("prefix", "\"", "split-window")
                },
            ],
            options: vec![options(
                Scope::Sessions,
                &[("prefix", "C-a"), ("status-left", "\"[#S] \"")],
                &[("after-new-window[0]", "display-message \"a b\"")],
            )],
            environment: vec!["HOME".into()],
        };
        let now = Record {
            server,
            keys: vec![
                key("prefix", "c", "new-window -c \"#{pane_current_path}\""),
                key("pane", "h", "select-pane -L"),
            ],
            options: vec![options(
                Scope::Sessions,
                &[
                    ("prefix", "C-b"),
                    ("@theme", "dark"),
                    ("status-left", "\"[#S] \""),
                ],
                &[("client-attached[0]", "display-message hi")],
            )],
            environment: vec!["HOME".into(), "TMUX_CONF".into()],
        };
        assert_eq!(
            restore_lines(&want, &now),
            [
                r#"unbind-key -T "pane" -- "h""#,
                r#"bind-key -T "prefix" -- "c" new-window"#,
                r#"bind-key -r -N "Split" -T "prefix" -- "\"" split-window"#,
                r#"set-option -g -u -- "@theme""#,
                r#"set-option -g -- "prefix" C-a"#,
                r#"set-hook -g -u -- "client-attached[0]""#,
                r#"set-hook -g -- "after-new-window[0]" "display-message \"a b\"""#,
                r#"set-environment -g -u -- "TMUX_CONF""#,
            ]
        );
        assert!(restore_lines(&want, &want).is_empty());
        assert_eq!(differences(&want, &want), Vec::<String>::new());
        assert_eq!(differences(&want, &now).len(), 8);
    }

    #[test]
    fn dreamer_s_own_marks_are_in_no_record() {
        let o = options_of(
            Scope::Sessions,
            &[
                "@dreamer_named 1".to_owned(),
                "prefix C-b".to_owned(),
                "user-keys".to_owned(),
            ],
            &["after-new-window".to_owned()],
        );
        assert_eq!(o.options.keys().collect::<Vec<_>>(), ["prefix"]);
        assert!(o.hooks.is_empty());
    }

    #[test]
    fn an_argument_that_ends_in_a_semicolon_does_not_end_the_command() {
        assert_eq!(argument(&"M-;".into()), OsString::from("M-\\;"));
        assert_eq!(argument(&";".into()), OsString::from(";"));
        assert_eq!(argument(&"a\\;".into()), OsString::from("a\\;"));
    }
}
