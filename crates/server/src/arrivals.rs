//! Approval on arrival, on the daemon's side: what `dream env restore`,
//! `pull` or `clone` brought to this machine is not started until the
//! user approves it (see `environment::arrival`, and `docs/grants.md`).

use std::sync::Arc;

use api::{RpcError, code};
use environment::arrival::{self, Item, Kind};

use crate::service::State;

/// What is held now; nothing without a configuration directory.
pub fn waiting() -> Vec<Item> {
    workspace_config::config_dir()
        .map(|dir| arrival::waiting(&dir, &platform::state_dir()))
        .unwrap_or_default()
}

/// What to tell whoever asks about a held thing.
pub fn why(kind: Kind, name: &str) -> String {
    format!(
        "{} `{name}` arrived with the environment and has not run on this machine: it waits for approval (`dream env approve {name}`)",
        kind.label()
    )
}

/// An app that is held is not launched.
pub fn app_allowed(app_id: &str) -> Result<(), RpcError> {
    let held = waiting()
        .into_iter()
        .find(|i| i.kind == Kind::App && (i.name == app_id || i.id.as_deref() == Some(app_id)));
    match held {
        Some(i) => Err(RpcError::new(code::PRECONDITION, why(Kind::App, &i.name))),
        None => Ok(()),
    }
}

fn reply(items: Vec<Item>) -> api::EnvHeld {
    api::EnvHeld {
        items: items
            .into_iter()
            .map(|i| api::EnvHeldItem {
                kind: i.kind.label().to_owned(),
                name: i.name,
                asks: i.asks,
                changed: i.before.is_some(),
                before: i.before.unwrap_or_default(),
            })
            .collect(),
    }
}

fn dirs() -> Result<(std::path::PathBuf, std::path::PathBuf), RpcError> {
    let config = workspace_config::config_dir()
        .ok_or_else(|| RpcError::new(code::PRECONDITION, "no configuration directory"))?;
    Ok((config, platform::state_dir()))
}

pub fn held() -> api::EnvHeld {
    reply(waiting())
}

/// Bring what runs in step with the record, now rather than at the
/// watcher's next look.
async fn apply(state: &Arc<State>, config: &std::path::Path) {
    crate::extensions::reload(state).await;
    crate::startup::apply(state, config).await;
}

pub async fn approve(state: &Arc<State>, p: api::EnvApprove) -> Result<api::EnvHeld, RpcError> {
    let (config, st) = dirs()?;
    if !p.all && p.names.is_empty() {
        return Err(RpcError::new(
            code::INVALID_PARAMS,
            "name what to approve, or set all",
        ));
    }
    let names = (!p.all).then_some(p.names.as_slice());
    let done =
        arrival::approve(&config, &st, names).map_err(|e| RpcError::new(code::NOT_FOUND, e))?;
    apply(state, &config).await;
    Ok(reply(done))
}

pub async fn revoke(state: &Arc<State>, p: api::EnvRef) -> Result<api::EnvHeld, RpcError> {
    let (config, st) = dirs()?;
    let done =
        arrival::revoke(&config, &st, &p.name).map_err(|e| RpcError::new(code::NOT_FOUND, e))?;
    apply(state, &config).await;
    Ok(reply(done))
}
