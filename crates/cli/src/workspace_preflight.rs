//! What a workspace needs of the machine it is brought up on, found
//! without running anything: the directories its panes start in, the
//! programs it names, the apps it opens, and whether its web pages can be
//! drawn. `dream workspace check` prints the whole report; `up` prints
//! what is missing before it creates the session.
//!
//! A program is looked for only where the file names it plainly: the first
//! argument of `exec`, and the first word of a `shell` or `run` command
//! that is one simple command. A command a shell would have to interpret
//! (a pipeline, a variable, a substitution, a redirection, a builtin) is
//! reported as not checked, never as working. Nothing is expanded, typed
//! into a shell, or executed.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use workspace_config::{PanePlan, Plan, Start};

/// What one command line says about the program it needs.
#[derive(Debug, PartialEq, Eq)]
pub enum Command<'a> {
    /// Nothing to run (an empty `run:` is a plain shell).
    Nothing,
    /// One simple command: the program is its first word.
    Program(&'a str),
    /// For a shell to interpret, and why.
    Unchecked(String),
}

/// Words a shell runs itself or reads as syntax: no program of that name
/// is needed, and what the rest of the line runs is not known.
const SHELL_WORDS: &[&str] = &[
    ".", ":", "!", "{", "}", "[[", "alias", "bg", "break", "builtin", "case", "cd", "command",
    "continue", "declare", "do", "done", "elif", "else", "esac", "eval", "exec", "exit", "export",
    "fg", "fi", "for", "function", "hash", "if", "jobs", "let", "local", "read", "readonly",
    "return", "select", "set", "shift", "source", "then", "time", "trap", "type", "typeset",
    "ulimit", "umask", "unalias", "unset", "until", "wait", "while",
];

/// Read `line` as a shell would only far enough to tell a simple command
/// from one that needs interpreting. Quotes are not parsed: a character
/// that could start another command or an expansion counts wherever it
/// stands.
pub fn command(line: &str) -> Command<'_> {
    let line = line.trim();
    if line.is_empty() {
        return Command::Nothing;
    }
    for c in line.chars() {
        let why = match c {
            '|' => "a pipeline or a choice between commands",
            ';' | '&' | '\n' | '\r' => "more than one command",
            '$' | '`' => "a variable or a command substitution",
            '<' | '>' => "a redirection",
            '(' | ')' => "a subshell or a function",
            _ => continue,
        };
        return Command::Unchecked(why.to_owned());
    }
    let first = line.split_whitespace().next().unwrap_or(line);
    if SHELL_WORDS.contains(&first) {
        return Command::Unchecked(format!("`{first}` is the shell's own"));
    }
    if first.contains('=') {
        return Command::Unchecked("it starts with a variable assignment".to_owned());
    }
    let plain = |c: char| c.is_ascii_alphanumeric() || "_-./+:,@%".contains(c);
    if !first.chars().all(plain) {
        return Command::Unchecked("its first word is quoted or expanded by the shell".to_owned());
    }
    Command::Program(first)
}

/// Whether `path` is a file some user may execute.
fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Whether program `name` is there for a process started in `cwd` with
/// search path `path`: a name with a `/` is that file, any other is looked
/// for in each directory of `path`.
pub fn program_found(name: &str, cwd: &Path, path: Option<&OsStr>) -> bool {
    if name.contains('/') {
        return executable(&cwd.join(name));
    }
    path.is_some_and(|p| std::env::split_paths(p).any(|dir| executable(&cwd.join(dir).join(name))))
}

/// The machine a workspace is checked against.
pub struct Machine {
    /// Its name, as the system has it.
    pub name: String,
    /// The search path of the process that runs the check.
    pub path: Option<OsString>,
    /// Why this machine cannot draw a web page now; `None` when it can.
    pub web: Option<String>,
}

impl Machine {
    /// The machine `dream` runs on. A workspace file names no host, so
    /// this is the only machine a check can be about.
    pub fn local() -> Machine {
        let dir = web_component::installed_dir();
        let web = if web_component::TARGET.is_none() {
            Some(format!(
                "{} is not built for this platform",
                web_component::NAME
            ))
        } else {
            match web_component::check(&dir) {
                web_component::State::Ready(_) => None,
                web_component::State::Missing => Some(format!(
                    "{} is not installed; `dream web install` adds it",
                    web_component::NAME
                )),
                web_component::State::Other(m) => Some(format!(
                    "{} in {} is for Dreamer {}, not this one; `dream web install` replaces it",
                    web_component::NAME,
                    dir.display(),
                    m.version
                )),
                web_component::State::Broken(why) => Some(format!(
                    "{} in {} is not usable ({why}); `dream web install` replaces it",
                    web_component::NAME,
                    dir.display()
                )),
            }
        };
        Machine {
            name: platform::host_name(),
            path: std::env::var_os("PATH"),
            web,
        }
    }
}

/// What a workspace needs that the machine lacks, and what could not be
/// told. Each entry is one line for the reader.
#[derive(Debug, Default)]
pub struct Report {
    /// The machine's name.
    pub machine: String,
    pub directories: Vec<String>,
    pub programs: Vec<String>,
    pub apps: Vec<String>,
    pub web: Vec<String>,
    pub unchecked: Vec<String>,
}

fn window_label(plan: &Plan, i: usize) -> String {
    match &plan.windows[i].name {
        Some(n) => format!("window {n}"),
        None => format!("window {}", i + 1),
    }
}

/// `window code, pane editor`: the pane as the file's reader knows it,
/// by title, else by its place among the window's panes.
fn pane_label(plan: &Plan, i: usize, k: usize, pane: &PanePlan) -> String {
    match &pane.title {
        Some(t) => format!("{}, pane {t}", window_label(plan, i)),
        None => format!("{}, pane {}", window_label(plan, i), k + 1),
    }
}

/// Look at what `plan` names on `machine`. `app_problems` are the apps
/// that cannot be opened here, as [`crate::workspace_apps::survey`] found
/// them.
pub fn survey(plan: &Plan, machine: &Machine, app_problems: &[String]) -> Report {
    let mut report = Report {
        machine: machine.name.clone(),
        apps: app_problems.to_vec(),
        ..Report::default()
    };
    // Each missing directory once, with the panes that start in it.
    let mut dirs: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();
    let mut absent = |dir: &Path, who: String| {
        if !dir.is_dir() {
            dirs.entry(dir.to_path_buf()).or_default().push(who);
        }
    };
    // A window app's terminals start in the workspace's root.
    if plan.windows.iter().any(|w| w.app.is_some()) || plan.windows.is_empty() {
        absent(&plan.root, "the workspace's root".to_owned());
    }
    for (i, w) in plan.windows.iter().enumerate() {
        if w.app.is_some() {
            continue;
        }
        for (k, r) in w.declared.iter().enumerate() {
            let pane = &w.panes[r.0];
            let who = pane_label(plan, i, k, pane);
            absent(&pane.cwd, who.clone());
            if let Some(url) = w.webs.get(r) {
                if let Some(why) = &machine.web {
                    report.web.push(format!("{url}  ({who}): {why}"));
                }
                continue;
            }
            // The pane's own PATH, when the file sets one, is the one
            // its program is found on.
            let path = pane
                .env
                .iter()
                .rev()
                .find(|(key, _)| key == "PATH")
                .map(|(_, v)| OsStr::new(v))
                .or(machine.path.as_deref());
            let (key, line, shell) = match &pane.start {
                Start::Shell => continue,
                Start::Exec(argv) => {
                    if let Some(name) = argv.first()
                        && !program_found(name, &pane.cwd, path)
                    {
                        report.programs.push(format!("{name}  ({who}, exec)"));
                    }
                    continue;
                }
                Start::ShellCommand(c) => ("shell", c, false),
                Start::Run(c) => ("run", c, true),
            };
            match command(line) {
                Command::Nothing => {}
                Command::Program(name) => {
                    if !program_found(name, &pane.cwd, path) {
                        // What is typed into the user's shell may be a
                        // name only that shell knows.
                        let note = if shell && !name.contains('/') {
                            "; an alias or function of your shell by that name would still run"
                        } else {
                            ""
                        };
                        report
                            .programs
                            .push(format!("{name}  ({who}, {key}{note})"));
                    }
                }
                Command::Unchecked(why) => report
                    .unchecked
                    .push(format!("{who}: {key} {line:?}: {why}")),
            }
        }
    }
    for (dir, who) in dirs {
        let what = if dir.exists() {
            "is not a directory"
        } else {
            "does not exist"
        };
        report
            .directories
            .push(format!("{} {what}  ({})", dir.display(), who.join("; ")));
    }
    report
}

impl Report {
    /// How many things the workspace names that this machine lacks.
    pub fn missing(&self) -> usize {
        self.directories.len() + self.programs.len() + self.apps.len() + self.web.len()
    }

    /// The sections that say what is missing, each a heading and its
    /// lines. `apps`: with the apps that cannot be opened (`up` reports
    /// those as its error instead).
    fn missing_sections(&self, apps: bool) -> Vec<(&'static str, &[String])> {
        let all: [(&'static str, &[String], bool); 4] = [
            (
                "missing directories (tmux starts a pane whose directory is missing in your home directory):",
                &self.directories,
                true,
            ),
            (
                "missing programs (not found on PATH, or not an executable file):",
                &self.programs,
                true,
            ),
            (
                "apps that cannot be opened (`up` stops at these, before it creates anything):",
                &self.apps,
                apps,
            ),
            (
                "web pages that cannot be drawn on this machine now (each pane is still created):",
                &self.web,
                true,
            ),
        ];
        all.into_iter()
            .filter(|(_, lines, shown)| *shown && !lines.is_empty())
            .map(|(head, lines, _)| (head, lines))
            .collect()
    }

    /// The whole report, as `dream workspace check` prints it.
    pub fn text(&self) -> String {
        let mut out = format!(
            "checked on this machine ({}); nothing was run or created\n",
            self.machine
        );
        if self.missing() == 0 {
            out.push_str("  every directory, program, app, and page it names can be used here\n");
        }
        for (head, lines) in self.missing_sections(true) {
            out.push_str(&format!("  {head}\n"));
            for l in lines {
                out.push_str(&format!("    {l}\n"));
            }
        }
        if !self.unchecked.is_empty() {
            out.push_str(
                "  not checked (for a shell to interpret, so what they need is not known):\n",
            );
            for l in &self.unchecked {
                out.push_str(&format!("    {l}\n"));
            }
        }
        out
    }

    /// What `dream workspace up` says before it creates the session:
    /// the directories, programs, and pages this machine lacks, or
    /// `None` when it lacks none.
    pub fn warning(&self, session: &str) -> Option<String> {
        let sections = self.missing_sections(false);
        if sections.is_empty() {
            return None;
        }
        let mut out = format!(
            "workspace `{session}` names things this machine ({}) does not have; the session is \
             created without them (`dream workspace check` shows the whole report):\n",
            self.machine
        );
        for (head, lines) in sections {
            out.push_str(&format!("  {head}\n"));
            for l in lines {
                out.push_str(&format!("    {l}\n"));
            }
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::{Command, command};

    #[test]
    fn a_simple_command_names_its_program() {
        assert_eq!(command("nvim ."), Command::Program("nvim"));
        assert_eq!(command("  cargo test --lib  "), Command::Program("cargo"));
        assert_eq!(command("./run.sh 'a b' ~/x"), Command::Program("./run.sh"));
        assert_eq!(command(""), Command::Nothing);
    }

    /// Whatever a shell would interpret is never read as a program that
    /// is there.
    #[test]
    fn what_a_shell_interprets_is_not_checked() {
        for line in [
            "cargo test | tee log",
            "make && ./serve",
            "a; b",
            "sleep 5 &",
            "$EDITOR notes",
            "echo `date`",
            "run $(which x)",
            "sort < in > out",
            "(cd x)",
            "RUST_LOG=debug cargo run",
            "cd src",
            "exec nvim",
            "if true; then x; fi",
            "~/bin/tool",
            "\"my tool\" x",
            "echo 'a | b'",
        ] {
            assert!(
                matches!(command(line), Command::Unchecked(_)),
                "{line}: {:?}",
                command(line)
            );
        }
    }
}
