//! Supervised extensions: `<config dir>/extensions.yaml` (see
//! `docs/extensions.md`).
//!
//! Each entry names a program the daemon runs and supervises, and the
//! narrow grant its connection holds. The grant is the user's decision,
//! written here; nothing the extension sends can widen it. Unknown keys
//! and invalid values are errors with a location.
//!
//! `extensions.yaml` is versioned with the environment, so what differs
//! per machine goes in `<config dir>/local/extensions.yaml`, which never
//! is: per extension name, the command, the directory, whether it runs,
//! and the pane numbers of its grant. In either file a command or a
//! directory may start with `~` and hold `${env:VAR}`.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::ConfigError;

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExtensionGrant {
    /// Methods the extension may call: exact names or `service.*`.
    #[serde(default)]
    pub methods: Vec<String>,
    /// Panes it may read, follow, type into, or act on.
    #[serde(default)]
    pub panes: Vec<u32>,
    /// Every pane, a window, a session, or a host.
    #[serde(default)]
    pub all_panes: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Extension {
    /// A label, unique among extensions; also its log file's name.
    pub name: String,
    /// The exact program and arguments: no shell.
    pub argv: Vec<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub grant: ExtensionGrant,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    extensions: Vec<Extension>,
}

/// What one machine changes about an extension of `extensions.yaml`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Local {
    /// The extension's name in `extensions.yaml`.
    pub name: String,
    #[serde(default)]
    pub argv: Option<Vec<String>>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
    /// The pane numbers of its grant, in place of the versioned file's.
    #[serde(default)]
    pub panes: Option<Vec<u32>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct LocalFile {
    #[serde(default)]
    extensions: Vec<Local>,
}

/// `<config dir>/extensions.yaml`.
pub fn extensions_path() -> Option<PathBuf> {
    crate::config_dir().map(|d| d.join("extensions.yaml"))
}

/// `<dir>/local/extensions.yaml`: this machine's changes, never versioned.
pub fn local_path(dir: &Path) -> PathBuf {
    dir.join("local").join("extensions.yaml")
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

pub fn parse_extensions(text: &str, origin: Option<&Path>) -> Result<Vec<Extension>, ConfigError> {
    let file: File = if text.trim().is_empty() {
        File::default()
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
    for (i, x) in file.extensions.iter().enumerate() {
        let at = |field: &str| format!("extensions[{i}].{field}");
        let label = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
        if x.name.is_empty() || !x.name.chars().all(label) || x.name.starts_with('.') {
            return Err(error(
                origin,
                at("name"),
                "must be letters, digits, `-`, `_`, or `.`, not starting with `.`".into(),
            ));
        }
        if !seen.insert(x.name.as_str()) {
            return Err(error(
                origin,
                at("name"),
                format!("`{}` is used by another extension", x.name),
            ));
        }
        if x.argv.is_empty() || x.argv[0].is_empty() {
            return Err(error(origin, at("argv"), "needs the program to run".into()));
        }
        if x.argv.iter().any(|a| a.contains('\0')) {
            return Err(error(
                origin,
                at("argv"),
                "arguments cannot contain NUL".into(),
            ));
        }
        for m in &x.grant.methods {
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
                    at("grant.methods"),
                    format!("`{m}` is not a method name or `service.*`"),
                ));
            }
        }
    }
    Ok(file.extensions)
}

/// Parse `local/extensions.yaml`: this machine's changes, by name.
pub fn parse_local(text: &str, origin: Option<&Path>) -> Result<Vec<Local>, ConfigError> {
    let file: LocalFile = if text.trim().is_empty() {
        LocalFile::default()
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
    for (i, x) in file.extensions.iter().enumerate() {
        let at = |field: &str| format!("extensions[{i}].{field}");
        if !seen.insert(x.name.as_str()) {
            return Err(error(
                origin,
                at("name"),
                format!("`{}` is listed twice", x.name),
            ));
        }
        if let Some(argv) = &x.argv {
            if argv.is_empty() || argv[0].is_empty() {
                return Err(error(origin, at("argv"), "needs the program to run".into()));
            }
            if argv.iter().any(|a| a.contains('\0')) {
                return Err(error(
                    origin,
                    at("argv"),
                    "arguments cannot contain NUL".into(),
                ));
            }
        }
    }
    Ok(file.extensions)
}

/// `text` with `~` at its start replaced by `home`, and each
/// `${env:VAR}` by what `env` gives for `VAR`. A variable that is not
/// set is an error that names it; nothing else is expanded, and no shell
/// is involved.
pub fn expand(
    text: &str,
    env: &dyn Fn(&str) -> Option<String>,
    home: Option<&Path>,
) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = text;
    if let Some(after) = text.strip_prefix('~')
        && (after.is_empty() || after.starts_with('/'))
    {
        let home = home.ok_or("`~` needs a home directory, and HOME is not set")?;
        out.push_str(&home.to_string_lossy());
        rest = after;
    }
    const OPEN: &str = "${env:";
    while let Some(at) = rest.find(OPEN) {
        out.push_str(&rest[..at]);
        let after = &rest[at + OPEN.len()..];
        let end = after
            .find('}')
            .ok_or_else(|| format!("`{OPEN}` without a closing `}}`"))?;
        let name = &after[..end];
        let named = !name.is_empty()
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && !name.starts_with(|c: char| c.is_ascii_digit());
        if !named {
            return Err(format!("`{OPEN}{name}}}` does not name a variable"));
        }
        out.push_str(
            &env(name).ok_or_else(|| format!("the environment variable `{name}` is not set"))?,
        );
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// The extensions as this machine runs them: `base` (the versioned
/// file's) with `local` laid over it by name, then `~` and `${env:VAR}`
/// expanded in every command and directory. An overlay entry for a name
/// `base` does not have is an error.
pub fn resolve(
    mut base: Vec<Extension>,
    local: &[Local],
    origins: (Option<&Path>, Option<&Path>),
    env: &dyn Fn(&str) -> Option<String>,
    home: Option<&Path>,
) -> Result<Vec<Extension>, ConfigError> {
    let (base_origin, local_origin) = origins;
    let mut from_local = vec![(false, false); base.len()];
    for (i, l) in local.iter().enumerate() {
        let Some(at) = base.iter().position(|x| x.name == l.name) else {
            return Err(error(
                local_origin,
                format!("extensions[{i}].name"),
                format!("`{}` is not an extension in extensions.yaml", l.name),
            ));
        };
        let x = &mut base[at];
        if let Some(argv) = &l.argv {
            x.argv = argv.clone();
            from_local[at].0 = true;
        }
        if let Some(cwd) = &l.cwd {
            x.cwd = Some(cwd.clone());
            from_local[at].1 = true;
        }
        if let Some(enabled) = l.enabled {
            x.enabled = enabled;
        }
        if let Some(panes) = &l.panes {
            x.grant.panes = panes.clone();
        }
    }
    for (i, x) in base.iter_mut().enumerate() {
        let (argv_local, cwd_local) = from_local[i];
        // The error names the file the text came from; the index is the
        // extension's in the versioned file, where its name is.
        let origin = |local: bool| if local { local_origin } else { base_origin };
        let name = x.name.clone();
        for a in &mut x.argv {
            *a = expand(a, env, home)
                .map_err(|why| error(origin(argv_local), format!("`{name}`: argv"), why))?;
        }
        if let Some(cwd) = &mut x.cwd {
            *cwd = expand(cwd, env, home)
                .map_err(|why| error(origin(cwd_local), format!("`{name}`: cwd"), why))?;
        }
        if x.argv[0].is_empty() {
            return Err(error(
                origin(argv_local),
                format!("`{name}`: argv"),
                "the program's name is empty after expansion".into(),
            ));
        }
    }
    Ok(base)
}

fn read(path: &Path) -> Result<Option<String>, ConfigError> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(error(Some(path), String::new(), e.to_string())),
    }
}

/// The extensions of configuration directory `dir` as this machine runs
/// them: `extensions.yaml`, with `local/extensions.yaml` laid over it and
/// the process's environment and home directory expanded. None when
/// neither file exists; an error when one is invalid.
pub fn load_extensions_in(dir: &Path) -> Result<Vec<Extension>, ConfigError> {
    let path = dir.join("extensions.yaml");
    let base = match read(&path)? {
        Some(text) => parse_extensions(&text, Some(&path))?,
        None => Vec::new(),
    };
    let local_file = local_path(dir);
    let local = match read(&local_file)? {
        Some(text) => parse_local(&text, Some(&local_file))?,
        None => Vec::new(),
    };
    let home = std::env::var_os("HOME").map(PathBuf::from);
    resolve(
        base,
        &local,
        (Some(&path), Some(&local_file)),
        &|name| std::env::var(name).ok(),
        home.as_deref(),
    )
}

/// The user's extensions, as this machine runs them (see
/// [`load_extensions_in`]).
pub fn load_extensions() -> Result<Vec<Extension>, ConfigError> {
    match crate::config_dir() {
        Some(dir) => load_extensions_in(&dir),
        None => Ok(Vec::new()),
    }
}

/// What `dream config check` says about the extensions of `dir`: a
/// problem when a file does not parse or the overlay names an unknown
/// extension, and notes for what works but should change.
pub fn check(dir: &Path) -> Vec<(PathBuf, Option<String>, Vec<String>)> {
    let path = dir.join("extensions.yaml");
    let local_file = local_path(dir);
    let mut out = Vec::new();
    let base = match read(&path) {
        Ok(Some(text)) => match parse_extensions(&text, Some(&path)) {
            Ok(base) => {
                // Pane numbers are another machine's: say so, and how to
                // keep them.
                let notes = base
                    .iter()
                    .filter(|x| !x.grant.panes.is_empty())
                    .map(|x| {
                        format!(
                            "`{}`: grant.panes names panes by number, which differ on every machine; move them to `panes:` for `{}` in local/extensions.yaml, or use all_panes",
                            x.name, x.name
                        )
                    })
                    .collect();
                out.push((path.clone(), None, notes));
                Some(base)
            }
            Err(e) => {
                out.push((path.clone(), Some(e.to_string()), Vec::new()));
                None
            }
        },
        Ok(None) => Some(Vec::new()),
        Err(e) => {
            out.push((path.clone(), Some(e.to_string()), Vec::new()));
            None
        }
    };
    let local = match read(&local_file) {
        Ok(Some(text)) => match parse_local(&text, Some(&local_file)) {
            Ok(local) => Some(local),
            Err(e) => {
                out.push((local_file.clone(), Some(e.to_string()), Vec::new()));
                None
            }
        },
        Ok(None) => None,
        Err(e) => {
            out.push((local_file.clone(), Some(e.to_string()), Vec::new()));
            None
        }
    };
    let (Some(base), local_given) = (base, local.is_some()) else {
        return out;
    };
    let local = local.unwrap_or_default();
    // An unknown name is the overlay's mistake wherever it is read.
    // What does not expand here is this machine's: the file is fine.
    let known = resolve(
        base.clone(),
        &local,
        (Some(&path), Some(&local_file)),
        &|_| Some(String::new()),
        Some(Path::new("/")),
    );
    let unknown = known.err().map(|e| e.to_string());
    if local_given {
        out.push((local_file.clone(), unknown.clone(), Vec::new()));
    }
    if unknown.is_none() {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        if let Err(e) = resolve(
            base,
            &local,
            (Some(&path), Some(&local_file)),
            &|name| std::env::var(name).ok(),
            home.as_deref(),
        ) {
            let file = e.file.clone().unwrap_or_else(|| path.clone());
            let note = format!("on this machine: {}: {}", e.at, e.message);
            match out.iter_mut().find(|(f, _, _)| *f == file) {
                Some((_, _, notes)) => notes.push(note),
                None => out.push((file, None, vec![note])),
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "extensions:\n  - name: watch\n    argv: [watcher, --config, '~/w.toml', '--at=${env:WHERE}/x']\n    cwd: '${env:WHERE}'\n    grant: { methods: [events.subscribe], panes: [4] }\n  - name: other\n    argv: [other]\n";

    fn env(name: &str) -> Option<String> {
        (name == "WHERE").then(|| "/srv/here".to_owned())
    }

    #[test]
    fn tilde_and_env_expand_and_an_unset_variable_is_named() {
        let home = Path::new("/home/me");
        let x = |t: &str| expand(t, &env, Some(home));
        assert_eq!(x("~").as_deref(), Ok("/home/me"));
        assert_eq!(x("~/bin/tool").as_deref(), Ok("/home/me/bin/tool"));
        // Only at the start, and only as a whole path part.
        assert_eq!(x("a~/b").as_deref(), Ok("a~/b"));
        assert_eq!(x("~user/b").as_deref(), Ok("~user/b"));
        assert_eq!(
            x("${env:WHERE}/a/${env:WHERE}").as_deref(),
            Ok("/srv/here/a//srv/here")
        );
        // Nothing else is touched: no shell.
        assert_eq!(
            x("$HOME `id` $(id) ${x}").as_deref(),
            Ok("$HOME `id` $(id) ${x}")
        );
        let e = x("${env:NOPE}/x").expect_err("unset");
        assert!(e.contains("`NOPE` is not set"), "{e}");
        assert!(x("${env:WHERE").is_err() && x("${env:}").is_err() && x("${env:A B}").is_err());
        assert!(expand("~/x", &env, None).is_err());
    }

    #[test]
    fn the_overlay_replaces_by_name_and_an_unknown_name_is_an_error() {
        let base = parse_extensions(BASE, None).expect("base");
        let local = parse_local(
            "extensions:\n  - name: other\n    argv: ['~/bin/other', -v]\n    cwd: /tmp\n    panes: [9, 2]\n  - name: watch\n    enabled: false\n",
            None,
        )
        .expect("local");
        let home = Path::new("/home/me");
        let got = resolve(base.clone(), &local, (None, None), &env, Some(home)).expect("resolve");
        // The versioned command, expanded; turned off here.
        assert_eq!(
            got[0].argv,
            ["watcher", "--config", "/home/me/w.toml", "--at=/srv/here/x"]
        );
        assert_eq!(got[0].cwd.as_deref(), Some("/srv/here"));
        assert!(!got[0].enabled);
        assert_eq!(got[0].grant.panes, [4]);
        // This machine's command, directory and panes.
        assert_eq!(got[1].argv, ["/home/me/bin/other", "-v"]);
        assert_eq!(got[1].cwd.as_deref(), Some("/tmp"));
        assert!(got[1].enabled);
        assert_eq!(got[1].grant.panes, [9, 2]);
        // No overlay: only the expansion.
        let plain = resolve(base.clone(), &[], (None, None), &env, Some(home)).expect("plain");
        assert!(plain[0].enabled && plain[1].argv == ["other"]);

        let stray =
            parse_local("extensions:\n  - name: nope\n    enabled: false\n", None).expect("parses");
        let e = resolve(base.clone(), &stray, (None, None), &env, Some(home)).expect_err("unknown");
        assert_eq!(e.at, "extensions[0].name");
        assert!(e.message.contains("`nope` is not an extension"), "{e}");
        let e = resolve(base, &[], (None, None), &|_| None, Some(home)).expect_err("unset");
        assert!(e.at.contains("watch") && e.message.contains("WHERE"), "{e}");
        // The overlay's own mistakes.
        for bad in [
            "extensions:\n  - name: a\n    argv: []\n",
            "extensions:\n  - name: a\n  - name: a\n",
            "extensions:\n  - name: a\n    grant: {}\n",
            "extensions:\n  - argv: [x]\n",
        ] {
            assert!(parse_local(bad, None).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_check_notes_pane_numbers_and_what_does_not_expand_here() {
        let dir = std::env::temp_dir().join(format!("dreamer-ext-check-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("local")).expect("dir");
        // Nothing there: nothing to say.
        assert!(check(&dir).is_empty());
        std::fs::write(
            dir.join("extensions.yaml"),
            "extensions:\n  - name: watch\n    argv: ['${env:DREAMER_NO_SUCH_VARIABLE}/w']\n    grant: { panes: [4] }\n",
        )
        .expect("base");
        let r = check(&dir);
        let [(file, problem, notes)] = &r[..] else {
            panic!("{r:?}");
        };
        assert!(
            file.ends_with("extensions.yaml") && problem.is_none(),
            "{r:?}"
        );
        assert!(
            notes
                .iter()
                .any(|n| n.contains("grant.panes") && n.contains("local/extensions.yaml")),
            "{notes:?}"
        );
        assert!(
            notes
                .iter()
                .any(|n| n.contains("on this machine") && n.contains("DREAMER_NO_SUCH_VARIABLE")),
            "{notes:?}"
        );
        // This machine's file gives the command and takes the panes.
        std::fs::write(
            local_path(&dir),
            "extensions:\n  - name: watch\n    argv: [/bin/w]\n    panes: [4]\n",
        )
        .expect("local");
        let r = check(&dir);
        assert_eq!(r.len(), 2, "{r:?}");
        assert!(r.iter().all(|(_, p, _)| p.is_none()), "{r:?}");
        assert!(
            !r.iter()
                .any(|(_, _, n)| n.iter().any(|n| n.contains("on this machine"))),
            "{r:?}"
        );
        assert_eq!(load_extensions_in(&dir).expect("load")[0].argv, ["/bin/w"]);
        // An overlay for an extension that is not there is its problem.
        std::fs::write(
            local_path(&dir),
            "extensions:\n  - name: gone\n    enabled: false\n",
        )
        .expect("local");
        let r = check(&dir);
        let bad = r
            .iter()
            .find(|(f, _, _)| f.ends_with("local/extensions.yaml"))
            .expect("local");
        assert!(
            bad.1.as_deref().is_some_and(|p| p.contains("`gone`")),
            "{r:?}"
        );
        assert!(load_extensions_in(&dir).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_parses_with_defaults_and_typos_are_errors() {
        let x = parse_extensions(
            "extensions:\n  - name: watch\n    argv: [/bin/watcher, --quiet]\n    grant:\n      methods: [events.subscribe, messages.*]\n",
            None,
        )
        .expect("parse");
        assert_eq!(x[0].argv, ["/bin/watcher", "--quiet"]);
        assert!(x[0].enabled);
        assert_eq!(x[0].grant.methods, ["events.subscribe", "messages.*"]);
        assert!(!x[0].grant.all_panes);
        for (bad, at) in [
            (
                "extensions:\n  - name: a\n    argv: [x]\n    gran: {}\n",
                "",
            ),
            (
                "extensions:\n  - name: ../a\n    argv: [x]\n",
                "extensions[0].name",
            ),
            (
                "extensions:\n  - name: a\n    argv: []\n",
                "extensions[0].argv",
            ),
            (
                "extensions:\n  - name: a\n    argv: [x]\n  - name: a\n    argv: [y]\n",
                "extensions[1].name",
            ),
            (
                "extensions:\n  - name: a\n    argv: [x]\n    grant: { methods: ['rm -rf'] }\n",
                "extensions[0].grant.methods",
            ),
        ] {
            let e = parse_extensions(bad, None).expect_err(bad);
            assert_eq!(e.at, at, "{bad}");
        }
    }
}
