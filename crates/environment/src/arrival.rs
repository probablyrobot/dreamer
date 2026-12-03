//! Approval on arrival: what `dream env restore`, `pull` or `clone`
//! brings to this machine does not run until the user approves it.
//!
//! A grant written in a file is a request. An extension, a declared
//! script, collector or filter, or an app's package that one of those
//! commands changed, and that this machine has not run before, is *held*:
//! the daemon does not start it, and it is listed with what it asks for
//! until `dream env approve`. What the user edits by hand, or installs
//! with Dreamer's own commands, is not an arrival and applies as always.
//!
//! The record is `arrivals.json` in the state directory (mode 0600),
//! outside the environment: what is held, and the content hashes this
//! machine has run, so the same content is not asked about twice.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The record's name in the state directory.
pub const FILE: &str = "arrivals.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Extension,
    Script,
    Collector,
    Filter,
    App,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Extension => "extension",
            Kind::Script => "script",
            Kind::Collector => "collector",
            Kind::Filter => "filter",
            Kind::App => "app",
        }
    }
}

/// Something that runs with a grant of its own, as the files say now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub kind: Kind,
    pub name: String,
    /// Of what it runs and what it may do.
    pub hash: String,
    /// What it asks for, in words, a line each.
    #[serde(default)]
    pub asks: Vec<String>,
    /// What the one that ran here before asked for, when one did; set on
    /// a held item, to show what changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<Vec<String>>,
    /// For an app, its id (the name is the installed name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

fn hash(parts: &[&[u8]]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update((p.len() as u64).to_le_bytes());
        h.update(p);
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn list(what: &str, items: &[String]) -> Option<String> {
    (!items.is_empty()).then(|| format!("{what}: {}", items.join(", ")))
}

fn panes(all: bool, some: &[u32]) -> Option<String> {
    if all {
        Some("panes: every pane".into())
    } else if some.is_empty() {
        None
    } else {
        Some(format!(
            "panes: {}",
            some.iter()
                .map(|p| format!("%{p}"))
                .collect::<Vec<_>>()
                .join(" ")
        ))
    }
}

/// Everything in `config` that would run with a grant of its own. What
/// does not read (a broken file) is left out: it runs nothing.
pub fn items(config: &Path) -> Vec<Item> {
    let mut out = Vec::new();
    // An extension as the versioned file writes it: this machine's
    // overlay (its own command, directory and panes) never arrives, so
    // changing it neither holds an extension nor lets a held one run.
    let file = config.join("extensions.yaml");
    let versioned = std::fs::read_to_string(&file)
        .ok()
        .and_then(|t| workspace_config::extensions::parse_extensions(&t, Some(&file)).ok())
        .unwrap_or_default();
    for e in versioned {
        let said = format!("{:?}", (&e.argv, &e.cwd, &e.grant));
        let mut asks = vec![format!("runs: {}", e.argv.join(" "))];
        asks.extend(list("methods", &e.grant.methods));
        asks.extend(panes(e.grant.all_panes, &e.grant.panes));
        out.push(Item {
            kind: Kind::Extension,
            hash: hash(&[said.as_bytes()]),
            name: e.name,
            asks,
            before: None,
            id: None,
        });
    }
    let startup = workspace_config::startup::load_in(config).unwrap_or_default();
    for s in startup.scripts {
        let Ok(source) = std::fs::read(config.join(&s.file)) else {
            continue;
        };
        let said = format!(
            "{:?}",
            (&s.methods, &s.panes, s.all_panes, &s.events, s.call_ms)
        );
        let mut asks = vec![format!("file: {}", s.file)];
        asks.extend(list("methods", &s.methods));
        asks.extend(panes(s.all_panes, &s.panes));
        asks.extend(list("events", &s.events));
        out.push(Item {
            kind: Kind::Script,
            hash: hash(&[&source, said.as_bytes()]),
            name: s.name,
            asks,
            before: None,
            id: None,
        });
    }
    for (kind, declared) in [
        (Kind::Collector, startup.collectors),
        (Kind::Filter, startup.filters),
    ] {
        for d in declared {
            let Ok(text) = std::fs::read_to_string(config.join(&d.file)) else {
                continue;
            };
            let Ok(name) = workspace_config::startup::name_of(&text) else {
                continue;
            };
            let mut asks = vec![format!("file: {}", d.file)];
            // The lines of the definition that say what it reaches.
            asks.extend(
                text.lines()
                    .map(str::trim)
                    .filter(|l| {
                        [
                            "methods",
                            "panes",
                            "all_panes",
                            "every_pane",
                            "all:",
                            "input",
                            "topic",
                            "recipient",
                        ]
                        .iter()
                        .any(|k| l.starts_with(k))
                    })
                    .map(str::to_owned),
            );
            out.push(Item {
                kind,
                hash: hash(&[text.as_bytes()]),
                name,
                asks,
                before: None,
                id: None,
            });
        }
    }
    let packages = config.join("packages");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&packages)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "dreamerapp"))
        .collect();
    files.sort();
    for file in files {
        let (Some(name), Ok(bytes)) = (
            file.file_stem().map(|n| n.to_string_lossy().into_owned()),
            std::fs::read(&file),
        ) else {
            continue;
        };
        // The unpacked manifest names the id and what it asks for; the
        // package is what is hashed.
        let manifest = std::fs::read_to_string(config.join("apps").join(&name).join("app.toml"))
            .unwrap_or_default();
        let line = |key: &str| {
            manifest
                .lines()
                .map(str::trim)
                .find(|l| l.split_once('=').is_some_and(|(k, _)| k.trim() == key))
                .map(str::to_owned)
        };
        let id = line("id").and_then(|l| {
            l.split_once('=')
                .map(|(_, v)| v.trim().trim_matches('"').to_owned())
        });
        let mut asks = vec![format!("package: packages/{name}.dreamerapp")];
        asks.extend(line("version"));
        asks.extend(line("capabilities"));
        out.push(Item {
            kind: Kind::App,
            hash: hash(&[&bytes]),
            name,
            asks,
            before: None,
            id,
        });
    }
    out
}

/// `arrivals.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Arrivals {
    /// Held: not started until approved.
    #[serde(default)]
    pub held: Vec<Item>,
    /// Hashes of what this machine has run or approved.
    #[serde(default)]
    pub run: BTreeSet<String>,
}

fn path(state: &Path) -> PathBuf {
    state.join(FILE)
}

impl Arrivals {
    /// The record in `state`; an empty one when there is none or it does
    /// not read.
    pub fn load(state: &Path) -> Arrivals {
        std::fs::read_to_string(path(state))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, state: &Path) -> Result<(), String> {
        platform::private_dir(state)?;
        let file = path(state);
        let tmp = file.with_extension("json.new");
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(&tmp, text + "\n").map_err(|e| format!("{}: {e}", tmp.display()))?;
        platform::owner_only(&tmp)?;
        std::fs::rename(&tmp, &file).map_err(|e| format!("{}: {e}", file.display()))
    }

    /// The held entry for `item` as it is now, if it is held. An item
    /// whose content changed since it was held (a hand edit) is not.
    pub fn holds(&self, item: &Item) -> Option<&Item> {
        self.held
            .iter()
            .find(|h| h.kind == item.kind && h.name == item.name && h.hash == item.hash)
    }

    /// What is held of what `config` has now.
    pub fn waiting(&self, config: &Path) -> Vec<Item> {
        items(config)
            .iter()
            .filter_map(|i| self.holds(i).cloned())
            .collect()
    }
}

/// What `config` has that is held, by the record in `state`.
pub fn waiting(config: &Path, state: &Path) -> Vec<Item> {
    let a = Arrivals::load(state);
    if a.held.is_empty() {
        return Vec::new();
    }
    a.waiting(config)
}

/// Whether the `kind` named `name` is held now.
pub fn held(waiting: &[Item], kind: Kind, name: &str) -> bool {
    waiting.iter().any(|i| i.kind == kind && i.name == name)
}

/// Before a command brings files in: what is there now. It has run here,
/// so it is never held; the result goes to [`arrived`].
pub fn before(config: &Path, state: &Path) -> Result<Vec<Item>, String> {
    let now = items(config);
    let mut a = Arrivals::load(state);
    let held: Vec<&Item> = now.iter().filter(|i| a.holds(i).is_some()).collect();
    let fresh: Vec<String> = now
        .iter()
        .filter(|i| !held.contains(i) && !a.run.contains(&i.hash))
        .map(|i| i.hash.clone())
        .collect();
    if !fresh.is_empty() {
        a.run.extend(fresh);
        a.save(state)?;
    }
    Ok(now)
}

/// After a command brought files in: whatever it changed that has not
/// run here is held. `was` is what [`before`] gave. What is held now.
pub fn arrived(config: &Path, state: &Path, was: &[Item]) -> Result<Vec<Item>, String> {
    let now = items(config);
    let mut a = Arrivals::load(state);
    let before = a.clone();
    // Only what is still there as it was held stays held.
    a.held.retain(|h| {
        now.iter()
            .any(|i| i.kind == h.kind && i.name == h.name && i.hash == h.hash)
    });
    for item in &now {
        if a.run.contains(&item.hash) || a.holds(item).is_some() {
            continue;
        }
        let mut held = item.clone();
        held.before = was
            .iter()
            .find(|w| w.kind == item.kind && w.name == item.name)
            .map(|w| w.asks.clone());
        a.held
            .retain(|h| !(h.kind == item.kind && h.name == item.name));
        a.held.push(held);
    }
    if a != before {
        a.save(state)?;
    }
    Ok(a.waiting(config))
}

/// Approve what is held: the named ones, or with `None` all of them.
/// What was approved; a name that is not held is an error.
pub fn approve(config: &Path, state: &Path, names: Option<&[String]>) -> Result<Vec<Item>, String> {
    let mut a = Arrivals::load(state);
    let waiting = a.waiting(config);
    if let Some(names) = names {
        for n in names {
            if !waiting.iter().any(|i| &i.name == n) {
                return Err(format!(
                    "nothing named `{n}` waits for approval (see `dream env approve`)"
                ));
            }
        }
    }
    let chosen: Vec<Item> = waiting
        .into_iter()
        .filter(|i| names.is_none_or(|n| n.contains(&i.name)))
        .collect();
    if chosen.is_empty() {
        return Ok(chosen);
    }
    for i in &chosen {
        a.run.insert(i.hash.clone());
        a.held
            .retain(|h| !(h.kind == i.kind && h.name == i.name && h.hash == i.hash));
    }
    a.save(state)?;
    Ok(chosen)
}

/// Take back the approval of everything named `name` as it is now: it is
/// held again, and the daemon stops it. What was revoked.
pub fn revoke(config: &Path, state: &Path, name: &str) -> Result<Vec<Item>, String> {
    let mut a = Arrivals::load(state);
    let named: Vec<Item> = items(config)
        .into_iter()
        .filter(|i| i.name == name && a.holds(i).is_none())
        .collect();
    if named.is_empty() {
        return Err(format!(
            "nothing named `{name}` runs with a grant here, or it is held already"
        ));
    }
    for i in &named {
        a.run.remove(&i.hash);
        a.held.retain(|h| !(h.kind == i.kind && h.name == i.name));
        a.held.push(i.clone());
    }
    a.save(state)?;
    Ok(named)
}

/// The record's size and time, for the daemon to see it change.
pub fn stamp(state: &Path) -> Option<(u64, Option<std::time::SystemTime>)> {
    std::fs::metadata(path(state))
        .ok()
        .map(|m| (m.len(), m.modified().ok()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(name: &str) -> (PathBuf, PathBuf) {
        let root =
            std::env::temp_dir().join(format!("dreamer-arrival-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (config, state) = (root.join("config"), root.join("state"));
        std::fs::create_dir_all(config.join("scripts")).expect("config");
        (config, state)
    }

    fn declare(config: &Path, source: &str, methods: &str) {
        std::fs::write(config.join("scripts/a.luau"), source).expect("script");
        std::fs::write(
            config.join("startup.yaml"),
            format!("scripts:\n  - name: a\n    file: scripts/a.luau\n    methods: [{methods}]\n"),
        )
        .expect("startup");
    }

    #[test]
    fn what_arrives_is_held_until_approved_and_what_ran_here_is_not() {
        let (config, state) = dirs("held");
        declare(&config, "local a = 1\n", "daemon.version");
        // What is there before anything arrives has run here.
        let was = before(&config, &state).expect("before");
        assert_eq!(was.len(), 1);
        assert!(arrived(&config, &state, &was).expect("arrived").is_empty());

        // An arrival that widens the grant: held, with what it asked before.
        let was = before(&config, &state).expect("before");
        declare(&config, "local a = 1\n", "daemon.version, terminal.input");
        let held_now = arrived(&config, &state, &was).expect("arrived");
        assert_eq!(held_now.len(), 1);
        assert!(held(&held_now, Kind::Script, "a"));
        assert!(
            held_now[0]
                .asks
                .iter()
                .any(|l| l.contains("terminal.input"))
        );
        assert_eq!(
            held_now[0].before.as_ref().map(|b| b.join(";")),
            Some("file: scripts/a.luau;methods: daemon.version".into())
        );
        assert_eq!(waiting(&config, &state), held_now);

        // A hand edit of it is the user's own: no longer what was held.
        declare(&config, "local a = 2\n", "daemon.version, terminal.input");
        assert!(waiting(&config, &state).is_empty());
        declare(&config, "local a = 1\n", "daemon.version, terminal.input");
        assert_eq!(waiting(&config, &state).len(), 1);

        // Approved: it runs, and the same content is not asked again.
        assert!(approve(&config, &state, Some(&["b".into()])).is_err());
        assert_eq!(approve(&config, &state, None).expect("approve").len(), 1);
        assert!(waiting(&config, &state).is_empty());
        let was = before(&config, &state).expect("before");
        declare(&config, "local a = 1\n", "daemon.version");
        assert!(arrived(&config, &state, &was).expect("back").is_empty());
        let was = before(&config, &state).expect("before");
        declare(&config, "local a = 1\n", "daemon.version, terminal.input");
        assert!(arrived(&config, &state, &was).expect("again").is_empty());

        // Revoked: held again.
        assert_eq!(revoke(&config, &state, "a").expect("revoke").len(), 1);
        assert_eq!(waiting(&config, &state).len(), 1);
        assert!(revoke(&config, &state, "a").is_err());
        let mode = std::os::unix::fs::PermissionsExt::mode(
            &std::fs::metadata(state.join(FILE))
                .expect("record")
                .permissions(),
        );
        assert_eq!(mode & 0o777, 0o600);
        let _ = std::fs::remove_dir_all(config.parent().expect("root"));
    }
}
