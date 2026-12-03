//! `dream env clone`: an environment from a repository onto a machine
//! that has none. The repository is cloned beside the configuration
//! directory with the user's git and credentials, checked there, and
//! only then moved into place, so a clone that fails or does not
//! validate changes nothing.

use std::path::{Path, PathBuf};

use serde::Serialize;
use workspace_config::env::ENV_FILE;

use crate::git::{self, Git};
use crate::{Environment, Problem, Save};

/// What `clone_from` did.
#[derive(Debug, Clone, Serialize)]
pub struct Cloned {
    pub url: String,
    /// The save the environment is at.
    pub now: Save,
    /// How many saves came with it.
    pub saves: usize,
    /// Where the configuration directory that was there went.
    pub moved_aside: Option<PathBuf>,
}

/// Whether `dir` holds anything.
fn occupied(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|mut d| d.next().is_some())
}

/// `dir` with `suffix` after its name, beside it.
fn beside(dir: &Path, prefix: &str, suffix: &str) -> PathBuf {
    let name = dir
        .file_name()
        .map_or_else(|| "dreamer".into(), |n| n.to_string_lossy().into_owned());
    dir.with_file_name(format!("{prefix}{name}{suffix}"))
}

/// Now, in UTC, as `20261203-141502`.
fn stamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (days, rest) = (secs / 86_400, secs % 86_400);
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}",
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60
    )
}

impl Environment {
    /// Clone the environment at `url` into the configuration directory.
    /// A directory that holds anything is refused unless `replace`, which
    /// moves it aside first. `check` validates the files before they are
    /// moved into place; with any problem nothing is changed.
    pub fn clone_from(
        &self,
        url: &str,
        check: &dyn Fn(&Path) -> Vec<Problem>,
        replace: bool,
    ) -> Result<Cloned, String> {
        let dir = self.git.dir.clone();
        let there = occupied(&dir);
        if there && !replace {
            return Err(format!(
                "{} already holds a configuration, so nothing was changed. \
                 `dream env clone {url} --replace` moves it aside first; \
                 to bring another machine's saves into this one instead, use `dream env pull`",
                dir.display()
            ));
        }
        let parent = dir
            .parent()
            .ok_or_else(|| format!("{} has no parent directory", dir.display()))?
            .to_path_buf();
        std::fs::create_dir_all(&parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        let scratch = beside(&dir, ".", &format!(".clone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        let cleanup = |why: String| {
            let _ = std::fs::remove_dir_all(&scratch);
            why
        };

        // The user's git and its credentials, as for a push or a pull.
        let outside = Git {
            dir: parent,
            env: self.git.env.clone(),
        };
        let mut c = outside.command();
        c.env_remove("GIT_TERMINAL_PROMPT");
        for (k, v) in &self.git.env {
            c.env(k, v);
        }
        let out = c
            .args(["clone", "-q", "--", url])
            .arg(&scratch)
            .output()
            .map_err(|e| format!("git: {e}"))?;
        if !out.status.success() {
            return Err(cleanup(git::failure(&["clone"], &out)));
        }
        let cloned = Environment {
            git: Git {
                dir: scratch.clone(),
                env: self.git.env.clone(),
            },
        };
        let Some(now) = cloned.head().map_err(cleanup)? else {
            return Err(cleanup(format!(
                "{url} has no saves yet: `dream env publish` on the machine that has the environment sends them"
            )));
        };
        if !scratch.join(ENV_FILE).is_file() {
            return Err(cleanup(format!(
                "{url} is not a Dreamer environment (it has no {ENV_FILE}), so nothing was changed"
            )));
        }
        let problems = check(&scratch);
        if !problems.is_empty() {
            let mut e = format!("what {url} holds does not validate here, so nothing was changed:");
            for p in problems {
                let file = p.file.strip_prefix(&scratch).unwrap_or(&p.file);
                // A message that names the file names it where it will be.
                let message = p.message.replace(&format!("{}/", scratch.display()), "");
                e.push_str(&format!("\n  {}: {message}", file.display()));
            }
            return Err(cleanup(e));
        }
        let saves = cloned
            .git
            .run(&["rev-list", "--count", "HEAD"])
            .map_err(cleanup)?
            .trim()
            .parse()
            .unwrap_or(1);

        let moved_aside = if there {
            let aside = beside(&dir, "", &format!(".before-clone-{}", stamp()));
            std::fs::rename(&dir, &aside).map_err(|e| {
                cleanup(format!(
                    "could not move {} to {}: {e}",
                    dir.display(),
                    aside.display()
                ))
            })?;
            Some(aside)
        } else {
            // An empty directory is in the way of the rename.
            let _ = std::fs::remove_dir(&dir);
            None
        };
        if let Err(e) = std::fs::rename(&scratch, &dir) {
            // Put back what was there.
            if let Some(aside) = &moved_aside {
                let _ = std::fs::rename(aside, &dir);
            }
            return Err(cleanup(format!(
                "could not put the clone at {}: {e}; nothing was changed",
                dir.display()
            )));
        }
        Ok(Cloned {
            url: url.to_owned(),
            now,
            saves,
            moved_aside,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stamp_is_a_date_and_a_time() {
        let s = stamp();
        assert_eq!(s.len(), 15, "{s}");
        assert_eq!(s.as_bytes()[8], b'-');
        let year: u32 = s[..4].parse().expect("year");
        let month: u32 = s[4..6].parse().expect("month");
        let day: u32 = s[6..8].parse().expect("day");
        assert!(
            year >= 2026 && (1..=12).contains(&month) && (1..=31).contains(&day),
            "{s}"
        );
    }
}
