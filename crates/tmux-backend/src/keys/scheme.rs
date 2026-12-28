//! The key schemes `dream keys` offers, where each comes from, how each is
//! applied, and the files `dream` and the daemon keep about them.
//!
//! Three are other projects' tmux configuration, fetched when the user
//! asks and kept in Dreamer's data directory; one is written here and
//! shipped. `dream keys` writes the choice; the daemon applies it to
//! Dreamer's own tmux server and writes what came of it.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{Record, Step};
use crate::command::TmuxCommand;

/// Where a scheme comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// A repository on GitHub, fetched over HTTPS.
    Upstream {
        /// `OWNER/NAME`.
        repository: &'static str,
        /// The file of the repository that is run.
        entry: &'static str,
        /// What running it means, said before the first use.
        runs: &'static str,
        /// Programs it needs on `PATH`.
        needs: &'static [&'static str],
        license: &'static str,
    },
    /// Written in this repository.
    Shipped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scheme {
    pub name: &'static str,
    pub what: &'static str,
    pub origin: Origin,
}

pub const OH_MY_TMUX: &str = "oh-my-tmux";
pub const SENSIBLE: &str = "sensible";
pub const PAIN_CONTROL: &str = "pain-control";
pub const ZELLIJ: &str = "zellij";

pub const SCHEMES: &[Scheme] = &[
    Scheme {
        name: OH_MY_TMUX,
        what: "Oh my tmux: a complete tmux configuration, with its own status line",
        origin: Origin::Upstream {
            repository: "gpakosz/.tmux",
            entry: ".tmux.conf",
            runs: "a tmux configuration that runs shell commands (sh, perl, sed, awk) in tmux's server, some of them for as long as it is in use",
            needs: &["sh", "perl", "sed", "awk"],
            license: "MIT or WTFPL v2",
        },
    },
    Scheme {
        name: SENSIBLE,
        what: "tmux-sensible: a small set of options and a few keys",
        origin: Origin::Upstream {
            repository: "tmux-plugins/tmux-sensible",
            entry: "sensible.tmux",
            runs: "a bash script that sets tmux options and binds keys",
            needs: &["bash"],
            license: "MIT",
        },
    },
    Scheme {
        name: PAIN_CONTROL,
        what: "tmux-pain-control: | and - split, h j k l move, H J K L resize",
        origin: Origin::Upstream {
            repository: "tmux-plugins/tmux-pain-control",
            entry: "pain_control.tmux",
            runs: "a bash script that binds keys",
            needs: &["bash"],
            license: "MIT",
        },
    },
    Scheme {
        name: ZELLIJ,
        what: "Keys in Zellij's manner: a key enters a mode for panes, tabs, resizing, moving, scrolling or the session",
        origin: Origin::Shipped,
    },
];

/// The shipped scheme's configuration.
pub const ZELLIJ_CONF: &str = include_str!("zellij.conf");

pub fn find(name: &str) -> Option<&'static Scheme> {
    SCHEMES.iter().find(|s| s.name == name)
}

/// The names, for a message.
pub fn names() -> String {
    SCHEMES
        .iter()
        .map(|s| s.name)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Where the repositories are. `DREAMER_KEYS_URL` names another place
/// that serves the same paths (a mirror, or a test).
pub fn base_url() -> String {
    std::env::var("DREAMER_KEYS_URL").unwrap_or_else(|_| "https://github.com".into())
}

/// What the user chose: a scheme, or their own keys. `serial` grows with
/// every choice, so the daemon's answer is told from an earlier one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub scheme: Option<String>,
    pub serial: u64,
}

/// What the daemon did about a choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Done {
    /// The scheme is applied to the running server.
    Applied,
    /// The server has the user's own keys.
    Own,
    /// No server of Dreamer's runs; one started later gets the choice.
    Waiting,
    /// The daemon drives a server that is not Dreamer's own.
    Refused,
    /// The scheme could not be applied; the server has the user's own.
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outcome {
    /// The choice this answers.
    pub serial: u64,
    pub scheme: Option<String>,
    pub done: Done,
    /// The version applied: a commit, or Dreamer's version.
    pub version: Option<String>,
    pub message: String,
    /// After going back: what the server has that differs from what was
    /// recorded. Empty when it is exactly as recorded.
    pub differences: Vec<String>,
    /// Seconds since the epoch.
    pub at: u64,
}

/// A fetched scheme: where from, and which commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fetched {
    pub url: String,
    /// The tag fetched, or `None` for the default branch's head.
    pub tag: Option<String>,
    pub commit: String,
    /// Seconds since the epoch.
    pub at: u64,
}

/// The names the schemes are known to add to the server's environment
/// (Oh my tmux sets them, and Dreamer the first three for it). Removed
/// when the record that would have named them is lost.
pub const ENVIRONMENT: &[&str] = &[
    "TMUX_CONF",
    "TMUX_CONF_LOCAL",
    "TMUX_PLUGIN_MANAGER_PATH",
    "TMUX_PROGRAM",
    "TMUX_SOCKET",
    "TMUX_SHELL",
];

/// The record of the user's own state, made before the first scheme was
/// applied and kept until they are back on their own keys, and the scheme
/// applied over it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Applied {
    pub scheme: String,
    pub version: String,
    /// The size and time of the tmux configuration file the server had
    /// read when the record was made.
    pub conf: Option<(u64, u64)>,
    /// The same of the file as the server last read it: saved while a
    /// scheme is in use, it is read again under the scheme, and the record
    /// stays as it was made.
    pub read: Option<(u64, u64)>,
    /// Whether the scheme was applied to the end. A daemon that stopped
    /// half way left `false`.
    pub complete: bool,
    pub record: Record,
    /// Environment variables the scheme changed, with the values they had.
    pub environment: std::collections::BTreeMap<String, String>,
}

/// Dreamer's folders for key schemes.
#[derive(Debug, Clone)]
pub struct Dirs {
    /// `<state>/keys`: the choice, the daemon's answer, and the record.
    pub state: PathBuf,
    /// `<data>/keys`: the schemes.
    pub data: PathBuf,
}

impl Dirs {
    pub fn new(state_dir: &Path, data_dir: &Path) -> Dirs {
        Dirs {
            state: state_dir.join("keys"),
            data: data_dir.join("keys"),
        }
    }

    pub fn choice(&self) -> PathBuf {
        self.state.join("choice.json")
    }

    pub fn outcome(&self) -> PathBuf {
        self.state.join("outcome.json")
    }

    pub fn applied(&self) -> PathBuf {
        self.state.join("record.json")
    }

    /// Where the commands that put a record back are written.
    pub fn script(&self) -> PathBuf {
        self.state.join("restore.tmux")
    }

    /// A scheme's folder.
    pub fn home(&self, name: &str) -> PathBuf {
        self.data.join(name)
    }

    /// The fetched repository of a scheme.
    pub fn checkout(&self, name: &str) -> PathBuf {
        self.home(name).join("repo")
    }

    pub fn fetched_file(&self, name: &str) -> PathBuf {
        self.home(name).join("source.json")
    }

    pub fn read_choice(&self) -> Choice {
        read(&self.choice()).unwrap_or_default()
    }

    pub fn read_outcome(&self) -> Option<Outcome> {
        read(&self.outcome())
    }

    pub fn read_applied(&self) -> Option<Applied> {
        read(&self.applied())
    }

    pub fn fetched(&self, name: &str) -> Option<Fetched> {
        read(&self.fetched_file(name)).filter(|_: &Fetched| self.checkout(name).is_dir())
    }

    /// The version of `scheme` that would be applied now: the fetched
    /// commit, or this Dreamer's version for the shipped one. `None` when
    /// it has not been fetched.
    pub fn version(&self, scheme: &Scheme) -> Option<String> {
        match scheme.origin {
            Origin::Shipped => Some(env!("CARGO_PKG_VERSION").to_owned()),
            Origin::Upstream { .. } => self.fetched(scheme.name).map(|f| f.commit),
        }
    }
}

fn read<T: for<'a> Deserialize<'a>>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Write `value` at `path` whole (a temporary file, then a rename), for
/// its owner only.
pub fn write<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
    let dir = path.parent().ok_or("no folder")?;
    let said = |e: std::io::Error| format!("{}: {e}", path.display());
    std::fs::create_dir_all(dir).map_err(said)?;
    let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    let tmp = dir.join(format!(
        ".{}.tmp-{}",
        path.file_name().unwrap_or_default().to_string_lossy(),
        std::process::id()
    ));
    let text = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(said)?;
    std::io::Write::write_all(&mut f, &text).map_err(said)?;
    drop(f);
    std::fs::rename(&tmp, path).map_err(said)
}

/// Whether `program` is on `PATH`.
pub fn on_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|d| d.join(program).is_file()))
}

/// The steps that apply `scheme`, after writing the files of Dreamer's
/// they need. `tmux` is the program the daemon runs.
pub fn steps(
    scheme: &Scheme,
    dirs: &Dirs,
    tmux: &Path,
    conf: Option<&Path>,
) -> Result<Vec<Step>, String> {
    let home = dirs.home(scheme.name);
    let Origin::Upstream { entry, needs, .. } = scheme.origin else {
        // Written again each time: this Dreamer's.
        let file = home.join("zellij.conf");
        std::fs::create_dir_all(&home)
            .and_then(|()| std::fs::write(&file, ZELLIJ_CONF))
            .map_err(|e| format!("{}: {e}", file.display()))?;
        return Ok(vec![Step::Source(file)]);
    };
    let missing: Vec<&str> = needs.iter().copied().filter(|p| !on_path(p)).collect();
    if !missing.is_empty() {
        return Err(format!(
            "{} needs {}, which this machine does not have on PATH",
            scheme.name,
            missing.join(" and ")
        ));
    }
    let entry = dirs.checkout(scheme.name).join(entry);
    if dirs.fetched(scheme.name).is_none() || !entry.is_file() {
        return Err(format!(
            "{} is not downloaded; `dream keys use {}` fetches it",
            scheme.name, scheme.name
        ));
    }
    if scheme.name == OH_MY_TMUX {
        // As its README says for a place other than the home folder: the
        // configuration stays where it was fetched, and its `.local` file
        // is a copy to edit. `TMUX_CONF` and `TMUX_CONF_LOCAL` in tmux's
        // environment are where it looks before it searches the home
        // folder.
        let local = home.join("tmux.conf.local");
        if !local.exists() {
            let sample = dirs.checkout(scheme.name).join(".tmux.conf.local");
            std::fs::copy(&sample, &local).map_err(|e| format!("{}: {e}", sample.display()))?;
        }
        let env = |name: &str, value: &Path| Step::Environment {
            name: name.into(),
            value: value.display().to_string(),
        };
        return Ok(vec![
            env("TMUX_CONF", &entry),
            env("TMUX_CONF_LOCAL", &local),
            // Plugins a person adds to the `.local` file go here, not
            // under the fetched copy an update replaces.
            env("TMUX_PLUGIN_MANAGER_PATH", &home.join("plugins")),
            Step::Source(entry),
        ]);
    }
    // A tpm plugin: a script that calls `tmux`.
    let mut env: Vec<(String, OsString)> = Vec::new();
    if tmux.components().count() > 1 {
        // The `tmux` it calls is the one the daemon runs.
        let bin = dirs.state.join("bin");
        let link = bin.join("tmux");
        let program = std::fs::canonicalize(tmux).unwrap_or_else(|_| tmux.to_owned());
        std::fs::create_dir_all(&bin).map_err(|e| format!("{}: {e}", bin.display()))?;
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&program, &link)
            .map_err(|e| format!("{}: {e}", link.display()))?;
        let mut path = vec![bin];
        path.extend(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        ));
        if let Ok(joined) = std::env::join_paths(path) {
            env.push(("PATH".into(), joined));
        }
    }
    let mut steps = vec![Step::Script {
        path: entry.clone(),
        env: env.clone(),
    }];
    if scheme.name == SENSIBLE {
        // tmux-sensible binds prefix R to read `~/.tmux.conf`, the user's
        // own tmux configuration, into the server. On Dreamer's server
        // that key reads what this server reads: Dreamer's configuration
        // file, and the scheme over it again.
        let reload = home.join("reload.tmux");
        let bind = home.join("reload-key.tmux");
        let mut script = String::new();
        if let Some((_, path)) = env.iter().find(|(n, _)| n == "PATH") {
            script.push_str(&format!("PATH={} ", quoted(&path.to_string_lossy())));
        }
        script.push_str(&quoted(&entry.display().to_string()));
        let key = TmuxCommand::new("bind-key")
            .opt("-N", "Read Dreamer's tmux.conf and tmux-sensible again")
            .arg("R")
            .arg("source-file")
            .arg(reload.display().to_string())
            .encode();
        let mut lines = Vec::new();
        if let Some(conf) = conf {
            lines.push(
                TmuxCommand::new("source-file")
                    .flag("-q")
                    .arg(conf.display().to_string())
                    .encode(),
            );
        }
        lines.push(TmuxCommand::new("run-shell").arg(script).encode());
        lines.push(key.clone());
        lines.push(
            TmuxCommand::new("display-message")
                .arg("Dreamer's tmux.conf and tmux-sensible read again")
                .encode(),
        );
        for (file, text) in [(&reload, lines.join("\n")), (&bind, key)] {
            std::fs::write(file, text + "\n").map_err(|e| format!("{}: {e}", file.display()))?;
        }
        steps.push(Step::Source(bind));
    }
    Ok(steps)
}

/// `text` as one word of a shell command.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_scheme_has_a_name_tmux_takes_as_a_word() {
        for s in SCHEMES {
            assert!(
                s.name.bytes().all(|b| b.is_ascii_lowercase() || b == b'-'),
                "{}",
                s.name
            );
            assert_eq!(find(s.name), Some(s));
        }
        assert_eq!(find("vim"), None);
    }

    #[test]
    fn a_choice_and_its_answer_are_written_whole_and_read_back() {
        let root = std::env::temp_dir().join(format!("dreamer-keys-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dirs = Dirs::new(&root.join("state"), &root.join("data"));
        assert_eq!(dirs.read_choice(), Choice::default());
        let choice = Choice {
            scheme: Some(ZELLIJ.into()),
            serial: 3,
        };
        write(&dirs.choice(), &choice).expect("write");
        assert_eq!(dirs.read_choice(), choice);
        // The shipped scheme needs no download; a fetched one does.
        let zellij = find(ZELLIJ).expect("zellij");
        assert!(dirs.version(zellij).is_some());
        let sensible = find(SENSIBLE).expect("sensible");
        assert_eq!(dirs.version(sensible), None);
        let said = steps(sensible, &dirs, Path::new("tmux"), None);
        if on_path("bash") {
            assert!(said.expect_err("refused").contains("not downloaded"));
        }
        let steps = steps(zellij, &dirs, Path::new("tmux"), None).expect("steps");
        assert_eq!(steps, [Step::Source(dirs.home(ZELLIJ).join("zellij.conf"))]);
        assert_eq!(
            std::fs::read_to_string(dirs.home(ZELLIJ).join("zellij.conf")).expect("conf"),
            ZELLIJ_CONF
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
