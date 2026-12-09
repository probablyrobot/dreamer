//! `env.lock`: what the environment's files say runs here, by content.
//!
//! One line per thing, each a JSON object, sorted: every installed app
//! with its id, version, package hash and source, and every extension and
//! declared script, collector and filter with a hash of its content and
//! grant. The first line says the format and the Dreamer that wrote it.
//! `dream env save` writes the file; nobody edits it. The same files give
//! the same bytes, and the file is rewritten only when an entry changes,
//! so it does not churn in diffs.
//!
//! A line stands alone so that two machines' locks merge: git's `union`
//! driver (set in `.gitattributes`) keeps both sides' lines, a reader
//! accepts more than one line for a name, and the next save writes the
//! file again from the files.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::arrival;
use crate::{Environment, Problem};

/// The lock's name in the configuration directory.
pub const FILE: &str = "env.lock";
/// The line of `.gitattributes` that lets two locks merge.
pub const ATTRIBUTE: &str = "env.lock merge=union";
const ATTRIBUTES: &str = ".gitattributes";
const SCHEMA: u32 = 1;
const LOCAL: &str = "local";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Header {
    schema_version: u32,
    dreamer: String,
}

/// One thing the environment runs.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Entry {
    /// `app`, `collector`, `extension`, `filter` or `script`.
    pub kind: String,
    pub name: String,
    /// An app's id and version, from its package.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Of an app's package; of anything else, its file and its grant.
    pub sha256: String,
    /// `local`, `registry+URL` or `git+URL#REV`.
    pub source: String,
    /// The signature the source gave with an app's package, kept as read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    /// For an app from a git repository: its folder there, when it is
    /// not the root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// For an app from a git repository: the branch, tag or commit it was
    /// installed at, when one was named. `dream app update` fetches it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follows: Option<String>,
}

impl Entry {
    /// "app me.demo" or "script hello".
    fn title(&self) -> String {
        match &self.id {
            Some(id) => format!("{} {id}", self.kind),
            None => format!("{} {}", self.kind, self.name),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lock {
    /// The Dreamer that wrote it.
    pub dreamer: String,
    /// Sorted by kind, then name.
    pub entries: Vec<Entry>,
}

/// The value of `key` in the manifest `text` (`key = "value"`).
fn manifest_value(text: &str, key: &str) -> Option<String> {
    text.lines().map(str::trim).find_map(|l| {
        let (k, v) = l.split_once('=')?;
        (k.trim() == key).then(|| v.trim().trim_matches('"').to_owned())
    })
}

/// Where a package came from: its source, its signature if any, and for
/// a git repository the folder and the branch it follows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct From {
    pub source: String,
    pub signature: Option<String>,
    pub path: Option<String>,
    pub follows: Option<String>,
}

impl Lock {
    /// The lock the files of `config` give now. `source` says where the
    /// package installed under a name, of that id and hash, came from,
    /// when the registry knows.
    pub fn of(config: &Path, source: &dyn Fn(&str, &str, &str) -> Option<From>) -> Lock {
        let mut entries = Vec::new();
        for item in arrival::items(config) {
            if item.kind == arrival::Kind::App {
                continue;
            }
            entries.push(Entry {
                kind: item.kind.label().to_owned(),
                name: item.name,
                id: None,
                version: None,
                sha256: item.hash,
                source: LOCAL.to_owned(),
                signature: None,
                path: None,
                follows: None,
            });
        }
        for (name, bytes) in packages(config) {
            let manifest = app_package::entries(&bytes)
                .ok()
                .and_then(|es| es.into_iter().find(|e| e.path == "app.toml"))
                .map(|e| String::from_utf8_lossy(&e.data).into_owned())
                .unwrap_or_default();
            let id = manifest_value(&manifest, "id");
            let sha256 = app_package::sha256_hex(&bytes);
            let from = id
                .as_deref()
                .and_then(|id| source(&name, id, &sha256))
                .unwrap_or_else(|| From {
                    source: LOCAL.to_owned(),
                    ..From::default()
                });
            entries.push(Entry {
                kind: "app".to_owned(),
                name,
                id,
                version: manifest_value(&manifest, "version"),
                sha256,
                source: from.source,
                signature: from.signature,
                path: from.path,
                follows: from.follows,
            });
        }
        entries.sort();
        Lock {
            dreamer: env!("CARGO_PKG_VERSION").to_owned(),
            entries,
        }
    }

    /// The lock as its file holds it. Lines of a merge are all kept.
    pub fn parse(text: &str) -> Result<Lock, String> {
        let mut dreamer = String::new();
        let mut entries = Vec::new();
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let bad = |e: serde_json::Error| format!("{FILE}:{}: {e}", n + 1);
            if line.contains("\"schema_version\"") {
                let h: Header = serde_json::from_str(line).map_err(bad)?;
                if h.schema_version > SCHEMA {
                    return Err(format!(
                        "{FILE} is of format {}, which this Dreamer does not read (it reads up to {SCHEMA})",
                        h.schema_version
                    ));
                }
                dreamer = h.dreamer;
            } else {
                entries.push(serde_json::from_str::<Entry>(line).map_err(bad)?);
            }
        }
        entries.sort();
        entries.dedup();
        Ok(Lock { dreamer, entries })
    }

    /// The lock in `config`: `None` when there is none.
    pub fn read(config: &Path) -> Option<Result<Lock, String>> {
        let text = std::fs::read_to_string(config.join(FILE)).ok()?;
        Some(Lock::parse(&text))
    }

    pub fn render(&self) -> String {
        let mut out = line(&Header {
            schema_version: SCHEMA,
            dreamer: self.dreamer.clone(),
        });
        for e in &self.entries {
            out.push_str(&line(e));
        }
        out
    }

    /// What `new` has that this lock does not, in words: "app me.demo
    /// 0.1.0 → 0.2.0", "script hello changed", "extension probe added".
    pub fn differences(&self, new: &Lock) -> Vec<String> {
        let key = |e: &Entry| (e.kind.clone(), e.name.clone());
        let mut out = Vec::new();
        for e in &new.entries {
            let was: Vec<&Entry> = self.entries.iter().filter(|o| key(o) == key(e)).collect();
            if was.is_empty() {
                out.push(match &e.version {
                    Some(v) => format!("{} {v} added", e.title()),
                    None => format!("{} added", e.title()),
                });
            } else if !was.contains(&e) {
                let old = was[0];
                out.push(match (&old.version, &e.version) {
                    (Some(a), Some(b)) if a != b => format!("{} {a} → {b}", e.title()),
                    (_, Some(v)) => {
                        format!("{} {v}: another package of the same version", e.title())
                    }
                    _ => format!("{} changed", e.title()),
                });
            }
        }
        for o in &self.entries {
            if !new.entries.iter().any(|e| key(e) == key(o)) {
                out.push(format!("{} removed", o.title()));
            }
        }
        out.sort();
        out.dedup();
        out
    }
}

/// One line of the file: a JSON object and a newline.
fn line(v: &impl Serialize) -> String {
    let mut s = serde_json::to_string(v).unwrap_or_default();
    s.push('\n');
    s
}

/// Each package of `config`, by its installed name, in order.
fn packages(config: &Path) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<_> = std::fs::read_dir(config.join("packages"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "dreamerapp"))
        .collect();
    files.sort();
    files
        .into_iter()
        .filter_map(|p| {
            let name = p.file_stem()?.to_string_lossy().into_owned();
            Some((name, std::fs::read(&p).ok()?))
        })
        .collect()
}

/// Each package of `dir` against the hash its lock gives: a problem for
/// one whose bytes are not what was saved. A directory with no lock, or
/// a package the lock does not name, has nothing to check against.
pub fn verify_packages(dir: &Path) -> Vec<Problem> {
    let lock = match Lock::read(dir) {
        None => return Vec::new(),
        Some(Ok(lock)) => lock,
        Some(Err(message)) => {
            return vec![Problem {
                file: dir.join(FILE),
                message,
            }];
        }
    };
    let mut out = Vec::new();
    for (name, bytes) in packages(dir) {
        let wanted: Vec<&Entry> = lock
            .entries
            .iter()
            .filter(|e| e.kind == "app" && e.name == name)
            .collect();
        let has = app_package::sha256_hex(&bytes);
        if !wanted.is_empty() && !wanted.iter().any(|e| e.sha256 == has) {
            out.push(Problem {
                file: dir.join("packages").join(format!("{name}.dreamerapp")),
                message: format!(
                    "the package of {name} is not the one {FILE} names: it has sha256 {has}, the lock says {}",
                    wanted
                        .iter()
                        .map(|e| e.sha256.as_str())
                        .collect::<Vec<_>>()
                        .join(" or ")
                ),
            });
        }
    }
    out
}

impl Environment {
    fn source_of(name: &str, id: &str, sha256: &str) -> Option<From> {
        let registry = app_registry::Registry::new(platform::data_dir().join(app_registry::DIR));
        let line = registry
            .versions(id)
            .ok()
            .and_then(|all| all.into_iter().find(|v| v.sha256 == sha256));
        // The repository this install was taken from says more than the
        // version's line, which is written once: the same files may have
        // been added from a folder first.
        let taken = registry
            .installed(name)
            .into_iter()
            .rev()
            .find(|i| i.sha256 == sha256 && i.from.is_some())
            .and_then(|i| i.from);
        match (taken, line) {
            (Some(o), line) => Some(From {
                source: app_registry::Source::Git {
                    url: o.url,
                    rev: o.rev,
                }
                .to_string(),
                signature: line.and_then(|v| v.signature),
                path: Some(o.path).filter(|p| !p.is_empty()),
                follows: o.follows,
            }),
            (None, Some(v)) => Some(From {
                source: v.source,
                signature: v.signature,
                ..From::default()
            }),
            (None, None) => None,
        }
    }

    /// The lock the files give now. An app this machine's registry knows
    /// only as its own, and that the lock in the directory names as the
    /// same package from a git repository, keeps what the lock says: it
    /// came with the environment from the machine that fetched it.
    pub fn lock_now(&self) -> Lock {
        let mut now = Lock::of(&self.git.dir, &Self::source_of);
        if let Some(Ok(saved)) = Lock::read(&self.git.dir) {
            for e in now
                .entries
                .iter_mut()
                .filter(|e| e.kind == "app" && e.source == LOCAL)
            {
                let came = saved.entries.iter().find(|s| {
                    s.kind == "app"
                        && s.name == e.name
                        && s.sha256 == e.sha256
                        && s.source.starts_with("git+")
                });
                if let Some(s) = came {
                    e.source.clone_from(&s.source);
                    e.signature.clone_from(&s.signature);
                    e.path.clone_from(&s.path);
                    e.follows.clone_from(&s.follows);
                }
            }
        }
        now
    }

    /// The lock as save `rev` holds it; `None` when that save has none.
    pub fn lock_at(&self, rev: &str) -> Result<Option<Lock>, String> {
        match self.git.ask(&["show", &format!("{rev}:{FILE}")])? {
            Some(text) => Lock::parse(&text).map(Some),
            None => Ok(None),
        }
    }

    /// Write `env.lock` from the files when it is missing or an entry
    /// changed, and make sure git merges it by lines. With `only`, the
    /// paths a save is limited to, just the entries those paths decide
    /// are brought up to date: the rest of the lock keeps saying what the
    /// last save did, as the files it does not save do. The paths written.
    pub(crate) fn write_lock(&self, only: Option<&[&str]>) -> Result<Vec<&'static str>, String> {
        let dir = &self.git.dir;
        let mut now = self.lock_now();
        let mut wrote = Vec::new();
        let current = Lock::read(dir).and_then(Result::ok);
        if let (Some(only), Some(current)) = (only, &current) {
            let decided = |kind: &str| {
                only.iter().any(|p| match crate::Kind::of(p) {
                    crate::Kind::Apps => kind == "app",
                    crate::Kind::Extensions => kind == "extension",
                    crate::Kind::Scripts => ["script", "collector", "filter"].contains(&kind),
                    _ => false,
                })
            };
            now.entries.retain(|e| decided(&e.kind));
            now.entries.extend(
                current
                    .entries
                    .iter()
                    .filter(|e| !decided(&e.kind))
                    .cloned(),
            );
            now.entries.sort();
        }
        // The text too: a merge leaves both sides' lines, which parse to
        // the same entries and are written again as one.
        let stale = match &current {
            Some(c) => {
                c.entries != now.entries
                    || std::fs::read_to_string(dir.join(FILE))
                        .is_ok_and(|t| t.lines().count() != c.entries.len() + 1)
            }
            None => true,
        };
        if stale {
            crate::write_file(&dir.join(FILE), &now.render())?;
            wrote.push(FILE);
        }
        let attributes = dir.join(ATTRIBUTES);
        let text = std::fs::read_to_string(&attributes).unwrap_or_default();
        if !text.lines().any(|l| l.trim() == ATTRIBUTE) {
            let mut text = text;
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(ATTRIBUTE);
            text.push('\n');
            crate::write_file(&attributes, &text)?;
            wrote.push(ATTRIBUTES);
        }
        Ok(wrote)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(kind: &str, name: &str, version: Option<&str>, sha: &str) -> Entry {
        Entry {
            kind: kind.to_owned(),
            name: name.to_owned(),
            id: (kind == "app").then(|| format!("me.{name}")),
            version: version.map(str::to_owned),
            sha256: sha.to_owned(),
            source: LOCAL.to_owned(),
            signature: None,
            path: None,
            follows: None,
        }
    }

    #[test]
    fn a_lock_renders_a_line_each_and_reads_back() {
        let lock = Lock {
            dreamer: "1.2.3".into(),
            entries: vec![
                entry("app", "demo", Some("0.1.0"), "aa"),
                entry("script", "hello", None, "bb"),
            ],
        };
        let text = lock.render();
        assert_eq!(text.lines().count(), 3, "{text}");
        assert!(text.starts_with("{\"schema_version\":1,\"dreamer\":\"1.2.3\"}\n"));
        assert_eq!(Lock::parse(&text).expect("parse"), lock);
        // The same lock, the same bytes.
        assert_eq!(Lock::parse(&text).expect("parse").render(), text);
        // A source that is not this machine, with its signature.
        let line = r#"{"kind":"app","name":"demo","id":"me.demo","version":"1.0.0","sha256":"aa","source":"registry+https://apps.example/index","signature":"ed25519:c2ln"}"#;
        let from = Lock::parse(&format!(
            "{}{line}\n",
            &text[..text.find('\n').expect("header") + 1]
        ))
        .expect("parse");
        assert_eq!(from.entries[0].signature.as_deref(), Some("ed25519:c2ln"));
        assert!(
            from.render().ends_with(&format!("{line}\n")),
            "{}",
            from.render()
        );
    }

    #[test]
    fn a_merge_of_two_locks_reads_and_differences_are_in_words() {
        let old = Lock {
            dreamer: "1.0.0".into(),
            entries: vec![
                entry("app", "demo", Some("0.1.0"), "aa"),
                entry("extension", "gone", None, "ee"),
                entry("script", "hello", None, "bb"),
            ],
        };
        let new = Lock {
            dreamer: "1.0.0".into(),
            entries: vec![
                entry("app", "demo", Some("0.2.0"), "cc"),
                entry("collector", "fresh", None, "ff"),
                entry("script", "hello", None, "dd"),
            ],
        };
        assert_eq!(
            old.differences(&new),
            vec![
                "app me.demo 0.1.0 → 0.2.0",
                "collector fresh added",
                "extension gone removed",
                "script hello changed",
            ]
        );
        assert!(old.differences(&old).is_empty());
        // Both sides' lines, as git's union merge leaves them.
        let merged = format!("{}{}", old.render(), new.render());
        let both = Lock::parse(&merged).expect("a merged lock reads");
        assert_eq!(both.entries.len(), 6);
        let newer = "{\"schema_version\":2,\"dreamer\":\"9.0.0\"}\n";
        assert!(Lock::parse(newer).expect_err("newer").contains("format 2"));
    }
}
