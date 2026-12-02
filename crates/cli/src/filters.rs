//! `dream filters`: the filters the daemon runs (see docs/filters.md).

use api::{Request, Response};

use crate::daemon::{DaemonArgs, call};

pub const USAGE: &str = "usage:
  dream filters [list] [--json]
  dream filters save NAME      write its definition to filters/NAME.yaml and
                               declare it in startup.yaml
  dream filters remove NAME";

fn rt() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())
}

fn pretty<T: serde::Serialize>(v: &T) -> Result<String, String> {
    serde_json::to_string_pretty(v).map_err(|e| e.to_string())
}

fn print(s: &api::FilterStatus) {
    let state = api::FilterState::try_from(s.state).map_or("?", api::FilterState::name);
    let on = match s.spec.as_ref() {
        Some(sp) if sp.every_pane => "every pane".to_owned(),
        Some(sp) => sp
            .panes
            .iter()
            .map(|p| format!("%{p}"))
            .collect::<Vec<_>>()
            .join(" "),
        None => String::new(),
    };
    println!(
        "{:<20} {:<8} {:>7} matched  {:>6} dropped  {:>6} triggered  {on}{}",
        s.name,
        state,
        s.matched,
        s.dropped,
        s.triggered,
        if s.declared { "  (declared)" } else { "" }
    );
    if let Some(r) = s.reason.as_ref().filter(|_| state != "running") {
        println!("{:<20} {r}", "");
    }
    if let Some(e) = &s.last_error {
        println!("{:<20} note: {e}", "");
    }
}

pub fn run(d: &DaemonArgs, args: &[String]) -> Result<(), String> {
    let json = args.iter().any(|a| a == "--json");
    let args: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|a| *a != "--json")
        .collect();
    rt()?.block_on(async {
        let mut c = crate::remote::session(d).await?;
        let list = |c| async move {
            match call(c, Request::FiltersList(api::Empty {})).await? {
                Response::FiltersList(l) => Ok(l),
                other => Err(format!("unexpected reply {other:?}")),
            }
        };
        match args.as_slice() {
            [] | ["list"] => {
                let l = list(&mut c).await?;
                if json {
                    println!("{}", pretty(&l)?);
                    return Ok(());
                }
                if l.filters.is_empty() {
                    println!("no filters");
                }
                l.filters.iter().for_each(print);
                for p in &l.problems {
                    println!("startup.yaml: {p}");
                }
                Ok(())
            }
            ["save", name] => {
                let status = list(&mut c)
                    .await?
                    .filters
                    .into_iter()
                    .find(|f| f.name == *name)
                    .ok_or_else(|| format!("no filter `{name}` (see `dream filters`)"))?;
                if status.declared {
                    return Err(format!("startup.yaml already declares `{name}`"));
                }
                let spec = status.spec.ok_or_else(|| {
                    format!("the daemon did not give `{name}`'s definition; it is older than this dream")
                })?;
                crate::declare::save(
                    workspace_config::startup::FILTERS,
                    name,
                    &crate::declare::yaml(&spec)?,
                )
            }
            ["remove", name] => {
                let reply = call(
                    &mut c,
                    Request::FiltersRemove(api::FilterRef {
                        name: (*name).to_owned(),
                    }),
                )
                .await?;
                let Response::FiltersRemove(s) = reply else {
                    return Err(format!("unexpected reply {reply:?}"));
                };
                if json {
                    println!("{}", pretty(&s)?);
                    return Ok(());
                }
                println!("filter `{}` removed", s.name);
                if s.declared {
                    println!(
                        "  startup.yaml declares it: it starts again when that file or a definition changes, or the daemon restarts. Remove its entry to keep it away."
                    );
                }
                Ok(())
            }
            _ => Err(USAGE.into()),
        }
    })
}
