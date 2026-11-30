//! Apps that ship with Dreamer. They are not installed into the
//! configuration directory (that is the user's, and versioned): their
//! files are unpacked under the data directory, and an app name that
//! nothing installed has resolves to one of them. An installed app of
//! the same name wins.

use std::path::PathBuf;

/// A built-in app: its name (its id) and its files, by path in the
/// package.
#[derive(Debug, Clone, Copy)]
pub struct Builtin {
    pub name: &'static str,
    pub files: &'static [(&'static str, &'static str)],
}

/// Every app that ships with Dreamer.
pub const BUILTINS: &[Builtin] = &[Builtin {
    name: "dreamer.notifications",
    files: &[(
        "app.toml",
        include_str!("../builtin/notifications/app.toml"),
    )],
}];

/// Where built-in apps are unpacked: `<data dir>/builtin-apps`.
pub fn dir() -> PathBuf {
    platform::data_dir().join("builtin-apps")
}

/// Built-in app `name`'s folder, with its files written when they are
/// missing or are another version's. `None` when no built-in has that
/// name, the folder cannot be written, or a test's daemon was given no
/// data directory of its own (it never writes to the user's).
pub fn ensure(name: &str) -> Option<PathBuf> {
    let b = BUILTINS.iter().find(|b| b.name == name)?;
    let private = |v: &str| std::env::var_os(v).is_some();
    if private("DREAMER_FORBID_DEFAULT_TMUX") && !private("DREAMER_DATA_DIR") {
        return None;
    }
    let folder = dir().join(b.name);
    for (rel, text) in b.files {
        let path = folder.join(rel);
        if std::fs::read_to_string(&path).is_ok_and(|have| have == *text) {
            continue;
        }
        std::fs::create_dir_all(path.parent()?).ok()?;
        std::fs::write(&path, text).ok()?;
    }
    Some(folder)
}

/// The folder of app `name`: the installed one
/// (`<config dir>/apps/<name>`), else the built-in of that name.
pub fn app_folder(name: &str) -> Option<PathBuf> {
    let installed = crate::config_dir().map(|d| d.join("apps").join(name));
    match installed {
        Some(dir) if dir.join("app.toml").is_file() => Some(dir),
        _ => ensure(name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_builtin_has_a_manifest_naming_itself() {
        for b in BUILTINS {
            let manifest = b
                .files
                .iter()
                .find(|(p, _)| *p == "app.toml")
                .map(|(_, t)| *t)
                .unwrap_or_else(|| panic!("{} has no app.toml", b.name));
            assert!(
                manifest.contains(&format!("id = \"{}\"", b.name)),
                "{}'s manifest has another id",
                b.name
            );
        }
    }
}
