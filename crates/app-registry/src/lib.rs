//! The local app registry: every version of every app installed on this
//! machine, kept by its package's SHA-256 in the data directory.
//!
//! ```text
//! <data>/registry/
//!   index/<namespace>/<name>.json    one JSON object a line, one line a version
//!   packages/<sha256>.dreamerapp     the package itself
//!   installed/<name>.json            what was installed under a name, oldest first
//! ```
//!
//! A line of the index: `version`, `sha256`, `dreamer` (the Dreamer
//! versions it needs, or `null`), `capabilities` (the grant it asks for),
//! `yanked`, `source` (`local`, `git+URL#REV` for a version taken from a
//! git repository, or `registry+URL` for one taken by its entry in the
//! app registry at URL), `added`
//! (UTC, RFC 3339), and `signature` when the version has one. Unknown keys are kept as they
//! are read, so an index a later Dreamer wrote still reads. It is the
//! form a remote registry would serve as static files.
//!
//! A version names one package: the same id and version with other
//! contents is refused. Files are written beside their place and renamed
//! into it, and one writer at a time holds [`Registry::lock`].

use std::fs::File;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The registry's folder in the data directory.
pub const DIR: &str = "registry";

/// Where an app with no namespace in its id is indexed (an app installed
/// before ids had one).
pub const LOCAL_NAMESPACE: &str = "local";

/// The `source` of a version added on this machine.
pub const SOURCE_LOCAL: &str = "local";

/// Where a version came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// Added on this machine.
    Local,
    /// `registry+URL`: a registry served at URL.
    Registry(String),
    /// `git+URL#REV`: revision REV of the repository at URL.
    Git { url: String, rev: String },
}

impl Source {
    pub fn parse(text: &str) -> Result<Source, String> {
        let bad =
            || format!("`{text}` is not a source: it is `local`, `registry+URL`, or `git+URL#REV`");
        if text == SOURCE_LOCAL {
            return Ok(Source::Local);
        }
        if let Some(url) = text.strip_prefix("registry+") {
            return if url.is_empty() {
                Err(bad())
            } else {
                Ok(Source::Registry(url.to_owned()))
            };
        }
        if let Some(rest) = text.strip_prefix("git+") {
            return match rest.rsplit_once('#') {
                Some((url, rev)) if !url.is_empty() && !rev.is_empty() => Ok(Source::Git {
                    url: url.to_owned(),
                    rev: rev.to_owned(),
                }),
                _ => Err(bad()),
            };
        }
        Err(bad())
    }
}

impl std::fmt::Display for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Source::Local => f.write_str(SOURCE_LOCAL),
            Source::Registry(url) => write!(f, "registry+{url}"),
            Source::Git { url, rev } => write!(f, "git+{url}#{rev}"),
        }
    }
}

/// One version of an app, as its index line says.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Version {
    pub version: String,
    pub sha256: String,
    #[serde(default)]
    pub dreamer: Option<String>,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub yanked: bool,
    pub source: String,
    pub added: String,
    /// A signature over the package, when its source gave one. Kept and
    /// written as read: nothing verifies it yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    /// Keys this Dreamer does not know, kept as read.
    #[serde(flatten)]
    pub other: serde_json::Map<String, serde_json::Value>,
}

impl Version {
    /// A version added here now.
    pub fn local(
        version: &str,
        sha256: &str,
        dreamer: Option<String>,
        capabilities: Vec<String>,
    ) -> Version {
        Version {
            version: version.to_owned(),
            sha256: sha256.to_owned(),
            dreamer,
            capabilities,
            yanked: false,
            source: SOURCE_LOCAL.to_owned(),
            added: now_utc(),
            signature: None,
            other: serde_json::Map::new(),
        }
    }

    /// A version taken now from revision `rev` of the git repository at
    /// `url`.
    pub fn git(
        version: &str,
        sha256: &str,
        dreamer: Option<String>,
        capabilities: Vec<String>,
        url: &str,
        rev: &str,
    ) -> Version {
        Version {
            source: Source::Git {
                url: url.to_owned(),
                rev: rev.to_owned(),
            }
            .to_string(),
            ..Version::local(version, sha256, dreamer, capabilities)
        }
    }

    /// A version taken now by its entry in the app registry at `url`.
    pub fn registry(
        version: &str,
        sha256: &str,
        dreamer: Option<String>,
        capabilities: Vec<String>,
        url: &str,
    ) -> Version {
        Version {
            source: Source::Registry(url.to_owned()).to_string(),
            ..Version::local(version, sha256, dreamer, capabilities)
        }
    }

    /// Where the version came from, as its `source` says.
    pub fn origin(&self) -> Result<Source, String> {
        Source::parse(&self.source)
    }

    /// Whether its `source` is one this Dreamer reads.
    pub fn installable(&self, _id: &str) -> Result<(), String> {
        self.origin().map(|_| ())
    }

    /// Whether Dreamer `dreamer` runs it: its requirement matches the
    /// version, or the release a pre-release leads to.
    pub fn runs_on(&self, dreamer: &str) -> bool {
        let Some(req) = &self.dreamer else {
            return true;
        };
        let (Ok(req), Ok(v)) = (
            semver::VersionReq::parse(req),
            semver::Version::parse(dreamer),
        ) else {
            return false;
        };
        req.matches(&v) || req.matches(&semver::Version::new(v.major, v.minor, v.patch))
    }

    fn semver(&self) -> Option<semver::Version> {
        semver::Version::parse(&self.version).ok()
    }
}

/// One install under a name: a line of `installed/<name>.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Installed {
    pub id: String,
    pub version: String,
    pub sha256: String,
    pub at: String,
    /// The repository it was taken from, when it was: what
    /// `dream app update` follows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<Origin>,
}

/// Where in a git repository an install came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    /// The repository's address.
    pub url: String,
    /// The commit the files were taken at.
    pub rev: String,
    /// The app's folder in the repository; empty for its root.
    #[serde(default)]
    pub path: String,
    /// The branch, tag or commit asked for; `None` follows the
    /// repository's default branch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follows: Option<String>,
    /// The app registry that named this commit and the package's hash,
    /// when the install was by its entry there: its address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registry: Option<String>,
}

impl Installed {
    /// An install made now, of something on this machine.
    pub fn now(id: &str, version: &str, sha256: &str) -> Installed {
        Installed {
            id: id.to_owned(),
            version: version.to_owned(),
            sha256: sha256.to_owned(),
            at: now_utc(),
            from: None,
        }
    }
}

/// What [`Registry::add`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Added {
    /// A version the registry did not have.
    New,
    /// The registry had this version with these contents already.
    Known,
}

/// The registry in one directory (usually `<data>/registry`).
#[derive(Debug, Clone)]
pub struct Registry {
    root: PathBuf,
}

/// Held while writing; another writer waits for it.
#[derive(Debug)]
pub struct Lock(#[allow(dead_code)] File);

impl Registry {
    pub fn new(root: impl Into<PathBuf>) -> Registry {
        Registry { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Wait until no one else writes to this registry, then hold it until
    /// the lock is dropped.
    pub fn lock(&self) -> Result<Lock, String> {
        std::fs::create_dir_all(&self.root).map_err(|e| fail(&self.root, e))?;
        let path = self.root.join(".lock");
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(|e| fail(&path, e))?;
        file.lock().map_err(|e| fail(&path, e))?;
        Ok(Lock(file))
    }

    /// `index/<namespace>/<name>.json` for `id`.
    pub fn index_path(&self, id: &str) -> Result<PathBuf, String> {
        let (namespace, name) = id.split_once('.').unwrap_or((LOCAL_NAMESPACE, id));
        for part in [namespace, name] {
            let ok = !part.is_empty()
                && !part.starts_with('.')
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
            if !ok {
                return Err(format!("`{id}` is not an app id the registry can hold"));
            }
        }
        Ok(self
            .root
            .join("index")
            .join(namespace)
            .join(format!("{name}.json")))
    }

    /// `packages/<sha256>.dreamerapp`.
    pub fn package_path(&self, sha256: &str) -> PathBuf {
        self.root
            .join("packages")
            .join(format!("{sha256}.{}", app_package::EXTENSION))
    }

    /// The versions of `id`, in the order they were added; none when the
    /// registry has never seen it.
    pub fn versions(&self, id: &str) -> Result<Vec<Version>, String> {
        let path = self.index_path(id)?;
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(fail(&path, e)),
        };
        text.lines()
            .enumerate()
            .filter(|(_, l)| !l.trim().is_empty())
            .map(|(n, l)| {
                serde_json::from_str(l).map_err(|e| format!("{}:{}: {e}", path.display(), n + 1))
            })
            .collect()
    }

    /// The package with hash `sha256`, checked against it.
    pub fn package(&self, sha256: &str) -> Result<Vec<u8>, String> {
        let path = self.package_path(sha256);
        let bytes = std::fs::read(&path).map_err(|e| fail(&path, e))?;
        let got = app_package::sha256_hex(&bytes);
        if got != sha256 {
            return Err(format!(
                "{}: the file's sha256 is {got}, not the {sha256} it is stored as",
                path.display()
            ));
        }
        Ok(bytes)
    }

    /// Add `version` of `id`, whose package is `bytes`. The same version
    /// with the same package is [`Added::Known`]; with another package it
    /// is refused, naming both hashes.
    pub fn add(
        &self,
        _lock: &Lock,
        id: &str,
        version: Version,
        bytes: &[u8],
    ) -> Result<Added, String> {
        let sha = app_package::sha256_hex(bytes);
        if sha != version.sha256 {
            return Err(format!(
                "{id} {}: the package's sha256 is {sha}, not {}",
                version.version, version.sha256
            ));
        }
        semver::Version::parse(&version.version)
            .map_err(|e| format!("{id}: `{}` is not a semantic version: {e}", version.version))?;
        let mut versions = self.versions(id)?;
        if let Some(had) = versions.iter().find(|v| v.version == version.version) {
            if had.sha256 == sha {
                // A package removed by hand comes back.
                if !self.package_path(&sha).is_file() {
                    write_atomic(&self.package_path(&sha), bytes)?;
                }
                return Ok(Added::Known);
            }
            return Err(format!(
                "{id} {} is already in the registry with other contents:\n  \
                 recorded  sha256 {}\n  this one  sha256 {sha}\n\
                 A version names one set of files: raise `version` in app.toml, \
                 or install with --dev while you work on it",
                version.version, had.sha256
            ));
        }
        let package = self.package_path(&sha);
        if !package.is_file() {
            write_atomic(&package, bytes)?;
        }
        versions.push(version);
        let mut text = String::new();
        for v in &versions {
            text.push_str(&serde_json::to_string(v).map_err(|e| e.to_string())?);
            text.push('\n');
        }
        write_atomic(&self.index_path(id)?, text.as_bytes())?;
        Ok(Added::New)
    }

    /// Every id the registry has a version of, sorted.
    pub fn ids(&self) -> Result<Vec<String>, String> {
        let index = self.root.join("index");
        let mut ids = Vec::new();
        let Ok(namespaces) = std::fs::read_dir(&index) else {
            return Ok(ids);
        };
        for ns in namespaces.flatten() {
            let namespace = ns.file_name().to_string_lossy().into_owned();
            for f in std::fs::read_dir(ns.path()).into_iter().flatten().flatten() {
                let file = f.file_name().to_string_lossy().into_owned();
                let Some(name) = file.strip_suffix(".json") else {
                    continue;
                };
                let id = format!("{namespace}.{name}");
                if self.index_path(&id).is_ok_and(|p| p == f.path()) {
                    ids.push(id);
                }
            }
        }
        ids.sort();
        Ok(ids)
    }

    /// Drop `version` of `id`: its index line, and its package when no
    /// other version of the id is that package. The bytes its package
    /// took, or `None` when the registry has no such version.
    pub fn remove(&self, _lock: &Lock, id: &str, version: &str) -> Result<Option<u64>, String> {
        let mut versions = self.versions(id)?;
        let Some(at) = versions.iter().position(|v| v.version == version) else {
            return Ok(None);
        };
        let gone = versions.remove(at);
        let path = self.index_path(id)?;
        if versions.is_empty() {
            std::fs::remove_file(&path).map_err(|e| fail(&path, e))?;
        } else {
            let mut text = String::new();
            for v in &versions {
                text.push_str(&serde_json::to_string(v).map_err(|e| e.to_string())?);
                text.push('\n');
            }
            write_atomic(&path, text.as_bytes())?;
        }
        let mut freed = 0;
        if !versions.iter().any(|v| v.sha256 == gone.sha256) {
            let package = self.package_path(&gone.sha256);
            freed = std::fs::metadata(&package).map_or(0, |m| m.len());
            match std::fs::remove_file(&package) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(fail(&package, e)),
            }
        }
        Ok(Some(freed))
    }

    fn installed_path(&self, name: &str) -> PathBuf {
        self.root.join("installed").join(format!("{name}.json"))
    }

    /// What was installed under `name`, oldest first.
    pub fn installed(&self, name: &str) -> Vec<Installed> {
        std::fs::read_to_string(self.installed_path(name))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    /// Note that `what` is installed under `name` now. The same package
    /// as the last one noted is not noted twice, but where it came from
    /// is kept when this install says so. `before` puts it ahead of
    /// everything noted instead (a version found from earlier).
    pub fn note_installed(
        &self,
        _lock: &Lock,
        name: &str,
        what: Installed,
        before: bool,
    ) -> Result<(), String> {
        let mut all = self.installed(name);
        if before {
            if all.iter().any(|i| i.sha256 == what.sha256) {
                return Ok(());
            }
            all.insert(0, what);
        } else {
            match all.last_mut() {
                Some(last) if last.sha256 == what.sha256 => {
                    // The same files, now taken from a repository (or
                    // from another commit of it): that is what it follows.
                    if what.from.is_none() || last.from == what.from {
                        return Ok(());
                    }
                    last.from = what.from;
                }
                _ => all.push(what),
            }
        }
        self.write_installed(name, &all)
    }

    fn write_installed(&self, name: &str, all: &[Installed]) -> Result<(), String> {
        let mut text = String::new();
        for i in all {
            text.push_str(&serde_json::to_string(i).map_err(|e| e.to_string())?);
            text.push('\n');
        }
        write_atomic(&self.installed_path(name), text.as_bytes())
    }

    /// Forget what was installed under `name` (it was removed).
    pub fn forget_installed(&self, _lock: &Lock, name: &str) -> Result<(), String> {
        let path = self.installed_path(name);
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(fail(&path, e)),
        }
    }

    /// The version to record work in progress on `base` as: the dev
    /// version already holding package `sha256`, else the next
    /// `<base>-dev.N`.
    pub fn dev_version(&self, id: &str, base: &str, sha256: &str) -> Result<String, String> {
        let mut v = semver::Version::parse(base)
            .map_err(|e| format!("{id}: `{base}` is not a semantic version: {e}"))?;
        v.build = semver::BuildMetadata::EMPTY;
        let prefix = if v.pre.is_empty() {
            format!("{v}-dev.")
        } else {
            format!("{v}.dev.")
        };
        let mut last = 0u64;
        for had in self.versions(id)? {
            let Some(n) = had
                .version
                .strip_prefix(&prefix)
                .and_then(|n| n.parse::<u64>().ok())
            else {
                continue;
            };
            if had.sha256 == sha256 {
                return Ok(had.version);
            }
            last = last.max(n);
        }
        Ok(format!("{prefix}{}", last + 1))
    }

    /// The version of `id` to install: `wanted` exactly, or else the
    /// highest one that is not yanked and that Dreamer `dreamer` runs.
    pub fn choose(&self, id: &str, wanted: Option<&str>, dreamer: &str) -> Result<Version, String> {
        let versions = self.versions(id)?;
        if versions.is_empty() {
            return Err(format!("{id} is not in the registry"));
        }
        if let Some(w) = wanted {
            let parsed = semver::Version::parse(w).ok();
            return versions
                .into_iter()
                .find(|v| v.version == w || (parsed.is_some() && v.semver() == parsed))
                .ok_or_else(|| format!("{id} {w} is not in the registry"));
        }
        let mut usable: Vec<Version> = versions
            .iter()
            .filter(|v| !v.yanked && v.runs_on(dreamer))
            .cloned()
            .collect();
        usable.sort_by_key(Version::semver);
        usable.pop().ok_or_else(|| {
            let list: Vec<String> = versions
                .iter()
                .map(|v| {
                    let why = if v.yanked {
                        "yanked".to_owned()
                    } else {
                        format!("needs Dreamer {}", v.dreamer.as_deref().unwrap_or("?"))
                    };
                    format!("{} ({why})", v.version)
                })
                .collect();
            format!(
                "no version of {id} this Dreamer ({dreamer}) can install: {}",
                list.join(", ")
            )
        })
    }
}

fn fail(p: &Path, e: std::io::Error) -> String {
    format!("{}: {e}", p.display())
}

/// Write `bytes` beside `path`, then rename it into place.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let dir = path
        .parent()
        .ok_or_else(|| format!("{}: no folder", path.display()))?;
    std::fs::create_dir_all(dir).map_err(|e| fail(dir, e))?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = dir.join(format!(".{name}.tmp-{}", std::process::id()));
    std::fs::write(&tmp, bytes).map_err(|e| fail(&tmp, e))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        fail(path, e)
    })
}

/// Now, in UTC, as RFC 3339 to the second.
pub fn now_utc() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    rfc3339(secs)
}

fn rfc3339(secs: u64) -> String {
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let rem = secs % 86_400;
    // Days to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("dreamer-registry-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn package(text: &str) -> (Vec<u8>, String) {
        let bytes = app_package::write(&[app_package::Entry {
            path: "app.toml".into(),
            executable: false,
            data: text.as_bytes().to_vec(),
        }])
        .expect("package");
        let sha = app_package::sha256_hex(&bytes);
        (bytes, sha)
    }

    #[test]
    fn reserved_sources_a_signature_and_a_yank_round_trip_and_are_not_installed() {
        // A line as a registry would serve it, with a key from the future.
        let lines = [
            r#"{"version":"1.0.0","sha256":"aa","dreamer":">=0.16","capabilities":["tmux.topology"],"yanked":false,"source":"registry+https://apps.example/index","added":"2026-12-01T10:00:00Z","signature":"ed25519:c2ln","mirrors":["https://m.example"]}"#,
            r#"{"version":"1.1.0","sha256":"bb","dreamer":null,"capabilities":[],"yanked":true,"source":"git+https://git.example/me/app.git#3f2a91c","added":"2026-12-02T10:00:00Z"}"#,
        ];
        let dir = temp("reserved");
        let r = Registry::new(&dir);
        let index = r.index_path("me.app").expect("path");
        std::fs::create_dir_all(index.parent().expect("parent")).expect("dir");
        std::fs::write(&index, format!("{}\n{}\n", lines[0], lines[1])).expect("index");
        let all = r.versions("me.app").expect("versions");
        for (v, line) in all.iter().zip(lines) {
            assert_eq!(serde_json::to_string(v).expect("line"), line);
        }
        assert_eq!(all[0].signature.as_deref(), Some("ed25519:c2ln"));
        assert_eq!(
            all[0].origin(),
            Ok(Source::Registry("https://apps.example/index".into()))
        );
        assert_eq!(
            all[1].origin(),
            Ok(Source::Git {
                url: "https://git.example/me/app.git".into(),
                rev: "3f2a91c".into()
            })
        );
        assert_eq!(all[1].origin().expect("git").to_string(), all[1].source);
        // The yanked one is never chosen by default.
        let chosen = r.choose("me.app", None, "0.16.3").expect("choose");
        assert_eq!(chosen.version, "1.0.0");
        assert!(chosen.installable("me.app").is_ok());
        assert_eq!(
            Version::registry("1.3.0", "dd", None, vec![], "https://apps.example/index").source,
            "registry+https://apps.example/index"
        );
        assert!(all[1].installable("me.app").is_ok());
        let taken = Version::git(
            "1.2.0",
            "cc",
            None,
            vec![],
            "https://git.example/a.git",
            "9d1e",
        );
        assert_eq!(taken.source, "git+https://git.example/a.git#9d1e");
        assert!(
            Version::local("1.0.0", "aa", None, vec![])
                .installable("me.app")
                .is_ok()
        );
        for bad in ["", "registry+", "git+https://x", "git+#abc", "elsewhere"] {
            assert!(Source::parse(bad).is_err(), "{bad}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn versions_are_listed_removed_and_installs_remembered() {
        let dir = temp("remove");
        let r = Registry::new(&dir);
        let lock = r.lock().expect("lock");
        let (a, sha_a) = package("a");
        let (b, sha_b) = package("b");
        let v = |version: &str, sha: &str| Version::local(version, sha, None, vec![]);
        r.add(&lock, "me.app", v("0.1.0", &sha_a), &a).expect("add");
        r.add(&lock, "me.app", v("0.2.0", &sha_b), &b).expect("add");
        r.add(&lock, "plain", v("1.0.0", &sha_a), &a).expect("add");
        // An id with no namespace is indexed under `local`.
        assert_eq!(r.ids().expect("ids"), ["local.plain", "me.app"]);

        assert_eq!(r.remove(&lock, "me.app", "0.3.0").expect("remove"), None);
        let freed = r.remove(&lock, "me.app", "0.2.0").expect("remove");
        assert_eq!(freed, Some(b.len() as u64));
        assert!(!r.package_path(&sha_b).exists());
        assert_eq!(r.versions("me.app").expect("versions").len(), 1);
        r.remove(&lock, "local.plain", "1.0.0").expect("remove");
        assert_eq!(r.ids().expect("ids"), ["me.app"]);

        let at = |version: &str, sha: &str| Installed {
            id: "me.app".into(),
            version: version.into(),
            sha256: sha.into(),
            at: now_utc(),
            from: None,
        };
        r.note_installed(&lock, "app", at("0.2.0", &sha_b), false)
            .expect("note");
        r.note_installed(&lock, "app", at("0.2.0", &sha_b), false)
            .expect("note");
        r.note_installed(&lock, "app", at("0.1.0", &sha_a), true)
            .expect("note");
        let all: Vec<String> = r.installed("app").into_iter().map(|i| i.version).collect();
        assert_eq!(all, ["0.1.0", "0.2.0"]);
        r.forget_installed(&lock, "app").expect("forget");
        assert!(r.installed("app").is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_version_names_one_package() {
        let dir = temp("one");
        let r = Registry::new(&dir);
        let lock = r.lock().expect("lock");
        let (a, sha_a) = package("a");
        let (b, sha_b) = package("b");
        let v = |version: &str, sha: &str| Version::local(version, sha, None, vec![]);
        assert_eq!(
            r.add(&lock, "me.app", v("0.1.0", &sha_a), &a),
            Ok(Added::New)
        );
        assert_eq!(
            r.add(&lock, "me.app", v("0.1.0", &sha_a), &a),
            Ok(Added::Known)
        );
        let refused = r
            .add(&lock, "me.app", v("0.1.0", &sha_b), &b)
            .expect_err("refused");
        assert!(
            refused.contains(&sha_a) && refused.contains(&sha_b) && refused.contains("--dev"),
            "{refused}"
        );
        assert_eq!(r.package(&sha_a).expect("stored"), a);
        let index = std::fs::read_to_string(dir.join("index/me/app.json")).expect("index");
        assert_eq!(index.lines().count(), 1, "{index}");
        let line: serde_json::Value = serde_json::from_str(index.trim()).expect("json");
        for key in [
            "version",
            "sha256",
            "dreamer",
            "capabilities",
            "yanked",
            "source",
            "added",
        ] {
            assert!(line.get(key).is_some(), "{key}: {line}");
        }
        assert!(r.index_path("../x").is_err() && r.index_path("me./x").is_err());
        assert_eq!(
            r.index_path("old").expect("old"),
            dir.join("index/local/old.json")
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn dev_versions_rise_and_the_best_runnable_version_is_chosen() {
        let dir = temp("dev");
        let r = Registry::new(&dir);
        let lock = r.lock().expect("lock");
        let add = |text: &str, version: Option<&str>, dreamer: Option<&str>, yanked: bool| {
            let (bytes, sha) = package(text);
            let version = version.map_or_else(
                || r.dev_version("me.app", "0.2.0", &sha).expect("dev"),
                str::to_owned,
            );
            let mut v = Version::local(&version, &sha, dreamer.map(str::to_owned), vec![]);
            v.yanked = yanked;
            r.add(&lock, "me.app", v, &bytes).expect("add");
            version
        };
        assert_eq!(add("one", None, None, false), "0.2.0-dev.1");
        assert_eq!(add("two", None, None, false), "0.2.0-dev.2");
        assert_eq!(
            add("one", None, None, false),
            "0.2.0-dev.1",
            "same files, same version"
        );
        add("old", Some("0.1.0"), None, false);
        add("future", Some("9.0.0"), Some(">=99"), false);
        add("bad", Some("0.3.0"), None, true);
        assert_eq!(
            r.choose("me.app", None, "0.15.0").expect("best").version,
            "0.2.0-dev.2"
        );
        assert_eq!(
            r.choose("me.app", Some("0.1.0"), "0.15.0")
                .expect("named")
                .version,
            "0.1.0"
        );
        assert!(r.choose("me.app", Some("0.4.0"), "0.15.0").is_err());
        assert!(r.choose("other.app", None, "0.15.0").is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn times_are_utc_rfc3339() {
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339(1_795_833_045), "2026-11-28T02:30:45Z");
    }
}
