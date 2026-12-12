//! How a Dreamer installation was made, told from where its `dream` is,
//! and what a release publishes for the package managers: the facts
//! `dream update` and a host install plan both go by.

use std::path::{Path, PathBuf};

/// The name of Dreamer's package in every package manager.
pub const PACKAGE: &str = "dreamer";

/// The first release with a pacman package.
pub const FIRST_PACMAN: (u64, u64, u64) = (0, 17, 3);

/// `1.2.3` (or `v1.2.3`) as numbers; anything else is `None`.
pub fn version_numbers(version: &str) -> Option<(u64, u64, u64)> {
    let mut parts = version.trim().trim_start_matches('v').split('.');
    let mut next = || parts.next()?.parse::<u64>().ok();
    let v = (next()?, next()?, next()?);
    parts.next().is_none().then_some(v)
}

/// Where an installation's files are, from the path of its `dream`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Layout {
    /// The install script's, on Linux, under this prefix:
    /// `PREFIX/share/dreamer/versions/<version>/bin/dream`.
    Prefix(PathBuf),
    /// `Dreamer.app` on macOS, in this directory.
    App(PathBuf),
    /// Somewhere else: a system package, or a build from source.
    Other,
}

pub fn layout(exe: &Path) -> Layout {
    let up = |n: usize| exe.ancestors().nth(n);
    let named = |n: usize, name: &str| {
        up(n).and_then(Path::file_name).and_then(|f| f.to_str()) == Some(name)
    };
    if named(1, "bin")
        && named(3, "versions")
        && named(4, "dreamer")
        && named(5, "share")
        && let Some(prefix) = up(6)
    {
        return Layout::Prefix(prefix.to_owned());
    }
    // DIR/Dreamer.app/Contents/MacOS/dream
    if named(1, "MacOS")
        && named(2, "Contents")
        && let (Some(app), Some(dir)) = (up(3), up(4))
        && app.extension().is_some_and(|e| e == "app")
    {
        return Layout::App(dir.to_owned());
    }
    Layout::Other
}

/// A package manager a release has a package for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Manager {
    Pacman,
    Dpkg,
    Rpm,
}

impl Manager {
    pub fn name(self) -> &'static str {
        match self {
            Manager::Pacman => "pacman",
            Manager::Dpkg => "dpkg",
            Manager::Rpm => "rpm",
        }
    }

    pub fn from_name(name: &str) -> Option<Manager> {
        [Manager::Pacman, Manager::Dpkg, Manager::Rpm]
            .into_iter()
            .find(|m| m.name() == name)
    }

    /// The package the release of `version` publishes for this manager on
    /// the Rust target `target`, if it publishes one: Linux alone, and
    /// for pacman x86-64 alone, from 0.17.3.
    pub fn package_file(self, version: &str, target: &str) -> Option<String> {
        if !target.ends_with("-unknown-linux-gnu") {
            return None;
        }
        let extension = match self {
            Manager::Pacman => {
                if !target.starts_with("x86_64-") || version_numbers(version)? < FIRST_PACMAN {
                    return None;
                }
                "pkg.tar.zst"
            }
            Manager::Dpkg => "deb",
            Manager::Rpm => "rpm",
        };
        Some(format!("{PACKAGE}-{version}-{target}.{extension}"))
    }

    /// The command that installs the downloaded package `file`, run in
    /// its directory.
    pub fn install_command(self, file: &str) -> String {
        match self {
            Manager::Pacman => format!("sudo pacman -U {file}"),
            Manager::Dpkg => format!("sudo apt install ./{file}"),
            Manager::Rpm => format!("sudo dnf install ./{file}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layout_is_told_from_where_dream_is() {
        assert_eq!(
            layout(Path::new(
                "/home/u/.local/share/dreamer/versions/0.9.0/bin/dream"
            )),
            Layout::Prefix("/home/u/.local".into())
        );
        assert_eq!(
            layout(Path::new("/Applications/Dreamer.app/Contents/MacOS/dream")),
            Layout::App("/Applications".into())
        );
        for other in ["/usr/bin/dream", "/src/dreamer/target/debug/dream"] {
            assert_eq!(layout(Path::new(other)), Layout::Other, "{other}");
        }
    }

    #[test]
    fn versions_compare_as_numbers() {
        assert!(version_numbers("0.10.0") > version_numbers("0.9.3"));
        assert_eq!(version_numbers("v1.2.3"), Some((1, 2, 3)));
        for bad in ["1.2", "1.2.3.4", "1.2.x", "latest", ""] {
            assert_eq!(version_numbers(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_release_has_a_package_for_some_managers_and_targets() {
        let (x86, arm, mac) = (
            "x86_64-unknown-linux-gnu",
            "aarch64-unknown-linux-gnu",
            "aarch64-apple-darwin",
        );
        assert_eq!(
            Manager::Pacman.package_file("0.22.0", x86).as_deref(),
            Some("dreamer-0.22.0-x86_64-unknown-linux-gnu.pkg.tar.zst")
        );
        assert_eq!(Manager::Pacman.package_file("0.22.0", arm), None);
        assert_eq!(Manager::Pacman.package_file("0.17.2", x86), None);
        assert_eq!(
            Manager::Dpkg.package_file("0.22.0", arm).as_deref(),
            Some("dreamer-0.22.0-aarch64-unknown-linux-gnu.deb")
        );
        assert_eq!(
            Manager::Rpm.package_file("0.22.0", x86).as_deref(),
            Some("dreamer-0.22.0-x86_64-unknown-linux-gnu.rpm")
        );
        for m in [Manager::Pacman, Manager::Dpkg, Manager::Rpm] {
            assert_eq!(m.package_file("0.22.0", mac), None);
            assert_eq!(Manager::from_name(m.name()), Some(m));
        }
        assert_eq!(
            Manager::Dpkg.install_command("d.deb"),
            "sudo apt install ./d.deb"
        );
    }
}
