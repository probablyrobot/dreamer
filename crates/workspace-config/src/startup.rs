//! `startup.yaml` in the configuration directory: what the daemon starts
//! by itself (see `docs/scripts.md`, "Scripts that start with the
//! daemon", and the like sections of `docs/collectors.md` and
//! `docs/filters.md`).
//!
//! A script loaded by hand (`dream scripts load`) lives until the daemon
//! stops. One declared here is loaded when the daemon starts and kept in
//! step with the file: its entry gives the script's file and exactly what
//! `dream scripts load` takes as options. The file is versioned with the
//! environment; the scripts it names are files under `scripts/`.
//!
//! A collector or a filter is declared by its definition's file, under
//! `collectors/` or `filters/`: the file `dream collect create -f` takes,
//! or a filter's definition (`filters.install`) as YAML. Its name is the
//! one in the definition.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::ConfigError;

/// The file's name in the configuration directory.
pub const FILE: &str = "startup.yaml";
/// Where declared scripts' files are, in the configuration directory.
pub const SCRIPTS: &str = "scripts";
/// Where declared collectors' definitions are.
pub const COLLECTORS: &str = "collectors";
/// Where declared filters' definitions are.
pub const FILTERS: &str = "filters";

/// One declared script: a file, and what `dream scripts load` takes.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Script {
    /// Unique among scripts; its sender identity is `script:<name>`.
    pub name: String,
    /// The script's file, relative to the configuration directory and
    /// under `scripts/`.
    pub file: String,
    /// Methods it may call: exact names or `service.*`.
    #[serde(default)]
    pub methods: Vec<String>,
    /// Panes it may read or act on, by number: one machine's.
    #[serde(default)]
    pub panes: Vec<u32>,
    #[serde(default)]
    pub all_panes: bool,
    /// Event kinds (prefixes) passed to its `on_event`.
    #[serde(default)]
    pub events: Vec<String>,
    /// The time one call of the script may take, in milliseconds.
    #[serde(default)]
    pub call_ms: Option<u32>,
}

/// One declared collector or filter: its definition's file.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Declared {
    /// Relative to the configuration directory, under `collectors/` or
    /// `filters/`.
    pub file: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Startup {
    #[serde(default)]
    pub scripts: Vec<Script>,
    #[serde(default)]
    pub collectors: Vec<Declared>,
    #[serde(default)]
    pub filters: Vec<Declared>,
}

/// A definition file's text as `T`: YAML, of which JSON is a subset.
pub fn definition<T: serde::de::DeserializeOwned>(text: &str) -> Result<T, String> {
    serde_norway::from_str(text).map_err(|e| e.to_string())
}

/// The `name` a definition gives, read without knowing its other fields.
pub fn name_of(text: &str) -> Result<String, String> {
    #[derive(Deserialize)]
    struct Named {
        name: String,
    }
    definition::<Named>(text).map(|n| n.name)
}

/// `<dir>/startup.yaml`.
pub fn path(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

fn error(origin: Option<&Path>, at: String, message: String) -> ConfigError {
    ConfigError {
        file: origin.map(Path::to_path_buf),
        line: None,
        column: None,
        at,
        message,
    }
}

/// Why `file` is not in its place: it must be a relative path under
/// `under/` with no `..`.
fn misplaced(file: &str, under: &str) -> Option<String> {
    let p = Path::new(file);
    if file.is_empty() {
        return Some("needs a file".into());
    }
    if p.is_absolute() || file.starts_with('~') {
        return Some("must be relative to the configuration directory".into());
    }
    let mut parts = p.components();
    if parts.next() != Some(std::path::Component::Normal(under.as_ref())) {
        return Some(format!("must be under {under}/"));
    }
    let rest: Vec<_> = parts.collect();
    if rest.is_empty() {
        return Some(format!("names no file under {under}/"));
    }
    if rest
        .iter()
        .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return Some("may not contain `..`".into());
    }
    None
}

pub fn parse(text: &str, origin: Option<&Path>) -> Result<Startup, ConfigError> {
    let file: Startup = if text.trim().is_empty() {
        Startup::default()
    } else {
        serde_norway::from_str(text).map_err(|e| {
            let loc = e.location();
            ConfigError {
                file: origin.map(Path::to_path_buf),
                line: loc.as_ref().map(serde_norway::Location::line),
                column: loc.as_ref().map(serde_norway::Location::column),
                at: String::new(),
                message: e.to_string(),
            }
        })?
    };
    let mut seen = std::collections::HashSet::new();
    for (i, s) in file.scripts.iter().enumerate() {
        let at = |field: &str| format!("scripts[{i}].{field}");
        let label = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
        if s.name.is_empty() || !s.name.chars().all(label) {
            return Err(error(
                origin,
                at("name"),
                "must be letters, digits, `-`, `_`, or `.`".into(),
            ));
        }
        if !seen.insert(s.name.as_str()) {
            return Err(error(
                origin,
                at("name"),
                format!("`{}` is used by another script", s.name),
            ));
        }
        if let Some(why) = misplaced(&s.file, SCRIPTS) {
            return Err(error(origin, at("file"), why));
        }
        for m in &s.methods {
            let service = m.strip_suffix(".*").unwrap_or(m);
            let ok = !service.is_empty()
                && service
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c == '_' || c == '.')
                && !service.starts_with('.')
                && !service.ends_with('.');
            if !ok {
                return Err(error(
                    origin,
                    at("methods"),
                    format!("`{m}` is not a method name or `service.*`"),
                ));
            }
        }
        if !s.events.is_empty()
            && !s
                .methods
                .iter()
                .any(|m| m == "events.subscribe" || m == "events.*")
        {
            return Err(error(
                origin,
                at("events"),
                "a script that receives events needs events.subscribe in its methods".into(),
            ));
        }
        if s.call_ms == Some(0) {
            return Err(error(origin, at("call_ms"), "must be at least 1".into()));
        }
    }
    for (key, entries) in [(COLLECTORS, &file.collectors), (FILTERS, &file.filters)] {
        let mut seen = std::collections::HashSet::new();
        for (i, d) in entries.iter().enumerate() {
            let at = format!("{key}[{i}].file");
            if let Some(why) = misplaced(&d.file, key) {
                return Err(error(origin, at, why));
            }
            if !seen.insert(d.file.as_str()) {
                return Err(error(origin, at, format!("`{}` is declared twice", d.file)));
            }
        }
    }
    Ok(file)
}

/// What `dir`'s `startup.yaml` declares: nothing when the file does not
/// exist, an error when it exists but is invalid.
pub fn load_in(dir: &Path) -> Result<Startup, ConfigError> {
    let file = path(dir);
    match std::fs::read_to_string(&file) {
        Ok(text) => parse(&text, Some(&file)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Startup::default()),
        Err(e) => Err(error(Some(&file), String::new(), e.to_string())),
    }
}

/// What the daemon watches for a change: `startup.yaml` and every file
/// under `scripts/`, `collectors/` and `filters/`, with their sizes and
/// times.
pub fn stamp(dir: &Path) -> Vec<(PathBuf, u64, Option<std::time::SystemTime>)> {
    fn walk(dir: &Path, files: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, files);
            } else {
                files.push(p);
            }
        }
    }
    let mut files = vec![path(dir)];
    for under in [SCRIPTS, COLLECTORS, FILTERS] {
        walk(&dir.join(under), &mut files);
    }
    files.sort();
    files
        .into_iter()
        .map(|p| {
            let m = std::fs::metadata(&p).ok();
            let len = m.as_ref().map_or(0, std::fs::Metadata::len);
            (p, len, m.and_then(|m| m.modified().ok()))
        })
        .collect()
}

/// What `dream config check` says about `dir`'s `startup.yaml`: a problem
/// when it does not parse or names a file that is not there, and a note
/// for pane numbers, which are one machine's. Nothing when there is no
/// file. Whether each script compiles, and whether each definition is
/// one, are the caller's to add (`checks`), since they need the script
/// runtime and the API's types.
pub fn check(dir: &Path, checks: &Checks<'_>) -> Option<(PathBuf, Option<String>, Vec<String>)> {
    let compiles = checks.script;
    let file = path(dir);
    if !file.exists() {
        return None;
    }
    let startup = match load_in(dir) {
        Ok(s) => s,
        Err(e) => return Some((file, Some(e.to_string()), Vec::new())),
    };
    let mut problems = Vec::new();
    let mut notes = Vec::new();
    for s in &startup.scripts {
        match std::fs::read_to_string(dir.join(&s.file)) {
            Err(e) => problems.push(format!("`{}`: {}: {e}", s.name, s.file)),
            Ok(source) => {
                if let Err(why) = compiles(&s.name, &source) {
                    problems.push(format!("`{}`: {} does not compile: {why}", s.name, s.file));
                }
            }
        }
        if !s.panes.is_empty() {
            notes.push(format!(
                "`{}`: panes names panes by number, which differ on every machine; use all_panes, or load this script by hand where it is needed",
                s.name
            ));
        }
    }
    for (key, what, entries) in [
        (COLLECTORS, Kind::Collector, &startup.collectors),
        (FILTERS, Kind::Filter, &startup.filters),
    ] {
        let mut names = std::collections::HashSet::new();
        for d in entries {
            let text = match std::fs::read_to_string(dir.join(&d.file)) {
                Ok(t) => t,
                Err(e) => {
                    problems.push(format!("{key}: {}: {e}", d.file));
                    continue;
                }
            };
            match (checks.definition)(what, &text) {
                Err(why) => problems.push(format!("{key}: {}: {why}", d.file)),
                Ok(def) => {
                    if !names.insert(def.name.clone()) {
                        problems.push(format!(
                            "{key}: {}: `{}` is the name of another declared one",
                            d.file, def.name
                        ));
                    }
                    if def.panes {
                        notes.push(format!(
                            "{}: names panes by number, which differ on every machine",
                            d.file
                        ));
                    }
                }
            }
        }
    }
    Some((
        file,
        (!problems.is_empty()).then(|| problems.join("; ")),
        notes,
    ))
}

/// Which kind of definition a file is checked as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Collector,
    Filter,
}

/// What a definition file says that the check reports on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Defined {
    pub name: String,
    /// It names panes by number.
    pub panes: bool,
}

/// The checks that need more than this crate has.
pub struct Checks<'a> {
    /// Whether a script (name, source) compiles.
    pub script: &'a dyn Fn(&str, &str) -> Result<(), String>,
    /// Whether a definition file's text is a collector's or a filter's.
    pub definition: &'a dyn Fn(Kind, &str) -> Result<Defined, String>,
}

impl std::fmt::Debug for Checks<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Checks").finish_non_exhaustive()
    }
}

impl Checks<'_> {
    /// Scripts are not compiled, and a definition only has to be YAML
    /// with a name.
    pub const BASIC: Checks<'static> = Checks {
        script: &|_, _| Ok(()),
        definition: &|_, text| name_of(text).map(|name| Defined { name, panes: false }),
    };
}

/// `text` with `file` declared at the end of `collectors:` or `filters:`
/// (`key`), keeping every line that was there. One already declared is an
/// error.
pub fn with_declared(text: &str, key: &str, file: &str) -> Result<String, String> {
    let entries = |s: &Startup| {
        if key == COLLECTORS {
            s.collectors.clone()
        } else {
            s.filters.clone()
        }
    };
    let now = entries(&parse(text, None).map_err(|e| e.to_string())?);
    if now.iter().any(|d| d.file == file) {
        return Err(format!("startup.yaml already declares {file}"));
    }
    let cannot = || {
        format!("startup.yaml writes `{key}:` in a way this cannot add to; add the entry by hand")
    };
    let out = add(text, key, &format!("  - file: {file}\n"), now.is_empty()).ok_or_else(cannot)?;
    // What was written must read back as what was meant.
    let read = entries(&parse(&out, None).map_err(|e| format!("could not add the entry: {e}"))?);
    if read.last().map(|d| d.file.as_str()) != Some(file) || read.len() != now.len() + 1 {
        return Err(cannot());
    }
    Ok(out)
}

/// `text` with `entry` (a block list item's lines) at the end of the
/// block list under `key:`, or under a new `key:` at the end when the
/// file has none (`none` says the parsed file has no such entries).
/// `None` when the key is written in a way this cannot add to.
fn add(text: &str, key: &str, entry: &str, none: bool) -> Option<String> {
    let mut lines: Vec<&str> = text.lines().collect();
    let head = format!("{key}:");
    let commented = format!("{key}: #");
    let at = lines
        .iter()
        .position(|l| l.trim_end() == head || l.starts_with(&commented));
    match at {
        Some(at) => {
            // After the last line of its block: the next line that is
            // not indented (another key, or a comment at the margin), or
            // the end.
            let end = lines[at + 1..]
                .iter()
                .position(|l| !l.is_empty() && !l.starts_with([' ', '\t', '-']))
                .map_or(lines.len(), |i| at + 1 + i);
            // Blank lines before the next key stay after the new entry.
            let mut insert = end;
            while insert > at + 1 && lines[insert - 1].trim().is_empty() {
                insert -= 1;
            }
            let entry_lines: Vec<&str> = entry.lines().collect();
            lines.splice(insert..insert, entry_lines);
            let mut out = lines.join("\n");
            out.push('\n');
            Some(out)
        }
        None if none && !text.contains(&head) => {
            let mut out = text.to_owned();
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(&head);
            out.push('\n');
            out.push_str(entry);
            Some(out)
        }
        None => None,
    }
}

/// `text` (a `startup.yaml`, or nothing) with one more script declared at
/// the end of `scripts:`, keeping every line that was there: comments,
/// order and spacing. An entry of that name already there is an error.
pub fn with_script(text: &str, s: &Script) -> Result<String, String> {
    let now = parse(text, None).map_err(|e| e.to_string())?;
    if now.scripts.iter().any(|x| x.name == s.name) {
        return Err(format!("startup.yaml already declares `{}`", s.name));
    }
    let list = |items: &[String]| {
        format!(
            "[{}]",
            items
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    let mut entry = format!("  - name: {}\n    file: {}\n", s.name, s.file);
    if !s.methods.is_empty() {
        entry.push_str(&format!("    methods: {}\n", list(&s.methods)));
    }
    if !s.panes.is_empty() {
        let panes: Vec<String> = s.panes.iter().map(u32::to_string).collect();
        entry.push_str(&format!("    panes: {}\n", list(&panes)));
    }
    if s.all_panes {
        entry.push_str("    all_panes: true\n");
    }
    if !s.events.is_empty() {
        entry.push_str(&format!("    events: {}\n", list(&s.events)));
    }
    if let Some(ms) = s.call_ms {
        entry.push_str(&format!("    call_ms: {ms}\n"));
    }
    let out = add(text, SCRIPTS, &entry, now.scripts.is_empty()).ok_or(
        "startup.yaml writes `scripts:` in a way this cannot add to; add the entry by hand",
    )?;
    // What was written must read back as what was meant.
    let read = parse(&out, None).map_err(|e| format!("could not add the entry: {e}"))?;
    if read.scripts.last() != Some(s) || read.scripts.len() != now.scripts.len() + 1 {
        return Err(
            "startup.yaml writes `scripts:` in a way this cannot add to; add the entry by hand"
                .into(),
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO: &str = "# What starts with the daemon.\nscripts:\n  # Tells me when a build ends.\n  - name: notify\n    file: scripts/notify.luau\n    methods: [events.subscribe, messages.publish]\n    events: [actions.outcome]\n    call_ms: 20\n\n  - name: tidy\n    file: scripts/sub/tidy.luau\n    all_panes: true\n    panes: [3]\n";

    #[test]
    fn a_file_parses_and_its_mistakes_are_located() {
        let s = parse(TWO, None).expect("parse");
        assert_eq!(s.scripts.len(), 2);
        assert_eq!(s.scripts[0].name, "notify");
        assert_eq!(s.scripts[0].events, ["actions.outcome"]);
        assert_eq!(s.scripts[0].call_ms, Some(20));
        assert!(s.scripts[1].all_panes && s.scripts[1].panes == [3]);
        assert_eq!(parse("", None).expect("empty"), Startup::default());
        for (bad, at) in [
            (
                "scripts:\n  - name: a\n    file: scripts/a.luau\n    methds: []\n",
                "",
            ),
            (
                "scripts:\n  - name: a b\n    file: scripts/a.luau\n",
                "scripts[0].name",
            ),
            (
                "scripts:\n  - name: a\n    file: scripts/a.luau\n  - name: a\n    file: scripts/b.luau\n",
                "scripts[1].name",
            ),
            (
                "scripts:\n  - name: a\n    file: /etc/a.luau\n",
                "scripts[0].file",
            ),
            (
                "scripts:\n  - name: a\n    file: a.luau\n",
                "scripts[0].file",
            ),
            (
                "scripts:\n  - name: a\n    file: scripts/../a.luau\n",
                "scripts[0].file",
            ),
            (
                "scripts:\n  - name: a\n    file: scripts\n",
                "scripts[0].file",
            ),
            (
                "scripts:\n  - name: a\n    file: '~/scripts/a.luau'\n",
                "scripts[0].file",
            ),
            (
                "scripts:\n  - name: a\n    file: scripts/a.luau\n    methods: ['rm -rf']\n",
                "scripts[0].methods",
            ),
            (
                "scripts:\n  - name: a\n    file: scripts/a.luau\n    events: [x]\n",
                "scripts[0].events",
            ),
            (
                "scripts:\n  - name: a\n    file: scripts/a.luau\n    call_ms: 0\n",
                "scripts[0].call_ms",
            ),
        ] {
            let e = parse(bad, None).expect_err(bad);
            assert_eq!(e.at, at, "{bad}: {e}");
        }
    }

    #[test]
    fn the_check_names_missing_files_scripts_that_do_not_compile_and_pane_numbers() {
        let dir = std::env::temp_dir().join(format!("dreamer-startup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("scripts/sub")).expect("dir");
        let compiles = |_: &str, source: &str| {
            if source.contains("BROKEN") {
                Err("line 1: nope".to_owned())
            } else {
                Ok(())
            }
        };
        let compiles = Checks {
            script: &compiles,
            definition: Checks::BASIC.definition,
        };
        assert!(check(&dir, &compiles).is_none());
        std::fs::write(path(&dir), TWO).expect("startup");
        std::fs::write(dir.join("scripts/notify.luau"), "BROKEN").expect("script");
        let (file, problem, notes) = check(&dir, &compiles).expect("checked");
        assert!(file.ends_with("startup.yaml"));
        let problem = problem.expect("problems");
        assert!(
            problem.contains("`notify`: scripts/notify.luau does not compile: line 1: nope")
                && problem.contains("`tidy`: scripts/sub/tidy.luau"),
            "{problem}"
        );
        assert!(
            notes.iter().any(|n| n.contains("`tidy`: panes")),
            "{notes:?}"
        );
        std::fs::write(dir.join("scripts/notify.luau"), "return 1").expect("script");
        std::fs::write(dir.join("scripts/sub/tidy.luau"), "return 2").expect("script");
        let (_, problem, _) = check(&dir, &compiles).expect("checked");
        assert_eq!(problem, None);
        // The stamp sees a script's file change.
        let before = stamp(&dir);
        assert_eq!(before.len(), 3, "{before:?}");
        std::fs::write(dir.join("scripts/sub/tidy.luau"), "return 22222").expect("script");
        assert_ne!(stamp(&dir), before);
        std::fs::write(path(&dir), "scripts: 7\n").expect("bad");
        assert!(check(&dir, &compiles).expect("checked").1.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn collectors_and_filters_are_declared_by_their_files() {
        let text = "collectors:\n  - file: collectors/errors.yaml\nfilters:\n  - file: filters/sub/prompt.yaml\n";
        let s = parse(text, None).expect("parse");
        assert_eq!(s.collectors[0].file, "collectors/errors.yaml");
        assert_eq!(s.filters[0].file, "filters/sub/prompt.yaml");
        for (bad, at) in [
            (
                "collectors:\n  - file: filters/a.yaml\n",
                "collectors[0].file",
            ),
            ("filters:\n  - file: ../a.yaml\n", "filters[0].file"),
            (
                "filters:\n  - file: filters/a.yaml\n  - file: filters/a.yaml\n",
                "filters[1].file",
            ),
            (
                "collectors:\n  - file: collectors/a.yaml\n    name: a\n",
                "",
            ),
        ] {
            let e = parse(bad, None).expect_err(bad);
            assert_eq!(e.at, at, "{bad}: {e}");
        }

        let dir = std::env::temp_dir().join(format!("dreamer-declared-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("collectors")).expect("dir");
        std::fs::create_dir_all(dir.join("filters/sub")).expect("dir");
        std::fs::write(path(&dir), text).expect("startup");
        std::fs::write(dir.join("collectors/errors.yaml"), "name: errors\n").expect("file");
        let (_, problem, _) = check(&dir, &Checks::BASIC).expect("checked");
        let problem = problem.expect("the filter's file is missing");
        assert!(
            problem.contains("filters: filters/sub/prompt.yaml"),
            "{problem}"
        );
        assert!(!problem.contains("collectors"), "{problem}");
        // The caller says what a definition is, and whether it names panes.
        std::fs::write(
            dir.join("filters/sub/prompt.yaml"),
            "name: errors\npanes: [3]\n",
        )
        .expect("file");
        let checks = Checks {
            script: Checks::BASIC.script,
            definition: &|kind, text| {
                let name = name_of(text)?;
                if kind == Kind::Collector && !text.contains("when") {
                    return Err("needs when".into());
                }
                Ok(Defined {
                    name,
                    panes: text.contains("panes"),
                })
            },
        };
        let (_, problem, notes) = check(&dir, &checks).expect("checked");
        assert_eq!(
            problem.as_deref(),
            Some("collectors: collectors/errors.yaml: needs when")
        );
        assert_eq!(
            notes,
            ["filters/sub/prompt.yaml: names panes by number, which differ on every machine"]
        );
        // The stamp sees a definition change.
        let before = stamp(&dir);
        assert_eq!(before.len(), 3, "{before:?}");
        std::fs::write(
            dir.join("collectors/errors.yaml"),
            "name: errors\nwhen: {}\n",
        )
        .expect("file");
        assert_ne!(stamp(&dir), before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_definition_is_declared_keeping_every_line() {
        let text = format!("{TWO}\n# Rows.\ncollectors:\n  - file: collectors/a.yaml\n\n# end\n");
        let out = with_declared(&text, COLLECTORS, "collectors/b.yaml").expect("added");
        assert_eq!(
            out,
            format!(
                "{TWO}\n# Rows.\ncollectors:\n  - file: collectors/a.yaml\n  - file: collectors/b.yaml\n\n# end\n"
            )
        );
        let out = with_declared(&out, FILTERS, "filters/f.yaml").expect("a new key");
        assert!(
            out.ends_with("# end\nfilters:\n  - file: filters/f.yaml\n"),
            "{out}"
        );
        assert_eq!(parse(&out, None).expect("parse").scripts.len(), 2);
        assert!(
            with_declared(&out, FILTERS, "filters/f.yaml")
                .expect_err("twice")
                .contains("already declares")
        );
        assert!(
            with_declared("filters: []\n", FILTERS, "filters/f.yaml")
                .expect_err("flow style")
                .contains("by hand")
        );
        assert_eq!(
            with_declared("", COLLECTORS, "collectors/a.yaml").expect("empty"),
            "collectors:\n  - file: collectors/a.yaml\n"
        );
    }

    #[test]
    fn an_entry_is_added_keeping_every_line() {
        let more = Script {
            name: "watch".into(),
            file: "scripts/watch.luau".into(),
            methods: vec!["terminal.read".into()],
            panes: vec![],
            all_panes: true,
            events: vec![],
            call_ms: Some(30),
        };
        // To a file with entries, comments and a key after them.
        let text = format!("{TWO}\n# Later.\nother: {{}}\n");
        // (`other` is not a key of this file; only the text matters here.)
        let added = with_script(TWO, &more).expect("added");
        assert!(added.starts_with(TWO.trim_end()), "{added}");
        assert_eq!(parse(&added, None).expect("reads").scripts[2], more);
        assert!(
            with_script(&text, &more).is_err(),
            "an unknown key is refused first"
        );
        // To no file, and to one with only a comment.
        let fresh = with_script("", &more).expect("fresh");
        assert_eq!(
            fresh,
            "scripts:\n  - name: watch\n    file: scripts/watch.luau\n    methods: [terminal.read]\n    all_panes: true\n    call_ms: 30\n"
        );
        let commented = with_script("# mine\n", &more).expect("commented");
        assert!(commented.starts_with("# mine\nscripts:\n  - name: watch\n"));
        // The same name twice, and a list written inline, are refused.
        assert!(with_script(&added, &more).is_err());
        assert!(with_script("scripts: []\n", &more).is_err());
        // Blank lines and a comment after the block stay after the entry.
        let tail = "scripts:\n  - name: a\n    file: scripts/a.luau\n\n# end\n";
        let got = with_script(tail, &more).expect("tail");
        assert!(got.ends_with("    call_ms: 30\n\n# end\n"), "{got}");
        assert_eq!(parse(&got, None).expect("reads").scripts.len(), 2);
    }
}
