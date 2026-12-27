//! Key schemes (`dream keys`): the daemon makes Dreamer's own tmux server
//! match the user's choice, a scheme or their own keys.
//!
//! `dream keys` writes the choice in the state directory; the daemon sees
//! the file change, and also looks when it attaches to the server, when it
//! has started it, and when the tmux configuration file is saved. Before a
//! scheme is applied the server's key tables, options, hooks, and the
//! names in its environment are recorded; going back to the user's own
//! puts exactly that back. The record is made once, before the first
//! scheme, and kept until the user is on their own keys again: no scheme's
//! state is ever recorded as theirs. The server itself is marked with the
//! scheme, so that when the record is lost, going back still works: from
//! tmux's defaults and the configuration file. The scheme is applied after
//! the configuration file, which is never rewritten.
//!
//! Only Dreamer's own server: with any other the choice is refused, and
//! no tmux command is run for it.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tmux_backend::keys::scheme::{self, Applied, Choice, Dirs, Done, Outcome};
use tmux_backend::keys::{Record, ServerId, Target, differences};

use crate::log;
use crate::service::{EndpointConfig, State};

/// How often the choice file is looked at.
const EVERY: Duration = Duration::from_millis(200);

/// How many times a record is put back before what still differs is
/// reported: something a scheme started may still be running.
const TRIES: usize = 5;

/// One settling at a time.
#[derive(Debug, Default)]
pub struct Keys {
    lock: tokio::sync::Mutex<()>,
}

/// Why the server is looked at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The daemon attached to a server that was running.
    Attached,
    /// The daemon started the server, which read its configuration file.
    Started,
    /// `dream keys` wrote a choice.
    Chosen,
    /// The tmux configuration file was saved.
    Configured,
}

impl Why {
    /// Whether the configuration file is read into the server again, as it
    /// is without key schemes.
    fn reads_configuration(self) -> bool {
        matches!(self, Why::Attached | Why::Configured)
    }
}

/// Dreamer's folders for key schemes. `None` for a test daemon that was
/// not given its own state and data directories: it never reads or writes
/// the user's.
fn dirs() -> Option<Dirs> {
    let private = |v: &str| std::env::var_os(v).is_some();
    if private("DREAMER_FORBID_DEFAULT_TMUX")
        && !(private("DREAMER_STATE_DIR") && private("DREAMER_DATA_DIR"))
    {
        return None;
    }
    Some(Dirs::new(&platform::state_dir(), &platform::data_dir()))
}

/// The size and time of the configuration file the server reads.
fn stamp(cfg: &EndpointConfig) -> Option<(u64, u64)> {
    let m = std::fs::metadata(cfg.config_file.as_ref()?).ok()?;
    let at = m
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    Some((m.len(), at.as_millis() as u64))
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| format!("key schemes: {e}"))
}

/// Follow the choice file for the daemon's life.
pub async fn watch(state: Arc<State>) {
    let Some(dirs) = dirs() else { return };
    let file = dirs.choice();
    let seen = |f: &PathBuf| {
        std::fs::metadata(f)
            .ok()
            .map(|m| (m.len(), m.modified().ok()))
    };
    let mut last = seen(&file);
    loop {
        tokio::time::sleep(EVERY).await;
        let now = seen(&file);
        if now != last {
            last = now;
            settle(&state.endpoint_config, &state.keys, Why::Chosen).await;
        }
    }
}

/// Make the server match the choice, and write what came of it.
pub async fn settle(cfg: &EndpointConfig, keys: &Keys, why: Why) {
    let _one = keys.lock.lock().await;
    let Some(dirs) = dirs() else {
        if why.reads_configuration() {
            cfg.apply_config().await;
        }
        return;
    };
    let choice = dirs.read_choice();
    let done = match run(cfg, &dirs, &choice, why).await {
        Ok(done) => done,
        Err(e) => Some(outcome(&choice, Done::Failed, None, e)),
    };
    let Some(done) = done else { return };
    match done.done {
        Done::Failed | Done::Refused => log::warn(format!("key schemes: {}", done.message)),
        _ => log::info(format!("key schemes: {}", done.message)),
    }
    for d in &done.differences {
        log::warn(format!("key schemes: not as recorded: {d}"));
    }
    if let Err(e) = scheme::write(&dirs.outcome(), &done) {
        log::warn(format!("key schemes: {e}"));
    }
}

fn outcome(choice: &Choice, done: Done, version: Option<String>, message: String) -> Outcome {
    Outcome {
        serial: choice.serial,
        scheme: choice.scheme.clone(),
        done,
        version,
        message,
        differences: Vec::new(),
        at: now(),
    }
}

/// `None` when nothing was chosen and nothing is applied: the usual case,
/// which writes nothing.
async fn run(
    cfg: &EndpointConfig,
    dirs: &Dirs,
    choice: &Choice,
    why: Why,
) -> Result<Option<Outcome>, String> {
    // Nothing was ever chosen: nothing to answer.
    let answered = choice.serial == 0
        || dirs
            .read_outcome()
            .is_some_and(|o| o.serial == choice.serial);
    if !cfg.own {
        if why.reads_configuration() {
            cfg.apply_config().await;
        }
        // Never this server, and no tmux command for it.
        return Ok(match &choice.scheme {
            Some(name) => Some(outcome(
                choice,
                Done::Refused,
                None,
                format!(
                    "{name} is not applied: Dreamer drives the tmux server {}, which is not its own. Key schemes change only Dreamer's own server (`tmux.server: dreamer`, the default); yours is left as it is.",
                    cfg.describe()
                ),
            )),
            None if !answered => Some(outcome(
                choice,
                Done::Own,
                None,
                "the tmux server Dreamer drives is not its own; nothing to change".into(),
            )),
            None => None,
        });
    }
    let target = Target {
        program: cfg.program.clone(),
        socket: cfg.socket.clone(),
    };
    let wanted = match &choice.scheme {
        Some(name) => Some(scheme::find(name).ok_or_else(|| {
            format!(
                "`{name}` is not a key scheme (there are {})",
                scheme::names()
            )
        })?),
        None => None,
    };

    // What the server has now, what was applied to this run of it, and
    // the scheme the server itself is marked with.
    let (id, applied, mark) = {
        let (t, d) = (target.clone(), dirs.clone());
        blocking(move || {
            let id = t.identity().ok();
            let mark = id.and_then(|_| t.mark());
            let applied = d.read_applied();
            if applied
                .as_ref()
                .is_some_and(|a| Some(a.record.server) != id)
            {
                // A record of a server that has ended: a server started
                // since has read its configuration and nothing else.
                let _ = std::fs::remove_file(d.applied());
                return (id, None, mark);
            }
            (id, applied, mark)
        })
        .await?
    };
    let Some(id) = id else {
        return Ok(match wanted {
            Some(s) => Some(outcome(
                choice,
                Done::Waiting,
                dirs.version(s),
                format!(
                    "Dreamer's tmux server is not running; it gets {} when it starts",
                    s.name
                ),
            )),
            None if !answered => Some(outcome(
                choice,
                Done::Own,
                None,
                "Dreamer's tmux server is not running; it starts with your own keys".into(),
            )),
            None => None,
        });
    };
    // A scheme is on the server and the record of what was there before
    // it is missing or cannot be read.
    let lost = applied.is_none() && mark.is_some();
    let conf = stamp(cfg);
    let version = wanted.and_then(|s| dirs.version(s));

    match (wanted, &applied) {
        (None, None) if !lost => {
            if why.reads_configuration() {
                cfg.apply_config().await;
            }
            return Ok((!answered).then(|| {
                outcome(
                    choice,
                    Done::Own,
                    None,
                    "Dreamer's tmux server has your own keys and options".into(),
                )
            }));
        }
        (Some(s), Some(a))
            if a.complete
                && a.scheme == s.name
                && Some(&a.version) == version.as_ref()
                && a.read == conf =>
        {
            // In use already, and the configuration file is as it was:
            // reading it again would undo the scheme.
            return Ok((!answered).then(|| {
                outcome(
                    choice,
                    Done::Applied,
                    version.clone(),
                    format!("{} is in use on Dreamer's tmux server", s.name),
                )
            }));
        }
        _ => {}
    }

    // The steps first. A scheme that cannot be applied (its files are
    // gone, a program it needs is missing) is not left half in use: the
    // server goes back to the user's own.
    let steps = match wanted {
        Some(s) => {
            let (d, tmux, file) = (dirs.clone(), cfg.program.clone(), cfg.config_file.clone());
            match blocking(move || scheme::steps(s, &d, &tmux, file.as_deref())).await? {
                Ok(steps) => Some(steps),
                Err(e) => {
                    let was = applied.is_some() || lost;
                    let back = own(cfg, &target, dirs, id, applied, mark, conf, why).await?;
                    return Err(if was {
                        format!("{e}. {}", back.says())
                    } else {
                        e
                    });
                }
            }
        }
        None => None,
    };

    let (Some(s), Some(steps)) = (wanted, steps) else {
        let back = own(cfg, &target, dirs, id, applied, mark, conf, why).await?;
        let mut o = outcome(choice, Done::Own, None, back.says());
        o.differences = back.left;
        return Ok(Some(o));
    };

    // The record of the user's own is made once, before the first scheme,
    // and kept while any scheme is in use: going from one scheme to
    // another puts it back and keeps it.
    let kept = match applied {
        Some(a) => {
            let (t, d, a2) = (target.clone(), dirs.clone(), a.clone());
            let left = blocking(move || {
                stop_jobs(id, &d.home(&a2.scheme));
                put_back(&t, &d, &a2)
            })
            .await??;
            for d in &left {
                log::warn(format!("key schemes: not as recorded: {d}"));
            }
            if why.reads_configuration() || a.conf != conf {
                cfg.apply_config().await;
            }
            Some(a)
        }
        None => {
            // With no record, from tmux's defaults; else as it is.
            own(cfg, &target, dirs, id, None, mark, conf, why).await?;
            None
        }
    };
    let version = version.unwrap_or_default();
    let (t, d, v, home) = (
        target.clone(),
        dirs.clone(),
        version.clone(),
        dirs.home(s.name),
    );
    let name = s.name;
    // The scheme that was in use, to go back to if this one fails.
    let earlier = kept
        .as_ref()
        .filter(|a| a.complete && a.scheme != name)
        .map(|a| (a.scheme.clone(), a.version.clone()));
    let (tmux, file) = (cfg.program.clone(), cfg.config_file.clone());
    // An error, and whether the configuration file is to be read again.
    let applied = blocking(move || -> Result<(), (String, bool)> {
        let fail = |e: String| (e, false);
        let mut applied = match kept {
            Some(a) => Applied {
                scheme: name.to_owned(),
                version: v,
                read: conf,
                complete: false,
                ..a
            },
            None => Applied {
                scheme: name.to_owned(),
                version: v,
                conf,
                read: conf,
                complete: false,
                record: t.record().map_err(fail)?,
                environment: BTreeMap::new(),
            },
        };
        // Written before anything changes: a daemon that stops half way
        // still knows what to put back.
        scheme::write(&d.applied(), &applied).map_err(fail)?;
        let before = t.environment().map_err(fail)?;
        let result = t.set_mark(Some(name)).and_then(|()| t.apply(&steps));
        // The values of variables a scheme changed (ones it added are
        // known by name). The first value seen is the user's own.
        if let Ok(after) = t.environment() {
            for (n, v) in before {
                if after.get(&n).is_some_and(|now| *now != v) {
                    applied.environment.entry(n).or_insert(v);
                }
            }
        }
        if let Err(e) = result {
            stop_jobs(id, &home);
            let back = put_back(&t, &d, &applied);
            let _ = t.set_mark(None);
            return Err(match back {
                Ok(left) if left.is_empty() => {
                    // What was there before stays: the scheme that was
                    // in use is applied again over the record.
                    if let Some((was, version)) = &earlier
                        && applied.conf == conf
                        && let Some(s) = scheme::find(was)
                        && d.version(s).as_ref() == Some(version)
                        && let Ok(steps) = scheme::steps(s, &d, &tmux, file.as_deref())
                    {
                        applied.scheme = was.clone();
                        applied.version = version.clone();
                        if t.set_mark(Some(was)).and_then(|()| t.apply(&steps)).is_ok() {
                            applied.complete = true;
                            if scheme::write(&d.applied(), &applied).is_ok() {
                                return Err((
                                    format!(
                                        "{name} could not be applied, and {was} is in use again as it was: {e}"
                                    ),
                                    false,
                                ));
                            }
                        }
                        stop_jobs(id, &d.home(was));
                        let _ = put_back(&t, &d, &applied);
                        let _ = t.set_mark(None);
                    }
                    let _ = std::fs::remove_file(d.applied());
                    (
                        format!(
                            "{name} could not be applied, and Dreamer's tmux server has your own keys again, exactly as recorded: {e}"
                        ),
                        applied.conf != conf,
                    )
                }
                Ok(left) => {
                    let _ = std::fs::remove_file(d.applied());
                    (
                        format!(
                            "{name} could not be applied ({e}). Dreamer's tmux server has your own keys again, but {} thing(s) are not as recorded: {}",
                            left.len(),
                            left.join("; ")
                        ),
                        applied.conf != conf,
                    )
                }
                // The record stays, and the mark: `dream keys own` tries
                // again.
                Err(back) => {
                    let _ = t.set_mark(Some(name));
                    (
                        format!(
                            "{name} could not be applied ({e}), and your own keys could not be put back ({back}). The record is kept: run `dream keys own`"
                        ),
                        false,
                    )
                }
            });
        }
        applied.complete = true;
        scheme::write(&d.applied(), &applied).map_err(fail)?;
        Ok(())
    })
    .await?;
    Ok(Some(match applied {
        Ok(()) => outcome(
            choice,
            Done::Applied,
            Some(version.clone()),
            format!(
                "{} ({}) is applied to Dreamer's tmux server",
                s.name,
                short(&version)
            ),
        ),
        Err((e, read)) => {
            if read {
                cfg.apply_config().await;
            }
            outcome(choice, Done::Failed, Some(version), e)
        }
    }))
}

/// What going back to the user's own came to.
struct Back {
    /// What is not as recorded.
    left: Vec<String>,
    /// There was a record, and it was put back.
    recorded: bool,
    /// There was a scheme and no record: tmux's defaults and the
    /// configuration file.
    defaults: bool,
    /// The configuration file changed since the record, and was read
    /// again over it.
    read: bool,
}

impl Back {
    fn says(&self) -> String {
        if self.defaults {
            return "The record of your own keys was missing or could not be read, so Dreamer's tmux server was set to tmux's defaults and Dreamer's tmux.conf was read again. Changes made to the server by hand, outside tmux.conf, are not back".into();
        }
        if !self.recorded {
            return "Dreamer's tmux server has your own keys and options".into();
        }
        let mut s = if self.left.is_empty() {
            "Dreamer's tmux server has your own keys, options and hooks again, exactly as recorded"
                .to_owned()
        } else {
            format!(
                "Dreamer's tmux server has your own keys again, but {} thing(s) are not as recorded",
                self.left.len()
            )
        };
        if self.read {
            s.push_str("; tmux.conf changed since and was read again");
        }
        s
    }
}

/// The server back to the user's own: the record put back and forgotten;
/// with a scheme marked on the server and no record, tmux's defaults and
/// the configuration file; with neither, the server as it is. The
/// configuration file is read when `why` says so, or when it changed since
/// the record was made.
#[allow(clippy::too_many_arguments)]
async fn own(
    cfg: &EndpointConfig,
    target: &Target,
    dirs: &Dirs,
    id: ServerId,
    applied: Option<Applied>,
    mark: Option<String>,
    conf: Option<(u64, u64)>,
    why: Why,
) -> Result<Back, String> {
    let (t, d) = (target.clone(), dirs.clone());
    match (applied, mark) {
        (Some(a), _) => {
            let read = a.conf != conf;
            let left = blocking(move || {
                let left = leave(&t, &d, id, &a)?;
                let _ = t.set_mark(None);
                Ok::<_, String>(left)
            })
            .await??;
            if why.reads_configuration() || read {
                cfg.apply_config().await;
            }
            Ok(Back {
                left,
                recorded: true,
                defaults: false,
                read,
            })
        }
        (None, Some(scheme)) => {
            let socket = platform::runtime_dir().join("keys-defaults.sock");
            blocking(move || -> Result<(), String> {
                stop_jobs(id, &d.home(&scheme));
                let defaults = t.defaults(&socket)?;
                let want =
                    tmux_backend::keys::fallback(&defaults, &t.record()?, scheme::ENVIRONMENT);
                let refused = t.restore(&want, &BTreeMap::new(), &d.script())?;
                for r in refused {
                    log::warn(format!("key schemes: tmux refused: {r}"));
                }
                Ok(())
            })
            .await??;
            cfg.apply_config().await;
            let (t, d) = (target.clone(), dirs.clone());
            blocking(move || {
                // The file that could not be read, if there is one.
                let _ = std::fs::remove_file(d.applied());
                t.set_mark(None)
            })
            .await??;
            Ok(Back {
                left: Vec::new(),
                recorded: false,
                defaults: true,
                read: true,
            })
        }
        (None, None) => {
            if why.reads_configuration() {
                cfg.apply_config().await;
            }
            Ok(Back {
                left: Vec::new(),
                recorded: false,
                defaults: false,
                read: false,
            })
        }
    }
}

/// A commit, shortened as git does; a version as it is.
pub fn short(version: &str) -> &str {
    if version.len() == 40 && version.bytes().all(|b| b.is_ascii_hexdigit()) {
        &version[..12]
    } else {
        version
    }
}

/// Leave the applied scheme: stop what it left running, put the record
/// back, and forget it. What still differs is returned.
fn leave(
    target: &Target,
    dirs: &Dirs,
    id: ServerId,
    applied: &Applied,
) -> Result<Vec<String>, String> {
    stop_jobs(id, &dirs.home(&applied.scheme));
    let left = put_back(target, dirs, applied)?;
    std::fs::remove_file(dirs.applied())
        .map_err(|e| format!("{}: {e}", dirs.applied().display()))?;
    Ok(left)
}

/// Put the record back until the server is as recorded, a few times: a
/// command a scheme started may finish meanwhile and set something again.
fn put_back(target: &Target, dirs: &Dirs, applied: &Applied) -> Result<Vec<String>, String> {
    let mut refused = Vec::new();
    let mut left = Vec::new();
    for attempt in 0..TRIES {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(300));
        }
        refused = target.restore(&applied.record, &applied.environment, &dirs.script())?;
        let now: Record = target.record()?;
        left = differences(&applied.record, &now);
        if left.is_empty() {
            return Ok(left);
        }
    }
    left.extend(refused.into_iter().map(|r| format!("tmux refused: {r}")));
    Ok(left)
}

/// Stop the commands a scheme left running in the server: processes
/// under the tmux server that have no terminal (the jobs of `run-shell`
/// and `#()`, not what runs in a pane) and whose command line names the
/// scheme's folder. Oh my tmux keeps a shell loop running for its status
/// line; left alone it would go on setting options. Each is asked to stop
/// by its own pid, never as a group: tmux's jobs are in the server's.
fn stop_jobs(server: ServerId, home: &std::path::Path) {
    let Ok(out) = std::process::Command::new("ps")
        .args(["-axo", "pid=,ppid=,tty=,command="])
        .stdin(std::process::Stdio::null())
        .output()
    else {
        return;
    };
    let listing = String::from_utf8_lossy(&out.stdout);
    for pid in jobs_under(&listing, server.pid, &home.display().to_string()) {
        let _ = platform::terminate(pid);
    }
}

/// The pids in `ps -axo pid=,ppid=,tty=,command=` that are below `server`
/// through processes without a terminal, have none themselves, and name
/// `home` in their command line.
fn jobs_under(listing: &str, server: u32, home: &str) -> Vec<u32> {
    // pid -> (parent, has a terminal, names the folder)
    let mut all: BTreeMap<u32, (u32, bool, bool)> = BTreeMap::new();
    for line in listing.lines() {
        let mut it = line.split_whitespace();
        let (Some(pid), Some(ppid), Some(tty)) = (
            it.next().and_then(|n| n.parse::<u32>().ok()),
            it.next().and_then(|n| n.parse::<u32>().ok()),
            it.next(),
        ) else {
            continue;
        };
        let terminal = !tty.chars().all(|c| c == '?' || c == '-');
        all.insert(pid, (ppid, terminal, line.contains(home)));
    }
    all.iter()
        .filter(|(pid, (_, terminal, names))| **pid != server && !terminal && *names)
        .filter(|(_, (parent, _, _))| {
            let mut at = *parent;
            // Up to the server, through jobs only.
            for _ in 0..64 {
                if at == server {
                    return true;
                }
                match all.get(&at) {
                    Some((up, false, _)) => at = *up,
                    _ => return false,
                }
            }
            false
        })
        .map(|(pid, _)| *pid)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_scheme_s_jobs_under_the_server_are_stopped() {
        let home = "/data/keys/oh-my-tmux";
        let listing = "\
  100     1 ??       tmux -L dreamer new-session
  200   100 ??       sh -c while true; do cut -c3- '/data/keys/oh-my-tmux/repo/.tmux.conf' | sh -s _uptime; sleep 60; done
  201   200 ??       sleep 60
  202   200 ??       sh -s _uptime /data/keys/oh-my-tmux/plugins
  300   100 ttys004  -zsh
  301   300 ttys004  vim /data/keys/oh-my-tmux/tmux.conf.local
  400   100 ttys005  sh -c vim /data/keys/oh-my-tmux/tmux.conf.local
  500     1 ??       sh -c cut -c3- '/data/keys/oh-my-tmux/repo/.tmux.conf'
  600   100 ??       sh -c sleep 5
";
        // The loop and what it runs; not the editor in a pane, not a
        // process outside this server, not another job.
        assert_eq!(jobs_under(listing, 100, home), [200, 202]);
        // Linux writes `?` for no terminal.
        let linux = "  7 3 ?  sh -c cut -c3- /data/keys/oh-my-tmux/repo/.tmux.conf\n";
        assert_eq!(jobs_under(linux, 3, home), [7]);
    }
}
