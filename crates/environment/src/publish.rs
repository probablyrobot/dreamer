//! Sending the environment to a remote, and taking saves from it.
//!
//! The remote is the user's: a repository they made, reached with their
//! own git and its credentials. Dreamer passes nothing and stores
//! nothing. Before anything is sent, the publish check reads every save
//! that would leave the machine and stops when one holds what should not:
//! a private file, a path under the home directory, a host from
//! `hosts.yaml`, or something shaped like a key or token.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::{Change, Environment, Kind, Problem, Save, Saved, What, git, scratch_dir};

/// The remote Dreamer publishes to.
pub const REMOTE: &str = "origin";

/// Private files: kept out by the ignore list, and stopped by the
/// publish check when a save holds one anyway (committed by hand).
const PRIVATE: &[&str] = &["hosts.yaml", "memory", "local"];

/// Files larger than this are not read by the check (packages and
/// images, not something a person typed a secret into).
const LARGEST_READ: usize = 1024 * 1024;

/// What the check looks for besides the shapes of keys: what is private
/// to this machine and its user.
#[derive(Debug, Clone, Default)]
pub struct Private {
    /// The home directory.
    pub home: Option<PathBuf>,
    /// The hosts of `hosts.yaml`: what each profile connects to.
    pub hosts: Vec<String>,
}

impl Private {
    /// What is private on this machine: `$HOME`, and the destinations in
    /// `dir`'s `hosts.yaml` (nothing when it does not read).
    pub fn of(dir: &Path) -> Private {
        let path = dir.join("hosts.yaml");
        let hosts = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| workspace_config::hosts::parse_hosts(&t, Some(&path)).ok())
            .unwrap_or_default()
            .into_iter()
            .flat_map(|h| host_names(&h.destination))
            .collect();
        Private {
            home: std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|h| h.is_absolute() && h.components().count() > 1),
            hosts,
        }
    }
}

/// The names in an SSH destination that say where it is: the host of
/// `user@host`, `host:port` or `ssh://user@host:port/`. A bare word with
/// no dot (an alias from the SSH configuration) counts when it is long
/// enough not to be an ordinary word.
fn host_names(destination: &str) -> Vec<String> {
    let d = destination
        .trim()
        .strip_prefix("ssh://")
        .unwrap_or(destination.trim());
    let d = d.split('/').next().unwrap_or(d);
    let d = d.rsplit('@').next().unwrap_or(d);
    let host = if let Some(v6) = d.strip_prefix('[') {
        v6.split(']').next().unwrap_or(v6)
    } else {
        d.split(':').next().unwrap_or(d)
    };
    if host.len() >= 4 && host != "localhost" {
        vec![host.to_owned()]
    } else {
        Vec::new()
    }
}

/// One thing the publish check stops on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    /// Relative to the configuration directory.
    pub path: String,
    /// The line, from 1; `None` for a finding about the file itself.
    pub line: Option<usize>,
    /// The save that holds it, when that is not the newest one: it would
    /// still be sent, as history.
    pub save: Option<String>,
    pub what: String,
}

impl std::fmt::Display for Finding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.path)?;
        if let Some(l) = self.line {
            write!(f, ":{l}")?;
        }
        write!(f, ": {}", self.what)?;
        if let Some(s) = &self.save {
            write!(f, " (in save {s}, which would be sent as history)")?;
        }
        Ok(())
    }
}

fn word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// What kind of token `w` (a run of letters, digits, `_` and `-`) is
/// shaped like, if any.
fn token_shape(w: &str) -> Option<&'static str> {
    let alnum = |s: &str| s.chars().all(|c| c.is_ascii_alphanumeric());
    for p in ["ghp_", "gho_", "ghu_", "ghs_", "ghr_"] {
        if w.strip_prefix(p).is_some_and(|r| r.len() >= 36 && alnum(r)) {
            return Some("a GitHub token");
        }
    }
    if w.strip_prefix("github_pat_").is_some_and(|r| r.len() >= 30) {
        return Some("a GitHub token");
    }
    if w.strip_prefix("sk-")
        .is_some_and(|r| r.len() >= 20 && r.chars().any(|c| c.is_ascii_digit()))
    {
        return Some("an API key (sk-...)");
    }
    for p in ["AKIA", "ASIA"] {
        if w.len() == 20
            && w.strip_prefix(p).is_some_and(|r| {
                r.chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
            })
        {
            return Some("an AWS access key");
        }
    }
    for p in ["xoxb-", "xoxp-", "xoxa-", "xoxs-"] {
        if w.strip_prefix(p).is_some_and(|r| r.len() >= 20) {
            return Some("a Slack token");
        }
    }
    None
}

/// Bits per character of `s`, by how often each character occurs.
fn entropy(s: &str) -> f64 {
    let mut counts = std::collections::HashMap::new();
    for c in s.chars() {
        *counts.entry(c).or_insert(0usize) += 1;
    }
    let n = s.chars().count() as f64;
    counts
        .values()
        .map(|c| {
            let p = *c as f64 / n;
            -p * p.log2()
        })
        .sum()
}

/// Whether `line` assigns a long, random-looking value to a key named
/// like a secret (`token: ...`, `"api_key": "..."`, `password = ...`).
/// A key that names where the secret is (`token_env`, `key_file`) and a
/// value that points elsewhere (`env:NAME`, `${env:NAME}`) are not.
fn secret_assignment(line: &str) -> bool {
    let Some((key, value)) = line.split_once([':', '=']) else {
        return false;
    };
    let key = key
        .trim()
        .trim_start_matches("- ")
        .trim_matches(['"', '\''])
        .to_ascii_lowercase()
        .replace('-', "_");
    if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return false;
    }
    let named = [
        "token",
        "secret",
        "password",
        "passwd",
        "api_key",
        "apikey",
        "access_key",
        "private_key",
        "credential",
    ]
    .iter()
    .any(|n| key.contains(n));
    let elsewhere = [
        "_env", "_file", "_path", "_command", "_cmd", "_name", "_url",
    ]
    .iter()
    .any(|s| key.ends_with(s));
    if !named || elsewhere {
        return false;
    }
    let value = value.trim().trim_end_matches(',').trim_matches(['"', '\'']);
    if value.len() < 20
        || value.contains(char::is_whitespace)
        || ["$", "env:", "keychain", "file:", "<", "{"]
            .iter()
            .any(|p| value.starts_with(p))
    {
        return false;
    }
    let classes = [
        value.chars().any(|c| c.is_ascii_lowercase()),
        value.chars().any(|c| c.is_ascii_uppercase()),
        value.chars().any(|c| c.is_ascii_digit()),
    ]
    .iter()
    .filter(|b| **b)
    .count();
    classes >= 2 && entropy(value) >= 3.5
}

/// Whether `needle` is in `line` as a whole name: not inside a longer
/// run of the characters `inside` allows.
fn whole(line: &str, needle: &str, inside: impl Fn(char) -> bool) -> bool {
    let mut from = 0;
    while let Some(at) = line[from..].find(needle) {
        let start = from + at;
        let end = start + needle.len();
        let before = line[..start].chars().next_back();
        let after = line[end..].chars().next();
        if !before.is_some_and(&inside) && !after.is_some_and(&inside) {
            return true;
        }
        from = end;
    }
    false
}

/// What the check stops on in one file's text: (line, what).
pub fn scan(text: &str, private: &Private) -> Vec<(usize, String)> {
    let home = private
        .home
        .as_ref()
        .map(|h| h.display().to_string())
        .filter(|h| h.len() > 1);
    let mut found = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let mut say = |what: String| found.push((i + 1, what));
        if line.contains("-----BEGIN ") && line.contains("PRIVATE KEY-----") {
            say("a private key".into());
            continue;
        }
        if let Some(shape) = line.split(|c| !word(c)).find_map(token_shape) {
            say(format!("looks like {shape}"));
            continue;
        }
        if secret_assignment(line) {
            say("a value that looks like a secret, in the file itself; name an environment variable instead".into());
            continue;
        }
        if let Some(h) = &home
            && whole(line, h, |c| {
                c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.'
            })
        {
            say(format!(
                "a path under your home directory ({h}); write `~` instead, or keep it in local/"
            ));
            continue;
        }
        if let Some(host) = private.hosts.iter().find(|host| {
            whole(line, host, |c| {
                c.is_ascii_alphanumeric() || c == '-' || c == '.'
            })
        }) {
            say(format!(
                "the host `{host}` from hosts.yaml, which is private"
            ));
        }
    }
    found
}

/// The result of [`Environment::publish`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Published {
    /// Sent: how many saves, and where.
    Sent { saves: usize, url: String },
    /// The remote already had every save.
    UpToDate { url: String },
    /// `origin` is another repository; nothing was changed. Asking again
    /// with `replace` sets it.
    OtherRemote { now: String },
    /// The check stopped it; nothing was sent.
    Stopped(Vec<Finding>),
}

/// The result of [`Environment::pull`].
#[derive(Debug, Clone, Serialize)]
pub struct Pulled {
    /// What was there before, saved first; `None` when nothing had
    /// changed since the last save.
    pub saved_before: Option<Save>,
    /// The save the environment is at now; `None` on a dry run.
    pub now: Option<Save>,
    /// How many saves came from the remote.
    pub saves: usize,
    pub changes: Vec<Change>,
}

impl Environment {
    /// The branch that is checked out.
    fn branch(&self) -> Result<String, String> {
        Ok(self
            .git
            .run(&["symbolic-ref", "--short", "HEAD"])?
            .trim()
            .to_owned())
    }

    /// Where `origin` points, if it is set.
    pub fn remote(&self) -> Result<Option<String>, String> {
        Ok(self
            .git
            .ask(&["remote", "get-url", REMOTE])?
            .map(|u| u.trim().to_owned())
            .filter(|u| !u.is_empty()))
    }

    /// The saves the remote does not have, newest first.
    fn outgoing(&self) -> Result<Vec<String>, String> {
        if self
            .git
            .ask(&["rev-parse", "--verify", "-q", "HEAD"])?
            .is_none()
        {
            return Ok(Vec::new());
        }
        let remotes = format!("--remotes={REMOTE}");
        Ok(self
            .git
            .run(&["rev-list", "HEAD", "--not", &remotes])?
            .lines()
            .map(str::to_owned)
            .collect())
    }

    /// The publish check: everything in the saves that would leave the
    /// machine that should not. `allow` are the files let through as
    /// they are (`[publish] allow` in `env.toml`).
    pub fn publish_check(
        &self,
        private: &Private,
        allow: &[String],
    ) -> Result<Vec<Finding>, String> {
        let commits = self.outgoing()?;
        let mut findings: Vec<Finding> = Vec::new();
        let mut read: HashSet<String> = HashSet::new();
        for (n, commit) in commits.iter().enumerate() {
            let short = || -> Result<Option<String>, String> {
                if n == 0 {
                    return Ok(None);
                }
                Ok(Some(
                    self.git
                        .run(&["rev-parse", "--short", commit])?
                        .trim()
                        .to_owned(),
                ))
            };
            // What the save added or changed, against each parent.
            let changed = self.git.run(&[
                "diff-tree",
                "--no-commit-id",
                "--root",
                "-r",
                "-m",
                "-z",
                "--name-only",
                "--diff-filter=AM",
                commit,
            ])?;
            let mut paths: Vec<&str> = changed.split('\0').filter(|p| !p.is_empty()).collect();
            paths.sort_unstable();
            paths.dedup();
            for path in paths {
                if allow.iter().any(|a| a == path) {
                    continue;
                }
                let first = path.split('/').next().unwrap_or(path);
                if PRIVATE.contains(&first) {
                    if !findings.iter().any(|f| f.path == path && f.line.is_none()) {
                        findings.push(Finding {
                            path: path.to_owned(),
                            line: None,
                            save: short()?,
                            what: "a private file that is never versioned; take it out with `git rm --cached`".into(),
                        });
                    }
                    continue;
                }
                let spec = format!("{commit}:{path}");
                let Some(blob) = self.git.ask(&["rev-parse", "--verify", "-q", &spec])? else {
                    continue;
                };
                if !read.insert(blob.trim().to_owned()) {
                    continue;
                }
                let out = self.git.output(&["cat-file", "blob", blob.trim()])?;
                if !out.status.success() || out.stdout.len() > LARGEST_READ {
                    continue;
                }
                let Ok(text) = String::from_utf8(out.stdout) else {
                    continue;
                };
                let save = short()?;
                for (line, what) in scan(&text, private) {
                    if findings
                        .iter()
                        .any(|f| f.path == path && f.what == what && f.line == Some(line))
                    {
                        continue;
                    }
                    findings.push(Finding {
                        path: path.to_owned(),
                        line: Some(line),
                        save: save.clone(),
                        what,
                    });
                }
            }
        }
        Ok(findings)
    }

    /// The save before `save`, by its short name; `None` for the first.
    pub fn save_before(&self, save: &str) -> Option<String> {
        self.git
            .ask(&[
                "rev-parse",
                "--short",
                "--verify",
                "-q",
                &format!("{save}^"),
            ])
            .ok()
            .flatten()
            .map(|s| s.trim().to_owned())
    }

    /// git for a command that talks to the remote: it may ask the user
    /// (a passphrase, a credential helper's prompt), since the user is
    /// the one running it.
    fn remote_command(&self, args: &[&str]) -> Result<std::process::Output, String> {
        let mut c = self.git.command();
        c.env_remove("GIT_TERMINAL_PROMPT");
        // What a test sets wins over that.
        for (k, v) in &self.git.env {
            c.env(k, v);
        }
        c.args(args).output().map_err(|e| format!("git: {e}"))
    }

    /// Send the saves the remote lacks, after the check. `findings` are
    /// what the caller's check found: with any, nothing is sent.
    pub fn push(&self, findings: Vec<Finding>) -> Result<Published, String> {
        if let Some(b) = self.blocked()? {
            return Err(b.to_string());
        }
        let url = self.remote()?.ok_or(
            "this environment has no remote yet: `dream env publish URL` sets one and sends it",
        )?;
        if !findings.is_empty() {
            return Ok(Published::Stopped(findings));
        }
        let saves = self.outgoing()?.len();
        let branch = self.branch()?;
        let out = self.remote_command(&["push", "-u", REMOTE, &branch])?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            if err.contains("[rejected]")
                || err.contains("non-fast-forward")
                || err.contains("fetch first")
            {
                return Err(format!(
                    "{url} has saves this machine does not: take them with `dream env pull`, then push again; nothing was sent"
                ));
            }
            return Err(git::failure(&["push"], &out));
        }
        Ok(if saves == 0 {
            Published::UpToDate { url }
        } else {
            Published::Sent { saves, url }
        })
    }

    /// Point `origin` at `url` and send the saves. An `origin` that is
    /// another repository is left alone unless `replace`.
    pub fn publish(
        &self,
        url: &str,
        replace: bool,
        check: &dyn Fn(&Environment) -> Result<Vec<Finding>, String>,
    ) -> Result<Published, String> {
        if let Some(b) = self.blocked()? {
            return Err(b.to_string());
        }
        match self.remote()? {
            Some(now) if now == url => {}
            Some(now) if !replace => return Ok(Published::OtherRemote { now }),
            Some(_) => {
                self.git.run(&["remote", "set-url", REMOTE, url])?;
                // What was fetched from the other repository says
                // nothing about this one.
                let refs = self.git.run(&[
                    "for-each-ref",
                    "--format=%(refname)",
                    &format!("refs/remotes/{REMOTE}"),
                ])?;
                for r in refs.lines().filter(|r| !r.is_empty()) {
                    self.git.run(&["update-ref", "-d", r])?;
                }
            }
            None => {
                self.git.run(&["remote", "add", REMOTE, url])?;
            }
        }
        // Everything is checked the first time: nothing is on the remote.
        self.push(check(self)?)
    }

    /// Tracked files of `commit` that the ignore list now keeps out and
    /// that exist here: taking the commit would overwrite this machine's
    /// own copies.
    pub(crate) fn clashing(&self, commit: &str) -> Result<Vec<String>, String> {
        let in_rev = self
            .git
            .run(&["ls-tree", "-r", "-z", "--name-only", commit])?;
        Ok(in_rev
            .split('\0')
            .filter(|p| !p.is_empty())
            .filter(|p| {
                self.git.dir.join(p).exists()
                    && self
                        .git
                        .ask(&["check-ignore", "-q", "--no-index", "--", p])
                        .ok()
                        .flatten()
                        .is_some()
            })
            .map(str::to_owned)
            .collect())
    }

    /// Take the remote's saves. What is here is saved first; the result
    /// (the remote's saves merged with this machine's) is checked in a
    /// scratch directory with `check` before a file changes. A conflict,
    /// or a result that does not validate, changes nothing. With
    /// `dry_run`, only report what would change.
    pub fn pull(
        &self,
        check: &dyn Fn(&Path) -> Vec<Problem>,
        dry_run: bool,
    ) -> Result<Option<Pulled>, String> {
        if let Some(b) = self.blocked()? {
            return Err(b.to_string());
        }
        let url = self.remote()?.ok_or(
            "this environment has no remote: `dream env publish URL` sets one, or add `origin` with git",
        )?;
        let fetched = self.remote_command(&["fetch", "-q", REMOTE])?;
        if !fetched.status.success() {
            return Err(git::failure(&["fetch"], &fetched));
        }
        let branch = self.branch()?;
        let theirs_ref = format!("refs/remotes/{REMOTE}/{branch}");
        let Some(theirs) = self
            .git
            .ask(&[
                "rev-parse",
                "--verify",
                "-q",
                &format!("{theirs_ref}^{{commit}}"),
            ])?
            .map(|s| s.trim().to_owned())
        else {
            return Err(format!(
                "{url} has no saves on `{branch}` yet: `dream env push` sends this machine's"
            ));
        };
        let has_head = self.resolve(None)?.is_some();
        if has_head
            && self
                .git
                .ask(&["merge-base", "--is-ancestor", &theirs, "HEAD"])?
                .is_some()
        {
            return Ok(None);
        }
        let clashing = self.clashing(&theirs)?;
        if !clashing.is_empty() {
            return Err(format!(
                "the remote's saves hold files that are kept out of the environment here ({}); \
                 taking them would overwrite this machine's copies, so nothing was changed",
                clashing.join(", ")
            ));
        }
        let saved_before = if dry_run {
            None
        } else {
            match self.save(Some("Before pulling"), &[], true)? {
                Saved::Saved { save, .. } => Some(save),
                Saved::Nothing => None,
            }
        };
        let ours = self.resolve(None)?;
        // The merged files, worked out without touching any file here.
        let tree = match &ours {
            None => theirs.clone(),
            Some(ours) => {
                let out = self.git.output(&[
                    "merge-tree",
                    "--write-tree",
                    "--name-only",
                    ours,
                    &theirs,
                ])?;
                let text = String::from_utf8_lossy(&out.stdout).into_owned();
                let mut lines = text.lines();
                let tree = lines.next().unwrap_or_default().trim().to_owned();
                match out.status.code() {
                    Some(0) if !tree.is_empty() => tree,
                    Some(1) => {
                        let files: Vec<&str> = lines.take_while(|l| !l.trim().is_empty()).collect();
                        return Err(format!(
                            "this machine's saves and the remote's both changed the same lines of: {}\n\
                             nothing was changed. Merge them with git (`git -C {} merge {REMOTE}/{branch}`), \
                             or bring one side's file back with `dream env restore`, then pull again",
                            files.join(", "),
                            self.git.dir.display()
                        ));
                    }
                    _ => {
                        let err = String::from_utf8_lossy(&out.stderr);
                        if err.contains("unknown option") || err.contains("usage:") {
                            return Err(
                                "`dream env pull` needs git 2.38 or later to merge without touching your files; \
                                 nothing was changed"
                                    .into(),
                            );
                        }
                        return Err(git::failure(&["merge-tree"], &out));
                    }
                }
            }
        };

        let scratch = scratch_dir(&self.git.dir);
        let _ = std::fs::remove_dir_all(&scratch);
        std::fs::create_dir_all(&scratch).map_err(|e| format!("{}: {e}", scratch.display()))?;
        let problems = self.unpack(&tree, &scratch).map(|()| check(&scratch));
        let _ = std::fs::remove_dir_all(&scratch);
        let problems = problems?;
        if !problems.is_empty() {
            let mut e = String::from(
                "what the remote holds does not validate here, so nothing was changed:",
            );
            for p in problems {
                let file = p.file.strip_prefix(&scratch).unwrap_or(&p.file);
                e.push_str(&format!("\n  {}: {}", file.display(), p.message));
            }
            return Err(e);
        }

        let changes = match &ours {
            Some(ours) => self.tree_changes(ours, &tree)?,
            None => self.tree_changes(git::EMPTY_TREE, &tree)?,
        };
        let saves = match &ours {
            Some(ours) => self
                .git
                .run(&["rev-list", "--count", &format!("{ours}..{theirs}")])?
                .trim()
                .parse()
                .unwrap_or(0),
            None => self
                .git
                .run(&["rev-list", "--count", &theirs])?
                .trim()
                .parse()
                .unwrap_or(0),
        };
        if dry_run {
            return Ok(Some(Pulled {
                saved_before: None,
                now: None,
                saves,
                changes,
            }));
        }
        let merged = self.git.output(&[
            "merge",
            "-q",
            "--no-edit",
            "-m",
            &format!("Merge the saves from {url}"),
            &theirs,
        ])?;
        if !merged.status.success() {
            let why = git::failure(&["merge"], &merged);
            let _ = self.git.ask(&["merge", "--abort"]);
            return Err(format!("{why}\nnothing was changed"));
        }
        // Two locks merged hold both sides' lines: write it from the
        // files, in a save of its own.
        if !self.write_lock(None)?.is_empty() {
            self.save_only(
                &[crate::lock::FILE, ".gitattributes"],
                "Write env.lock after the merge",
            )?;
        }
        Ok(Some(Pulled {
            saved_before,
            now: self.head()?,
            saves,
            changes,
        }))
    }

    /// How the files change from tree `from` to tree `to`.
    fn tree_changes(&self, from: &str, to: &str) -> Result<Vec<Change>, String> {
        let out = self.git.run(&[
            "diff",
            "--name-status",
            "-z",
            "--no-renames",
            from,
            to,
            "--",
        ])?;
        let mut parts = out.split('\0').filter(|s| !s.is_empty());
        let mut changes = Vec::new();
        while let (Some(status), Some(path)) = (parts.next(), parts.next()) {
            changes.push(Change {
                path: path.to_owned(),
                kind: Kind::of(path),
                what: match status.as_bytes().first() {
                    Some(b'A') => What::Added,
                    Some(b'D') => What::Deleted,
                    _ => What::Modified,
                },
            });
        }
        changes.sort_by(|a, b| (a.kind, &a.path).cmp(&(b.kind, &b.path)));
        Ok(changes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn private() -> Private {
        Private {
            home: Some(PathBuf::from("/Users/sam")),
            hosts: host_names("sam@build.internal.example:2222"),
        }
    }

    fn whats(text: &str) -> Vec<(usize, String)> {
        scan(text, &private())
    }

    #[test]
    fn keys_and_tokens_are_found_by_their_shape() {
        // Made up here, in the shapes the real ones have.
        let gh = format!("ghp_{}", "a1B2".repeat(9));
        let pat = format!("github_pat_{}", "x9".repeat(20));
        let sk = format!("sk-{}", "ab12".repeat(8));
        let aws = format!("AKIA{}", "Q7".repeat(8));
        let text = format!(
            "name: ok\nkey: {gh}\nurl: https://x/?t={pat}\n  - {sk}\naws = \"{aws}\"\n-----BEGIN OPENSSH PRIVATE KEY-----\n"
        );
        let found = whats(&text);
        let lines: Vec<usize> = found.iter().map(|f| f.0).collect();
        assert_eq!(lines, [2, 3, 4, 5, 6], "{found:?}");
        assert!(found[0].1.contains("GitHub token"));
        assert!(found[3].1.contains("AWS"));
        assert_eq!(found[4].1, "a private key");
        // Words that only start like one.
        assert!(whats("sk-learn is a library\nskip: AKIAVIK\nghp_short\n").is_empty());
    }

    #[test]
    fn a_secret_is_a_random_value_under_a_secret_s_name() {
        for bad in [
            "token: 9fK2mQ7xLp0Zr4Tn8Vb3Wc6Yd1",
            "  api_key = \"Zx81kq0PLmw92nvB77aQx0e3\"",
            "\"client-secret\": \"aB3dE6gH9jK2mN5pQ8sT1vW4\",",
        ] {
            assert_eq!(whats(bad).len(), 1, "{bad}");
        }
        for fine in [
            "token_env: KOSMONAUT_TOKEN_FOR_THIS_MACHINE",
            "max_tokens: 4096",
            "key: env:ANTHROPIC_API_KEY_FOR_DREAMER",
            "password: ${env:SOME_LONG_VARIABLE_NAME_1}",
            "secret: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "description: the token is read from the environment variable",
            "token: short1A",
        ] {
            assert!(whats(fine).is_empty(), "{fine}: {:?}", whats(fine));
        }
    }

    #[test]
    fn home_paths_and_hosts_are_found_as_whole_names() {
        let found = whats(
            "cwd: /Users/sam/code\ncwd: ~/code\ncwd: /Users/samantha/code\nrun: ssh build.internal.example\nurl: https://xbuild.internal.example.org\n",
        );
        let lines: Vec<usize> = found.iter().map(|f| f.0).collect();
        assert_eq!(lines, [1, 4], "{found:?}");
        assert!(found[0].1.contains("home directory"));
        assert!(found[1].1.contains("`build.internal.example`"));
        assert_eq!(host_names("ssh://me@[fe80::1]:22/"), ["fe80::1"]);
        assert!(host_names("pi").is_empty());
        assert_eq!(host_names("devbox"), ["devbox"]);
    }
}
