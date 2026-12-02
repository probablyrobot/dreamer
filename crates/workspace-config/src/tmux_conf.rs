//! `tmux.conf` in the configuration directory: what Dreamer's own tmux
//! server reads (`tmux.config: dreamer`, the default).
//!
//! It is the user's file like the rest of the configuration: versioned
//! with the environment and edited by hand. Dreamer writes it once, from
//! [`STARTER`], when it is missing, and never overwrites it.

use std::path::{Path, PathBuf};

/// The file's name in the configuration directory.
pub const FILE: &str = "tmux.conf";

/// What Dreamer writes when the file is missing: settings tuned for a
/// terminal that drives tmux in control mode.
pub const STARTER: &str = include_str!("tmux.conf");

/// `<dir>/tmux.conf`.
pub fn path(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

/// `<dir>/tmux.conf`, written from [`STARTER`] first when it is missing.
/// An existing file is left exactly as it is.
pub fn ensure(dir: &Path) -> std::io::Result<PathBuf> {
    let file = path(dir);
    if file.exists() {
        return Ok(file);
    }
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".{FILE}.tmp-{}", std::process::id()));
    std::fs::write(&tmp, STARTER)?;
    // Another writer may have put one there meanwhile: keep theirs.
    if file.exists() {
        let _ = std::fs::remove_file(&tmp);
        return Ok(file);
    }
    std::fs::rename(&tmp, &file)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_starter_is_written_once_and_never_over_an_edit() {
        let dir = std::env::temp_dir().join(format!("dreamer-tmux-conf-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let f = ensure(&dir).expect("written");
        assert_eq!(std::fs::read_to_string(&f).expect("read"), STARTER);
        std::fs::write(&f, "set -s escape-time 5\n").expect("edit");
        ensure(&dir).expect("again");
        assert_eq!(
            std::fs::read_to_string(&f).expect("read"),
            "set -s escape-time 5\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_starter_sets_what_dreamer_relies_on() {
        for line in [
            "set -s escape-time 0",
            "set -s extended-keys on",
            "set -s extended-keys-format csi-u",
            "set -s focus-events on",
            "set -g default-terminal tmux-256color",
            "set -g history-limit 100000",
        ] {
            assert!(STARTER.lines().any(|l| l == line), "{line}");
        }
    }
}
