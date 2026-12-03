//! The environment for the user's own clients (`env.status`, `env.init`,
//! `env.save`, `env.log`, `env.restore`): what `dream env` does, for a
//! desktop that never runs git itself. git runs here, off the daemon's
//! own threads.

use std::path::PathBuf;
use std::sync::Arc;

use api::{RpcError, code};
use environment::{Change, Environment, Save, Saved, What, arrival};

use crate::service::State;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn config() -> Result<PathBuf, RpcError> {
    workspace_config::config_dir()
        .ok_or_else(|| RpcError::new(code::PRECONDITION, "no configuration directory"))
}

fn failed(e: String) -> RpcError {
    RpcError::new(code::PRECONDITION, e)
}

/// Run `f` on a thread that may block on git.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, RpcError> + Send + 'static,
) -> Result<T, RpcError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| RpcError::new(code::INTERNAL, format!("the environment task failed: {e}")))?
}

fn save_info(s: Save) -> api::EnvSaveInfo {
    api::EnvSaveInfo {
        revision: s.revision,
        short: s.short,
        date: s.date,
        message: s.message,
        automatic: s.automatic,
    }
}

fn change(c: Change) -> api::EnvChange {
    api::EnvChange {
        path: c.path,
        kind: c.kind.label().to_owned(),
        what: match c.what {
            What::Added => "added",
            What::Modified => "changed",
            What::Deleted => "removed",
        }
        .to_owned(),
    }
}

/// What a save, or files about to be put in place, must pass: the files
/// validate, and each package is the one the lock names.
fn problems(dir: &std::path::Path) -> Vec<environment::Problem> {
    let mut out = environment::validate(dir, VERSION);
    out.extend(environment::lock::verify_packages(dir));
    out
}

fn status_of(dir: &std::path::Path) -> Result<api::EnvStatus, RpcError> {
    let env = Environment::new(dir);
    if !env.initialized().map_err(failed)? {
        return Ok(api::EnvStatus::default());
    }
    let s = env.status().map_err(failed)?;
    Ok(api::EnvStatus {
        initialized: true,
        branch: s.branch,
        head: s.head.map(save_info),
        changes: s.changes.into_iter().map(change).collect(),
        problems: environment::validate(dir, VERSION)
            .into_iter()
            .map(|p| {
                format!(
                    "{}: {}",
                    p.file.strip_prefix(dir).unwrap_or(&p.file).display(),
                    p.message
                )
            })
            .collect(),
        blocked: s.blocked,
        held: arrival::waiting(dir, &platform::state_dir()).len() as u32,
    })
}

/// Tell whoever shows the environment to look again.
pub fn changed(state: &State) {
    state.events.push(api::DaemonEvent {
        kind: crate::events::kind::ENV.into(),
        ..api::DaemonEvent::default()
    });
}

pub async fn status() -> Result<api::EnvStatus, RpcError> {
    let dir = config()?;
    blocking(move || status_of(&dir)).await
}

pub async fn init(state: &Arc<State>) -> Result<api::EnvStatus, RpcError> {
    let dir = config()?;
    let out = blocking(move || {
        Environment::new(&dir)
            .init(&environment::InitOptions::default(), VERSION)
            .map_err(failed)?;
        // What is here was made here: nothing of it is an arrival.
        let _ = arrival::before(&dir, &platform::state_dir());
        status_of(&dir)
    })
    .await;
    changed(state);
    out
}

pub async fn save(state: &Arc<State>, p: api::EnvSaveRequest) -> Result<api::EnvSaved, RpcError> {
    let dir = config()?;
    let out = blocking(move || {
        let env = Environment::new(&dir);
        if !env.initialized().map_err(failed)? {
            return Err(failed(
                "this configuration directory is not an environment yet".into(),
            ));
        }
        let found = environment::validate(&dir, VERSION);
        match env
            .save(p.message.as_deref(), &found, false)
            .map_err(failed)?
        {
            Saved::Nothing => Ok(api::EnvSaved::default()),
            Saved::Saved { save, changes } => {
                let _ = arrival::before(&dir, &platform::state_dir());
                Ok(api::EnvSaved {
                    save: Some(save_info(save)),
                    changes: changes.into_iter().map(change).collect(),
                })
            }
        }
    })
    .await;
    changed(state);
    out
}

pub async fn log(p: api::EnvLogQuery) -> Result<api::EnvSaves, RpcError> {
    let dir = config()?;
    let limit = match p.limit {
        0 => 50,
        n => n.min(500) as usize,
    };
    blocking(move || {
        let env = Environment::new(&dir);
        if !env.initialized().map_err(failed)? {
            return Ok(api::EnvSaves::default());
        }
        Ok(api::EnvSaves {
            saves: env
                .log(limit)
                .map_err(failed)?
                .into_iter()
                .map(save_info)
                .collect(),
        })
    })
    .await
}

pub async fn restore(state: &Arc<State>, p: api::EnvRestore) -> Result<api::EnvRestored, RpcError> {
    let dir = config()?;
    let dry = p.dry_run;
    let at = dir.clone();
    let out = blocking(move || {
        let env = Environment::new(&dir);
        let st = platform::state_dir();
        let was = if dry {
            None
        } else {
            Some(arrival::before(&dir, &st).map_err(failed)?)
        };
        let done = env.restore(&p.revision, &problems, dry).map_err(failed)?;
        let held = match &was {
            Some(was) => arrival::arrived(&dir, &st, was).map_err(failed)?,
            None => Vec::new(),
        };
        Ok(api::EnvRestored {
            revision: done.revision,
            changes: done.changes.into_iter().map(change).collect(),
            saved_before: done.saved_before.map(save_info),
            held: held
                .into_iter()
                .map(|i| api::EnvHeldItem {
                    kind: i.kind.label().to_owned(),
                    name: i.name,
                    asks: i.asks,
                    changed: i.before.is_some(),
                    before: i.before.unwrap_or_default(),
                })
                .collect(),
        })
    })
    .await;
    if !dry && out.is_ok() {
        // What runs follows the files and the record now, not at the
        // watcher's next look.
        crate::extensions::reload(state).await;
        crate::startup::apply(state, &at).await;
    }
    changed(state);
    out
}
