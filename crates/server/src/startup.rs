//! `startup.yaml`: the scripts the daemon loads by itself (see
//! `docs/scripts.md`, "Scripts that start with the daemon"), and the
//! collectors and filters it starts (`docs/collectors.md`,
//! `docs/filters.md`).
//!
//! Applied when the daemon starts and whenever the file or a script's
//! file changes. A declared script that is not loaded is loaded; one
//! whose file changed is reloaded; one whose entry changed (its grant,
//! events or limits) is stopped and loaded anew; one whose entry is gone
//! is stopped. Whatever cannot be applied as written (a file that does
//! not parse, a script that does not compile) leaves what is running in
//! place, and is reported by `scripts.list`.
//!
//! A declared collector is created when there is none, started when it
//! is stopped, and made anew, with its rows, when its definition changed;
//! one whose entry is gone is stopped, not deleted. A declared filter is
//! installed when there is none and replaced when its definition changed;
//! one whose entry is gone is removed. Their problems are reported by
//! `collect.list` and `filters.list`.

use std::path::Path;
use std::sync::Arc;

use environment::arrival::{Item, Kind, held};
use workspace_config::startup::{Declared, Script};

use crate::log;
use crate::scripts::{Loaded, Problem};
use crate::service::State;

/// What an entry says besides its file: a changed one means a new
/// instance, not a reload.
fn entry_of(s: &Script) -> String {
    crate::scripts::entry_key(&s.methods, &s.panes, s.all_panes, &s.events, s.call_ms)
}

fn load_of(s: &Script, source: String) -> api::ScriptLoad {
    api::ScriptLoad {
        name: s.name.clone(),
        source,
        grant: Some(api::ScriptGrant {
            methods: s.methods.clone(),
            panes: s.panes.clone(),
            all_panes: s.all_panes,
        }),
        events: s.events.clone(),
        limits: Some(api::ScriptLimits {
            call_ms: s.call_ms,
            ..api::ScriptLimits::default()
        }),
    }
}

/// Bring the declared scripts in step with `dir`'s `startup.yaml`.
pub async fn apply(state: &Arc<State>, dir: &Path) {
    let startup = match workspace_config::startup::load_in(dir) {
        Ok(s) => s,
        Err(e) => {
            // Nothing is touched: what runs keeps running.
            log::warn(format!("startup: {e}"));
            state.scripts.set_problems(vec![Problem {
                script: None,
                text: e.to_string(),
            }]);
            state.collectors.set_problems(vec![e.to_string()]);
            state.filters.set_problems(vec![e.to_string()]);
            return;
        }
    };
    let waiting = crate::arrivals::waiting();
    let mut problems = Vec::new();
    for s in &startup.scripts {
        // Arrived and not approved: it does not run, and neither does
        // the version it replaced.
        if held(&waiting, Kind::Script, &s.name) {
            if state.scripts.loaded(&s.name).is_some_and(|l| l.declared) {
                let _ = state.scripts.stop(&s.name).await;
            }
            problems.push(Problem::of(
                &s.name,
                crate::arrivals::why(Kind::Script, &s.name),
            ));
            continue;
        }
        let source = match std::fs::read_to_string(dir.join(&s.file)) {
            Ok(source) => source,
            Err(e) => {
                problems.push(Problem::of(
                    &s.name,
                    format!("`{}`: {}: {e}", s.name, s.file),
                ));
                continue;
            }
        };
        let entry = entry_of(s);
        let load = |source: String| async {
            crate::scripts::load_as(state, load_of(s, source), true)
                .await
                .map(drop)
                .map_err(|e| e.message)
        };
        let loaded = match state.scripts.loaded(&s.name) {
            None => load(source).await,
            // Loaded by hand, and declared just as it runs (`dream
            // scripts save`): it is the declared one from now on.
            Some(Loaded {
                declared: false,
                entry: now,
                source: running,
            }) if now == entry && running == source => {
                state.scripts.adopt(&s.name);
                Ok(())
            }
            Some(Loaded {
                declared: false, ..
            }) => Err(format!(
                "a different script of this name was loaded by hand; stop it (`dream scripts stop {}`) and the declared one starts",
                s.name
            )),
            Some(Loaded {
                entry: now,
                source: running,
                ..
            }) => {
                if now != entry {
                    // Another grant, other events or limits: a new
                    // instance. One that would not load leaves the old.
                    match script_runtime::check(&s.name, &source) {
                        Err(why) => Err(format!(
                            "{} does not compile, so the version that was running keeps running: {why}",
                            s.file
                        )),
                        Ok(()) => {
                            let _ = state.scripts.stop(&s.name).await;
                            load(source).await
                        }
                    }
                } else if running != source {
                    state
                        .scripts
                        .reload_declared(api::ScriptSource {
                            name: s.name.clone(),
                            source,
                        })
                        .await
                        .map(drop)
                        .map_err(|e| e.message)
                } else {
                    Ok(())
                }
            }
        };
        if let Err(why) = loaded {
            problems.push(Problem::of(&s.name, format!("`{}`: {why}", s.name)));
        }
    }
    // An entry that is gone: its script stops.
    for name in state.scripts.declared() {
        if !startup.scripts.iter().any(|s| s.name == name) {
            let _ = state.scripts.stop(&name).await;
            log::info(format!(
                "startup: `{name}` is no longer declared; it was stopped"
            ));
        }
    }
    for p in &problems {
        log::warn(format!("startup: {}", p.text));
    }
    state.scripts.set_problems(problems);
    collectors(state, dir, &startup.collectors, &waiting).await;
    filters(state, dir, &startup.filters, &waiting).await;
}

/// A declared definition file as `T`, or why it is not one.
fn definition<T: serde::de::DeserializeOwned>(dir: &Path, d: &Declared) -> Result<T, String> {
    let text = std::fs::read_to_string(dir.join(&d.file)).map_err(|e| e.to_string())?;
    workspace_config::startup::definition(&text)
}

async fn collectors(state: &Arc<State>, dir: &Path, declared: &[Declared], waiting: &[Item]) {
    let mut problems = Vec::new();
    let mut names = Vec::new();
    // A file that cannot be read names no collector, so nothing is
    // taken to be gone while one is like that.
    let mut all_read = true;
    for d in declared {
        let spec = match definition::<api::CollectorSpec>(dir, d) {
            Ok(spec) => spec,
            Err(why) => {
                all_read = false;
                problems.push(format!("{}: {why}", d.file));
                continue;
            }
        };
        if names.contains(&spec.name) {
            problems.push(format!(
                "{}: `{}` is the name of another declared collector",
                d.file, spec.name
            ));
            continue;
        }
        names.push(spec.name.clone());
        if held(waiting, Kind::Collector, &spec.name) {
            crate::collectors::hold(state, &spec.name).await;
            problems.push(crate::arrivals::why(Kind::Collector, &spec.name));
            continue;
        }
        if let Err(why) = crate::collectors::declare(state, spec).await {
            problems.push(format!("{}: {why}", d.file));
        }
    }
    if all_read {
        crate::collectors::undeclare_others(state, &names).await;
    }
    for p in &problems {
        log::warn(format!("startup: {p}"));
    }
    state.collectors.set_problems(problems);
}

async fn filters(state: &Arc<State>, dir: &Path, declared: &[Declared], waiting: &[Item]) {
    let mut problems = Vec::new();
    let mut names = Vec::new();
    let mut all_read = true;
    for d in declared {
        let spec = match definition::<api::FilterSpec>(dir, d) {
            Ok(spec) => spec,
            Err(why) => {
                all_read = false;
                problems.push(format!("{}: {why}", d.file));
                continue;
            }
        };
        if names.contains(&spec.name) {
            problems.push(format!(
                "{}: `{}` is the name of another declared filter",
                d.file, spec.name
            ));
            continue;
        }
        names.push(spec.name.clone());
        if held(waiting, Kind::Filter, &spec.name) {
            state.filters.hold(&spec.name);
            problems.push(crate::arrivals::why(Kind::Filter, &spec.name));
            continue;
        }
        if let Err(why) = crate::filters::declare(state, spec).await {
            problems.push(format!("{}: {why}", d.file));
        }
    }
    if all_read {
        state.filters.undeclare_others(&names);
    }
    for p in &problems {
        log::warn(format!("startup: {p}"));
    }
    state.filters.set_problems(problems);
}
