//! Apps from git repositories: `dream app install URL` and
//! `dream app update`.
//!
//! A repository of apps is any git repository with package folders in it
//! (a folder with an `app.toml`), at its root or up to three folders
//! down. Installing fetches one commit into a scratch folder, checks and
//! packs the folders asked for as `dream app install DIR` does, and
//! records each version with the source `git+URL#COMMIT`. Where an
//! install came from is kept with it, so `dream app update` can fetch the
//! same branch again and take what changed.
//!
//! The user's own `git` does the fetching, with their credentials. A
//! repository's code runs only after the user has seen what it asks for
//! and agreed (`--yes` where there is no terminal to ask on).

use std::collections::{BTreeMap, BTreeSet};
use std::io::IsTerminal as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use app_registry::Origin;

use crate::build::{Ready, USAGE, prepare, say};

/// How many folders below a repository's root a package may be.
const DEPTH: usize = 3;

/// Variables that would make git act on another repository than the one
/// it is told to.
const REDIRECTS: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_PREFIX",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
];

/// `user@host:path`, as git and ssh write an address.
fn scp_like(what: &str) -> bool {
    what.split_once(':').is_some_and(|(host, path)| {
        host.contains('@') && !host.contains('/') && !host.starts_with('-') && !path.is_empty()
    })
}

/// Whether `what` names a git repository and not a folder, a package
/// file or an id.
pub(crate) fn is_repository(what: &str) -> bool {
    what.starts_with("git+") || what.contains("://") || scp_like(what)
}

/// The address and the branch, tag or commit of `URL[#REF]`.
pub(crate) fn address(spec: &str) -> Result<(String, Option<String>), String> {
    let spec = spec.strip_prefix("git+").unwrap_or(spec);
    let (url, reference) = match spec.rsplit_once('#') {
        Some((url, r)) => (url, Some(r)),
        None => (spec, None),
    };
    let plain = !url.is_empty()
        && !url.starts_with('-')
        && !url.chars().any(|c| c.is_whitespace() || c.is_control());
    let fetched = ["https://", "ssh://", "file://"]
        .iter()
        .any(|scheme| url.starts_with(scheme))
        || (scp_like(url) && !url.contains("://"));
    if !plain || !fetched {
        let why = if url.starts_with("http://") || url.starts_with("git://") {
            "; that address is not encrypted, so what arrives could be anyone's"
        } else {
            ""
        };
        return Err(format!(
            "`{url}` is not a repository Dreamer fetches{why}. Give it as https://…, ssh://…, user@host:path, or file:///path"
        ));
    }
    if let Some(r) = reference {
        let ok = !r.is_empty()
            && !r.starts_with('-')
            && r.chars()
                .all(|c| c.is_ascii_alphanumeric() || "._/-".contains(c));
        if !ok {
            return Err(format!(
                "`{r}` after the # is not a branch, a tag or a commit"
            ));
        }
    }
    Ok((url.to_owned(), reference.map(str::to_owned)))
}

/// One commit of a repository, in a scratch folder that goes when this
/// does.
pub(crate) struct Checkout {
    pub(crate) dir: PathBuf,
    pub(crate) rev: String,
}

impl Drop for Checkout {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub(crate) fn git(dir: &Path) -> Command {
    let mut c = Command::new("git");
    c.arg("-C").arg(dir);
    // Only the transports an address may name, whatever it redirects to.
    c.env("GIT_ALLOW_PROTOCOL", "https:ssh:file");
    // git asks for a password only of someone who can answer.
    if !std::io::stdin().is_terminal() {
        c.env("GIT_TERMINAL_PROMPT", "0").stdin(Stdio::null());
    }
    for v in REDIRECTS {
        c.env_remove(v);
    }
    c
}

pub(crate) fn run(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = git(dir).args(args).output().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            environment::NO_GIT.to_owned()
        } else {
            format!("git: {e}")
        }
    })?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
    }
}

/// Fetch `reference` of the repository at `url` (its default branch when
/// left out): that one commit, with no history.
pub(crate) fn fetch(url: &str, reference: Option<&str>) -> Result<Checkout, String> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "dreamer-repo-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut checkout = Checkout {
        dir,
        rev: String::new(),
    };
    let dir = &checkout.dir;
    let wanted = reference.unwrap_or("HEAD");
    let fetched = run(dir, &["init", "-q"])
        .and_then(|_| {
            run(
                dir,
                &[
                    "fetch",
                    "-q",
                    "--depth",
                    "1",
                    "--no-tags",
                    "--",
                    url,
                    wanted,
                ],
            )
        })
        .and_then(|_| run(dir, &["checkout", "-q", "--detach", "FETCH_HEAD"]))
        .and_then(|_| run(dir, &["rev-parse", "HEAD"]));
    match fetched {
        Ok(rev) => {
            checkout.rev = rev;
            Ok(checkout)
        }
        Err(why) => Err(match reference {
            Some(r) => format!("{url} at {r} could not be fetched: {why}"),
            None => format!("{url} could not be fetched: {why}"),
        }),
    }
}

pub(crate) fn short(rev: &str) -> &str {
    &rev[..rev.len().min(12)]
}

/// A package folder found in a repository.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Found {
    /// Its folder, from the repository's root; empty for the root.
    path: String,
    id: String,
    version: String,
    title: String,
}

impl Found {
    fn line(&self) -> String {
        let folder = if self.path.is_empty() {
            ".".to_owned()
        } else {
            format!("{}/", self.path)
        };
        format!(
            "  {folder:<20} {} {}  {}",
            shown(&self.id),
            shown(&self.version),
            shown(&self.title)
        )
    }

    /// Whether `name` means this app: its folder, the folder's own name,
    /// or its id.
    fn named(&self, name: &str) -> bool {
        let name = name.trim_end_matches('/');
        self.path == name || self.id == name || self.path.rsplit('/').next() == Some(name)
    }
}

/// Every package folder of the repository checked out at `root`, by path.
fn find(root: &Path) -> Vec<Found> {
    fn walk(root: &Path, rel: &str, depth: usize, found: &mut Vec<Found>) {
        let dir = if rel.is_empty() {
            root.to_path_buf()
        } else {
            root.join(rel)
        };
        if let Ok(text) = std::fs::read_to_string(dir.join(app_package::MANIFEST)) {
            let table = text.parse::<toml::Table>().unwrap_or_default();
            let value = |key: &str| {
                table
                    .get(key)
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_owned()
            };
            found.push(Found {
                path: rel.to_owned(),
                id: value("id"),
                version: value("version"),
                title: value("title"),
            });
            return;
        }
        if depth == DEPTH {
            return;
        }
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            // A real folder: a link could lead out of the repository.
            let folder = e.file_type().is_ok_and(|t| t.is_dir());
            if !folder || name.starts_with('.') || name == "node_modules" {
                continue;
            }
            let below = if rel.is_empty() {
                name
            } else {
                format!("{rel}/{name}")
            };
            walk(root, &below, depth + 1, found);
        }
    }
    let mut found = Vec::new();
    walk(root, "", 0, &mut found);
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found
}

/// The package folders of the repository checked out at `root`, by path
/// from its root (empty for the root itself).
pub(crate) fn folders(root: &Path) -> Vec<String> {
    find(root).into_iter().map(|f| f.path).collect()
}

/// The apps of `found` to install: all of them, the ones `names` name, or
/// the only one there is.
fn choose(found: &[Found], names: &[String], all: bool) -> Result<Vec<Found>, String> {
    let listed = || found.iter().map(Found::line).collect::<Vec<_>>().join("\n");
    if found.is_empty() {
        return Err(format!(
            "the repository holds no app: no folder in it, to {DEPTH} deep, has an app.toml"
        ));
    }
    if all {
        if !names.is_empty() {
            return Err("give --all or --app, not both".into());
        }
        return Ok(found.to_vec());
    }
    if names.is_empty() {
        return match found {
            [one] => Ok(vec![one.clone()]),
            _ => Err(format!(
                "the repository holds {} apps: name the ones to install with --app NAME, or take them all with --all\n{}",
                found.len(),
                listed()
            )),
        };
    }
    let mut picked: Vec<Found> = Vec::new();
    for name in names {
        let matching: Vec<&Found> = found.iter().filter(|f| f.named(name)).collect();
        match matching.as_slice() {
            [one] => {
                if !picked.contains(one) {
                    picked.push((*one).clone());
                }
            }
            [] => {
                return Err(format!(
                    "the repository has no app `{name}`; it holds\n{}",
                    listed()
                ));
            }
            _ => {
                return Err(format!(
                    "`{name}` names {} apps in the repository; give its folder\n{}",
                    matching.len(),
                    listed()
                ));
            }
        }
    }
    Ok(picked)
}

/// What an app would be allowed, and what it runs, as its manifest
/// says: read from the text alone, so nothing of the app has run when the
/// user is asked.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Asks {
    /// The methods it may call.
    pub(crate) may: BTreeSet<String>,
    /// On every pane, not only its own.
    pub(crate) every_pane: bool,
    /// Variables it reads from the user's shell.
    pub(crate) reads: BTreeSet<String>,
    /// The program a process app runs.
    pub(crate) runs: Vec<String>,
    /// Hosts its `fetch` may reach.
    pub(crate) hosts: BTreeSet<String>,
    /// Where its pages load from and may go: `web.url` and `web.allow`.
    pub(crate) origins: BTreeSet<String>,
}

impl Asks {
    pub(crate) fn of(manifest: &str) -> Asks {
        let table = manifest.parse::<toml::Table>().unwrap_or_default();
        let strings = |v: Option<&toml::Value>| -> Vec<String> {
            v.and_then(|v| v.as_array())
                .into_iter()
                .flatten()
                .filter_map(|x| x.as_str().map(shown))
                .collect()
        };
        let needs = table.get("needs");
        let process = table.get("process");
        let web = table.get("web");
        let every = |t: Option<&toml::Value>| t.and_then(toml::Value::as_bool) == Some(true);
        Asks {
            // `process` says how it runs, not what it may call.
            may: strings(table.get("capabilities"))
                .into_iter()
                .chain(strings(needs.and_then(|n| n.get("methods"))))
                .filter(|m| m != "process")
                .collect(),
            every_pane: every(table.get("all_panes"))
                || every(needs.and_then(|n| n.get("all_panes"))),
            reads: strings(process.and_then(|p| p.get("env")))
                .into_iter()
                .collect(),
            runs: strings(process.and_then(|p| p.get("command"))),
            hosts: strings(table.get("net").and_then(|n| n.get("hosts")))
                .into_iter()
                .collect(),
            origins: strings(web.and_then(|w| w.get("allow")))
                .into_iter()
                .chain(
                    web.and_then(|w| w.get("url"))
                        .and_then(toml::Value::as_str)
                        .map(shown),
                )
                .collect(),
        }
    }

    /// Whether it may type into panes: `terminal.input`, by name or
    /// through its service.
    pub(crate) fn types(&self) -> bool {
        ["terminal.input", "terminal.*", "*"]
            .iter()
            .any(|m| self.may.contains(*m))
    }

    /// The lines of the question.
    fn lines(&self) -> String {
        let mut may: Vec<String> = self.may.iter().cloned().collect();
        if self.every_pane {
            may.push("on every pane".into());
        }
        let mut lines = vec![format!(
            "      may call  {}",
            if may.is_empty() {
                "nothing beyond its own pane".to_owned()
            } else {
                may.join(", ")
            }
        )];
        if self.types() {
            lines.push(format!(
                "      types     into {} (terminal.input): what it types runs as you typed it",
                if self.every_pane {
                    "any pane"
                } else {
                    "the panes it is given"
                }
            ));
        }
        let joined = |set: &BTreeSet<String>| set.iter().cloned().collect::<Vec<_>>().join(", ");
        if !self.hosts.is_empty() {
            lines.push(format!("      reaches   {}", joined(&self.hosts)));
        }
        if !self.origins.is_empty() {
            lines.push(format!(
                "      pages     of its own, and of {}",
                joined(&self.origins)
            ));
        }
        if !self.reads.is_empty() {
            lines.push(format!(
                "      reads     {} from your shell",
                joined(&self.reads)
            ));
        }
        if !self.runs.is_empty() {
            lines.push(format!(
                "      runs      {}  (a program of its own: not sandboxed, it can do what you can)",
                self.runs.join(" ")
            ));
        }
        lines.join("\n")
    }

    /// What `self`, a newer version, asks for that `old` did not, and
    /// what it no longer asks for: the lines of an update's question.
    fn since(&self, old: &Asks) -> String {
        let mut lines = Vec::new();
        let mut set = |what: &str, new: &BTreeSet<String>, was: &BTreeSet<String>| {
            let added: Vec<&str> = new.difference(was).map(String::as_str).collect();
            let gone: Vec<&str> = was.difference(new).map(String::as_str).collect();
            if !added.is_empty() {
                lines.push(format!("      new       {what} {}", added.join(", ")));
            }
            if !gone.is_empty() {
                lines.push(format!("      no longer {what} {}", gone.join(", ")));
            }
        };
        set("may call", &self.may, &old.may);
        set("reaches", &self.hosts, &old.hosts);
        set("pages of", &self.origins, &old.origins);
        set("reads from your shell", &self.reads, &old.reads);
        for (now, was, what) in [
            (self.every_pane, old.every_pane, "on every pane"),
            (self.types(), old.types(), "types into panes"),
        ] {
            match (now, was) {
                (true, false) => lines.push(format!("      new       {what}")),
                (false, true) => lines.push(format!("      no longer {what}")),
                _ => {}
            }
        }
        if self.runs != old.runs {
            lines.push(match (self.runs.is_empty(), old.runs.is_empty()) {
                (false, true) => format!(
                    "      new       runs {}  (a program of its own: not sandboxed)",
                    self.runs.join(" ")
                ),
                (true, false) => format!("      no longer runs {}", old.runs.join(" ")),
                _ => format!(
                    "      new       runs {}  (it ran {})",
                    self.runs.join(" "),
                    old.runs.join(" ")
                ),
            });
        }
        if lines.is_empty() {
            "      asks for the same as the version installed".to_owned()
        } else {
            lines.join("\n")
        }
    }
}

pub(crate) fn asks(manifest: &str) -> String {
    Asks::of(manifest).lines()
}

/// A string from a manifest, as it is printed: control characters, which
/// could move the cursor or recolor what the user reads before agreeing,
/// become `?`.
pub(crate) fn shown(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect()
}

/// The namespace of Dreamer's own apps, and the repositories they are
/// installed from by address.
pub(crate) const OWN_NAMESPACE: &str = "dreamer.";
const OWN_REPOSITORIES: &[&str] = &["github.com/probablyrobot/dreamer"];

/// `url` without its scheme, user, `.git` and trailing `/`, in lowercase,
/// with scp's `host:path` as `host/path`: what two spellings of one
/// repository share.
fn repository_key(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let rest = rest.rsplit_once('@').map_or(rest, |(_, r)| r);
    let rest = if url.contains("://") {
        rest.to_owned()
    } else {
        rest.replacen(':', "/", 1)
    };
    rest.trim_end_matches('/')
        .trim_end_matches(".git")
        .to_lowercase()
}

/// Refuse an app that takes one of Dreamer's own names from somewhere
/// else: `dreamer.` ids come only from Dreamer's repositories.
pub(crate) fn own_name(id: &str, url: &str) -> Result<(), String> {
    if !id.starts_with(OWN_NAMESPACE) || OWN_REPOSITORIES.contains(&repository_key(url).as_str()) {
        return Ok(());
    }
    Err(format!(
        "{}: ids starting with `{OWN_NAMESPACE}` are Dreamer's own, and {url} is not one of its repositories ({}); nothing of it was installed",
        shown(id),
        OWN_REPOSITORIES.join(", ")
    ))
}

/// The manifest of the package installed as `name`, from the package
/// kept for it.
fn installed_manifest(config: &Path, name: &str) -> Option<String> {
    let bytes = std::fs::read(config.join(crate::installed::package_rel(name))).ok()?;
    app_package::entries(&bytes)
        .ok()?
        .into_iter()
        .find(|e| e.path == app_package::MANIFEST)
        .and_then(|e| String::from_utf8(e.data).ok())
}

/// The text of the manifest in package folder `dir`.
pub(crate) fn manifest_in(dir: &Path) -> Result<String, String> {
    let path = dir.join(app_package::MANIFEST);
    std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Ask before code from a repository is installed, unless `yes`. Where
/// there is no terminal to ask on, only `--yes` goes on.
pub(crate) fn agree(question: &str, yes: bool) -> Result<(), String> {
    if yes {
        return Ok(());
    }
    if !std::io::stdin().is_terminal() {
        return Err("nothing was installed: there is no terminal to ask on. Read what is listed above, then run it again with --yes".into());
    }
    if asked(question) {
        Ok(())
    } else {
        Err("nothing was installed".into())
    }
}

/// Ask `question` on the terminal; only a yes is a yes.
fn asked(question: &str) -> bool {
    use std::io::Write as _;
    print!("{question} [y/N] ");
    let _ = std::io::stdout().flush();
    let mut answer = String::new();
    let _ = std::io::stdin().read_line(&mut answer);
    matches!(answer.trim(), "y" | "Y" | "yes")
}

/// Whether several things are chosen one at a time: on a terminal, when
/// `--yes` has not answered for all of them.
fn one_at_a_time(count: usize, yes: bool) -> bool {
    count > 1 && !yes && std::io::stdin().is_terminal()
}

/// Install `ready` as `name`, taken from `origin`.
pub(crate) fn take(ready: &Ready, name: Option<String>, origin: Origin) -> Result<(), String> {
    ready.install(name, false, Some(origin)).map_err(|e| {
        if e.contains("with other contents") {
            format!(
                "{e}\nThe repository changed {} without raising `version` in its app.toml, so this machine keeps the {} it has.",
                ready.id,
                ready.version()
            )
        } else {
            e
        }
    })
}

/// `dream app install URL[#REF] [--app NAME]... [--all] [--yes] [--name NAME]`.
pub(crate) fn install(
    spec: &str,
    names: &[String],
    all: bool,
    yes: bool,
    name: Option<String>,
) -> Result<(), String> {
    let (url, reference) = address(spec)?;
    if name.is_some() && (all || names.len() > 1) {
        return Err("--name names one app: give it with one --app".into());
    }
    let checkout = fetch(&url, reference.as_deref())?;
    let found = find(&checkout.dir);
    // Several apps and no choice made: on a terminal, each is offered.
    let offered = !all && names.is_empty() && one_at_a_time(found.len(), yes);
    let mut picked = if offered {
        found.clone()
    } else {
        choose(&found, names, all)?
    };
    // Listed from the manifests alone. Checking an app builds it and
    // draws it from its fixtures, which runs a process app's program:
    // none of that happens before the user has agreed.
    println!(
        "{url} at {}{}:",
        short(&checkout.rev),
        reference
            .as_deref()
            .map(|r| format!(" ({r})"))
            .unwrap_or_default()
    );
    let listed = |f: &Found| -> Result<String, String> {
        let dir = checkout.dir.join(&f.path);
        Ok(format!(
            "{}\n{}\n{}",
            f.line(),
            asks(&manifest_in(&dir)?),
            crate::verify::summary(&dir)
        ))
    };
    if offered || one_at_a_time(picked.len(), yes) {
        // The user's choice, app by app.
        let mut wanted = Vec::new();
        for f in picked {
            println!("{}", listed(&f)?);
            if asked(&format!("Install {}?", f.id)) {
                wanted.push(f);
            }
        }
        if wanted.is_empty() {
            return Err("nothing was installed".into());
        }
        picked = wanted;
    } else {
        for f in &picked {
            println!("{}", listed(f)?);
        }
        agree("Install it?", yes)?;
    }
    let mut problems = Vec::new();
    for f in &picked {
        if let Err(e) = own_name(&f.id, &url) {
            problems.push(e);
            continue;
        }
        let origin = Origin {
            url: url.clone(),
            rev: checkout.rev.clone(),
            path: f.path.clone(),
            follows: reference.clone(),
            registry: None,
        };
        let dir = checkout.dir.join(&f.path);
        let done = prepare(&dir.display().to_string())
            .map_err(|e| format!("it does not pass the check:\n{e}"))
            .and_then(|r| take(&r, name.clone(), origin));
        if let Err(e) = done {
            problems.push(format!("{}: {e}", f.id));
        }
    }
    if problems.is_empty() {
        say("`dream app update` takes what the repository changes later".to_owned());
        Ok(())
    } else {
        Err(problems.join("\n"))
    }
}

/// An installed app that came from a repository.
struct Followed {
    name: String,
    id: String,
    version: String,
    sha256: String,
    origin: Origin,
}

/// Every installed app whose last install from a repository is on
/// record, and the names of the installed apps that have none.
fn followed(config: &Path) -> (Vec<Followed>, Vec<String>) {
    let reg = crate::installed::registry();
    // What the environment's lock says of each app: where one that came
    // with the environment from another machine was fetched from.
    let lock = environment::lock::Lock::read(config).and_then(Result::ok);
    let (mut from, mut rest) = (Vec::new(), Vec::new());
    for (name, _) in crate::installed::installed(config) {
        let history = reg.installed(&name);
        let package = config.join(crate::installed::package_rel(&name));
        let Ok(bytes) = std::fs::read(&package) else {
            rest.push(name);
            continue;
        };
        let sha256 = app_package::sha256_hex(&bytes);
        let locked = lock.as_ref().and_then(|l| {
            l.entries
                .iter()
                .find(|e| e.kind == "app" && e.name == name && e.sha256 == sha256)
        });
        let origin = history
            .iter()
            .rev()
            .find_map(|i| i.from.clone())
            .or_else(|| {
                let e = locked?;
                match app_registry::Source::parse(&e.source).ok()? {
                    app_registry::Source::Git { url, rev } => Some(Origin {
                        url,
                        rev,
                        path: e.path.clone().unwrap_or_default(),
                        follows: e.follows.clone(),
                        registry: None,
                    }),
                    _ => None,
                }
            });
        // Its id and version: as it was installed here, else as the lock
        // names the package that arrived.
        let known = history
            .last()
            .map(|now| (now.id.clone(), now.version.clone()))
            .or_else(|| locked.and_then(|e| Some((e.id.clone()?, e.version.clone()?))));
        match (origin, known) {
            (Some(origin), Some((id, version))) => from.push(Followed {
                id,
                version,
                sha256,
                origin,
                name,
            }),
            _ => rest.push(name),
        }
    }
    (from, rest)
}

/// `dream app update [NAME...] [--dry-run] [--yes]`: fetch the repository
/// each app was installed from, at the branch it follows, and install
/// what changed.
pub fn update(args: &[String]) -> Result<(), String> {
    let (mut names, mut dry, mut yes) = (Vec::new(), false, false);
    for a in args {
        match a.as_str() {
            "--dry-run" => dry = true,
            "--yes" => yes = true,
            n if !n.starts_with('-') => names.push(n.to_owned()),
            _ => return Err(USAGE.into()),
        }
    }
    let config = workspace_config::config_dir()
        .ok_or("cannot determine the configuration directory (HOME unset)")?;
    let (mut apps, rest) = followed(&config);
    for n in &names {
        if rest.contains(n) {
            return Err(format!(
                "{n} was not installed from a repository, so there is nothing to follow (`dream app info {n}` says where it is from)"
            ));
        }
        if !apps.iter().any(|a| &a.name == n) {
            return Err(format!("{n} is not installed (see `dream app list`)"));
        }
    }
    if !names.is_empty() {
        apps.retain(|a| names.contains(&a.name));
    }
    if apps.is_empty() {
        println!(
            "no installed app comes from a repository; `dream app install URL` installs one that does"
        );
        return Ok(());
    }
    // An app installed by its entry in the registry follows the registry:
    // the newest version listed there, at the commit and with the package
    // the registry names.
    let mut listed: BTreeMap<String, String> = BTreeMap::new();
    for a in &mut apps {
        let Some(url) = a.origin.registry.clone() else {
            continue;
        };
        if let Some(r) = crate::registry::newer(&url, &a.id, &a.version) {
            listed.insert(a.name.clone(), r.sha256.clone());
            a.origin.url = r.source;
            a.origin.path = r.path;
            a.origin.follows = Some(r.commit);
        }
    }
    // One fetch for each repository and branch.
    let mut groups: BTreeMap<(String, Option<String>), Vec<Followed>> = BTreeMap::new();
    for a in apps {
        groups
            .entry((a.origin.url.clone(), a.origin.follows.clone()))
            .or_default()
            .push(a);
    }
    let mut problems = Vec::new();
    let mut checkouts = Vec::new();
    let mut newer = Vec::new();
    for ((url, follows), apps) in groups {
        let checkout = match fetch(&url, follows.as_deref()) {
            Ok(c) => c,
            Err(e) => {
                problems.push(e);
                continue;
            }
        };
        for a in apps {
            let dir = checkout.dir.join(&a.origin.path);
            if !dir.join(app_package::MANIFEST).is_file() {
                problems.push(format!(
                    "{}: {url} no longer has an app in `{}`",
                    a.name,
                    if a.origin.path.is_empty() {
                        "."
                    } else {
                        &a.origin.path
                    }
                ));
                continue;
            }
            // Compared by its files alone: the app is built and drawn
            // only once the user has agreed to install it.
            let read = manifest_in(&dir).and_then(|text| {
                let packed = app_package::pack(&dir)?;
                Ok((text, packed.sha256))
            });
            let (text, sha256) = match read {
                Ok(r) => r,
                Err(e) => {
                    problems.push(format!("{}: {e}", a.name));
                    continue;
                }
            };
            let table = text.parse::<toml::Table>().unwrap_or_default();
            let value = |key: &str| {
                table
                    .get(key)
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_owned()
            };
            if value("id") != a.id {
                problems.push(format!(
                    "{}: {url} now has {} there, not {}",
                    a.name,
                    shown(&value("id")),
                    a.id
                ));
            } else if listed.get(&a.name).is_some_and(|want| want != &sha256) {
                problems.push(format!(
                    "{}: the package at {} of {url} has sha256 {sha256}, and the registry lists {}: it is not the package that was listed",
                    a.name,
                    short(&checkout.rev),
                    listed[&a.name]
                ));
            } else if sha256 == a.sha256 {
                println!("{} {} is up to date", a.name, a.version);
            } else {
                let origin = Origin {
                    rev: checkout.rev.clone(),
                    ..a.origin.clone()
                };
                newer.push((a, dir, value("version"), text, origin));
            }
        }
        checkouts.push(checkout);
    }
    let each = !dry && one_at_a_time(newer.len(), yes);
    let mut wanted = Vec::new();
    for (a, dir, version, text, origin) in newer {
        let now = Asks::of(&text);
        // What changed since the version installed, then all it asks for.
        let changed = installed_manifest(&config, &a.name)
            .map(|old| format!("{}\n", now.since(&Asks::of(&old))))
            .unwrap_or_default();
        println!(
            "{}  {} to {}  ({} at {})\n{changed}{}\n{}",
            a.name,
            a.version,
            shown(&version),
            origin.url,
            short(&origin.rev),
            now.lines(),
            crate::verify::summary(&dir)
        );
        if !each || asked(&format!("Install {} {version}?", a.name)) {
            wanted.push((a, dir, origin));
        }
    }
    if !wanted.is_empty() && !dry {
        if !each {
            agree("Install it?", yes)?;
        }
        for (a, dir, origin) in wanted {
            let done = prepare(&dir.display().to_string())
                .map_err(|e| format!("what {} has now does not pass the check:\n{e}", origin.url))
                .and_then(|r| take(&r, Some(a.name.clone()), origin));
            if let Err(e) = done {
                problems.push(format!("{}: {e}", a.name));
            }
        }
    }
    drop(checkouts);
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_manifest_asks_for_is_read_and_printed_without_control_characters() {
        let asks = Asks::of(
            "title = \"x\"\ncapabilities = [\"net.fetch\", \"terminal.*\", \"bad\\u001b[2Jname\"]\n\
             [net]\nhosts = [\"api.example.com\"]\n\
             [web]\nallow = [\"https://docs.example.com\"]\n",
        );
        assert!(asks.types() && !asks.every_pane);
        let lines = asks.lines();
        for want in [
            "types     into the panes it is given (terminal.input)",
            "reaches   api.example.com",
            "pages     of its own, and of https://docs.example.com",
            "bad?[2Jname",
        ] {
            assert!(lines.contains(want), "{want}: {lines}");
        }
        assert!(!lines.contains('\u{1b}'));
        assert_eq!(shown("a\u{1b}[31mb\n"), "a?[31mb?");
    }

    #[test]
    fn dreamer_names_come_only_from_dreamer_s_repositories() {
        for own in [
            "https://github.com/probablyrobot/dreamer",
            "https://github.com/probablyrobot/dreamer.git",
            "git@github.com:probablyrobot/dreamer.git",
            "ssh://git@github.com/ProbablyRobot/dreamer/",
        ] {
            assert_eq!(own_name("dreamer.usage", own), Ok(()), "{own}");
        }
        for other in [
            "https://github.com/someone/dreamer",
            "https://github.com/probablyrobot/dreamer-fork",
            "https://example.com/github.com/probablyrobot/dreamer",
            "file:///srv/apps",
        ] {
            assert!(own_name("dreamer.usage", other).is_err(), "{other}");
            assert_eq!(own_name("me.usage", other), Ok(()));
        }
    }

    #[test]
    fn an_address_is_told_from_a_folder_a_package_and_an_id() {
        for yes in [
            "https://git.example/me/apps.git",
            "git+https://git.example/me/apps.git#main",
            "ssh://git@git.example/me/apps.git",
            "git@git.example:me/apps.git",
            "file:///srv/apps",
        ] {
            assert!(is_repository(yes), "{yes}");
        }
        for no in [
            "apps/fx",
            "./fx",
            "local.fx",
            "local.fx@0.2.1",
            "fx.dreamerapp",
        ] {
            assert!(!is_repository(no), "{no}");
        }
    }

    #[test]
    fn only_addresses_git_fetches_safely_are_taken() {
        assert_eq!(
            address("git+https://git.example/me/apps.git#v1.2"),
            Ok((
                "https://git.example/me/apps.git".into(),
                Some("v1.2".into())
            ))
        );
        assert_eq!(
            address("git@git.example:me/apps.git"),
            Ok(("git@git.example:me/apps.git".into(), None))
        );
        // A transport that runs a command, an option in place of an
        // address or a branch, and an address anyone could answer for.
        for bad in [
            "ext::sh -c id",
            "ext://sh",
            "-u@host:path",
            "https://git.example/a.git#--upload-pack=id",
            "https://git.example/a b.git",
            "https://git.example/a.git#",
        ] {
            assert!(address(bad).is_err(), "{bad}");
        }
        let why = address("http://git.example/a.git").expect_err("plain http");
        assert!(why.contains("not encrypted"), "{why}");
    }

    #[test]
    fn apps_are_chosen_by_folder_or_id_and_several_must_be_named() {
        let app = |path: &str, id: &str| Found {
            path: path.into(),
            id: id.into(),
            version: "0.1.0".into(),
            title: String::new(),
        };
        let found = [app("fx", "me.fx"), app("tools/news", "me.fx-news")];
        let pick = |names: &[&str], all| {
            let names: Vec<String> = names.iter().map(|n| (*n).to_owned()).collect();
            choose(&found, &names, all).map(|p| p.into_iter().map(|f| f.id).collect::<Vec<_>>())
        };
        assert_eq!(pick(&["fx"], false), Ok(vec!["me.fx".to_owned()]));
        assert_eq!(pick(&["news"], false), Ok(vec!["me.fx-news".to_owned()]));
        assert_eq!(
            pick(&["tools/news/"], false),
            Ok(vec!["me.fx-news".to_owned()])
        );
        assert_eq!(pick(&["me.fx-news", "fx"], false).map(|p| p.len()), Ok(2));
        assert_eq!(pick(&[], true).map(|p| p.len()), Ok(2));
        let why = pick(&[], false).expect_err("two apps");
        assert!(
            why.contains("--app NAME") && why.contains("me.fx-news"),
            "{why}"
        );
        assert!(pick(&["nope"], false).is_err());
        assert_eq!(
            choose(&found[..1], &[], false).map(|p| p.len()),
            Ok(1),
            "the only app needs no name"
        );
        assert!(choose(&[], &[], true).is_err());
    }
}
