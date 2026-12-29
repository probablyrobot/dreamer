//! `dream app versions|info|rollback|remove|prune|publish`: the versions of an app
//! the local registry holds, and which one is installed.

use std::collections::HashSet;
use std::path::Path;

use app_registry::{Installed, Version};
use serde_json::{Value, json};

use crate::build::{USAGE, apps, valid_name};
use crate::installed::{package_rel, registry};

/// Saves of the environment whose packages `prune` keeps, when `--keep`
/// does not say.
const KEEP_SAVES: usize = 20;

fn config() -> Result<std::path::PathBuf, String> {
    workspace_config::config_dir()
        .ok_or_else(|| "cannot determine the configuration directory (HOME unset)".into())
}

/// `args` without `--json`, and whether it was there.
fn json_flag(args: &[String]) -> (Vec<&str>, bool) {
    let rest: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|a| *a != "--json")
        .collect();
    (rest, args.iter().any(|a| a == "--json"))
}

fn print_json(v: &Value) -> Result<(), String> {
    println!(
        "{}",
        serde_json::to_string_pretty(v).map_err(|e| e.to_string())?
    );
    Ok(())
}

/// The `id` a manifest gives.
fn id_of(manifest: &str) -> Option<String> {
    manifest
        .parse::<toml::Table>()
        .ok()?
        .get("id")?
        .as_str()
        .map(str::to_owned)
}

/// The text of `app.toml` in a package.
fn manifest_of(bytes: &[u8]) -> Result<String, String> {
    app_package::entries(bytes)?
        .into_iter()
        .find(|e| e.path == app_package::MANIFEST)
        .map(|e| String::from_utf8_lossy(&e.data).into_owned())
        .ok_or_else(|| "the package has no app.toml".into())
}

/// One installed app: its name, its id, and its package's hash.
struct Here {
    name: String,
    id: String,
    sha256: String,
}

/// Every installed app that has a package.
fn installed_here(config: &Path) -> Vec<Here> {
    crate::installed::installed(config)
        .into_iter()
        .filter_map(|(name, _)| {
            let bytes = std::fs::read(config.join(package_rel(&name))).ok()?;
            let id = manifest_of(&bytes)
                .ok()
                .and_then(|m| id_of(&m))
                .unwrap_or_else(|| name.clone());
            Some(Here {
                sha256: app_package::sha256_hex(&bytes),
                name,
                id,
            })
        })
        .collect()
}

/// The version the registry recorded the installed package of `name` as
/// (`0.1.0-dev.1` for a `--dev` install, where its manifest says `0.1.0`):
/// what `versions` marks installed and `info` shows. `None` when there is
/// no package, or the registry does not hold it.
pub(crate) fn recorded_version(config: &Path, name: &str, id: &str) -> Option<String> {
    let bytes = std::fs::read(config.join(package_rel(name))).ok()?;
    let sha256 = app_package::sha256_hex(&bytes);
    registry()
        .versions(id)
        .ok()?
        .into_iter()
        .find(|v| v.sha256 == sha256)
        .map(|v| v.version)
}

/// The installed app `what` names: by its installed name, else by its id.
fn installed_named(config: &Path, what: &str) -> Result<Here, String> {
    let mut all = installed_here(config);
    let at = all
        .iter()
        .position(|h| h.name == what)
        .or_else(|| all.iter().position(|h| h.id == what))
        .ok_or_else(|| format!("{what} is not installed (see `dream app list`)"))?;
    Ok(all.swap_remove(at))
}

/// The id `what` means: an installed name's id, else `what` itself.
fn id_named(config: &Path, what: &str) -> String {
    installed_named(config, what).map_or_else(|_| what.to_owned(), |h| h.id)
}

fn version_json(v: &Version, installed: bool) -> Value {
    json!({
        "version": v.version,
        "sha256": v.sha256,
        "installed": installed,
        "yanked": v.yanked,
        "source": v.source,
        "added": v.added,
        "dreamer": v.dreamer,
        "signature": v.signature,
    })
}

/// `dream app versions ID [--json]`.
pub fn versions(args: &[String]) -> Result<(), String> {
    let (rest, as_json) = json_flag(args);
    let [what] = rest.as_slice() else {
        return Err(USAGE.into());
    };
    let config = config()?;
    let id = id_named(&config, what);
    let all = registry().versions(&id)?;
    if all.is_empty() {
        return Err(format!("{id} is not in the registry"));
    }
    let here: HashSet<String> = installed_here(&config)
        .into_iter()
        .filter(|h| h.id == id)
        .map(|h| h.sha256)
        .collect();
    if as_json {
        return print_json(&json!({
            "id": id,
            "versions": all.iter().map(|v| version_json(v, here.contains(&v.sha256))).collect::<Vec<_>>(),
        }));
    }
    for v in &all {
        let mut notes = Vec::new();
        if here.contains(&v.sha256) {
            notes.push("installed");
        }
        if v.yanked {
            notes.push("yanked");
        }
        if !v.runs_on(env!("CARGO_PKG_VERSION")) {
            notes.push("needs another Dreamer");
        }
        let from = if v.source == app_registry::SOURCE_LOCAL {
            String::new()
        } else {
            format!("  from {}", v.source)
        };
        println!(
            "{:<18} {:<10} sha256 {}  added {}{from}",
            v.version,
            notes.join(", "),
            &v.sha256[..v.sha256.len().min(12)],
            v.added
        );
    }
    Ok(())
}

/// `dream app info ID[@VERSION] [--json]`.
pub fn info(args: &[String]) -> Result<(), String> {
    let (rest, as_json) = json_flag(args);
    let [spec] = rest.as_slice() else {
        return Err(USAGE.into());
    };
    let config = config()?;
    let (what, wanted) = match spec.split_once('@') {
        Some((w, v)) => (w, Some(v)),
        None => (*spec, None),
    };
    let here = installed_named(&config, what).ok();
    let id = here
        .as_ref()
        .map_or_else(|| what.to_owned(), |h| h.id.clone());
    let reg = registry();
    // The version asked for; else the installed one; else the one an
    // install would choose.
    let chosen = match (wanted, &here) {
        (Some(w), _) => reg.choose(&id, Some(w), env!("CARGO_PKG_VERSION"))?,
        (None, Some(h)) => reg
            .versions(&id)?
            .into_iter()
            .find(|v| v.sha256 == h.sha256)
            .ok_or_else(|| {
                format!("the installed {id} is not in the registry; `dream app sync` records it")
            })?,
        (None, None) => reg.choose(&id, None, env!("CARGO_PKG_VERSION"))?,
    };
    let bytes = reg.package(&chosen.sha256)?;
    let entries = app_package::entries(&bytes)?;
    let manifest = manifest_of(&bytes)?;
    let table = manifest.parse::<toml::Table>().unwrap_or_default();
    let text = |key: &str| table.get(key).and_then(|v| v.as_str()).map(str::to_owned);
    let package = |key: &str| {
        table
            .get("package")
            .and_then(|p| p.get(key))
            .and_then(|v| v.as_str())
            .map(str::to_owned)
    };
    let list = |v: Option<&toml::Value>| -> Vec<String> {
        v.and_then(|v| v.as_array())
            .into_iter()
            .flatten()
            .filter_map(|x| {
                x.as_str()
                    .map(str::to_owned)
                    .or_else(|| x.as_integer().map(|n| format!("%{n}")))
            })
            .collect()
    };
    let needs = table.get("needs");
    let methods = list(needs.and_then(|n| n.get("methods")));
    let panes = list(needs.and_then(|n| n.get("panes")));
    let all_panes = needs
        .and_then(|n| n.get("all_panes"))
        .and_then(toml::Value::as_bool)
        .unwrap_or(false);
    let is_installed = here.as_ref().is_some_and(|h| h.sha256 == chosen.sha256);
    let v = json!({
        "id": id,
        "version": chosen.version,
        "title": text("title"),
        "description": package("description"),
        "license": package("license"),
        "sha256": chosen.sha256,
        "size": bytes.len(),
        "files": entries.len(),
        "source": chosen.source,
        "added": chosen.added,
        "yanked": chosen.yanked,
        "dreamer": chosen.dreamer,
        "installed": is_installed,
        "installed_as": here.as_ref().filter(|_| is_installed).map(|h| h.name.clone()),
        "grant": { "methods": methods, "panes": panes, "all_panes": all_panes },
        "capabilities": chosen.capabilities,
        "manifest": manifest,
    });
    if as_json {
        return print_json(&v);
    }
    println!("{id} {}", chosen.version);
    if let Some(t) = v["title"].as_str() {
        println!("  title      {t}");
    }
    if let Some(d) = v["description"].as_str() {
        println!("  about      {d}");
    }
    println!("  sha256     {}", chosen.sha256);
    println!(
        "  size       {} bytes in {} files",
        bytes.len(),
        entries.len()
    );
    println!("  source     {}", chosen.source);
    println!("  added      {}", chosen.added);
    if let Some(d) = &chosen.dreamer {
        println!("  needs      Dreamer {d}");
    }
    let mut may = methods.clone();
    if all_panes {
        may.push("every pane".into());
    } else if !panes.is_empty() {
        may.push(format!("panes {}", panes.join(" ")));
    }
    println!(
        "  grant      {}",
        if may.is_empty() {
            "nothing beyond its own pane".to_owned()
        } else {
            may.join(", ")
        }
    );
    match (&here, is_installed, chosen.yanked) {
        (Some(h), true, _) => println!("  installed  as {}", h.name),
        (_, _, true) => println!("  yanked     never chosen unless asked for by version"),
        _ => println!(
            "  installed  no (`dream app install {id}@{}`)",
            chosen.version
        ),
    }
    Ok(())
}

/// `dream app rollback NAME [VERSION] [--json]`: the version installed
/// before, or any version in the registry.
pub fn rollback(args: &[String]) -> Result<(), String> {
    let (rest, as_json) = json_flag(args);
    let (what, wanted) = match rest.as_slice() {
        [what] => (*what, None),
        [what, version] => (*what, Some(*version)),
        _ => return Err(USAGE.into()),
    };
    if let Err(e) = crate::installed::migrate() {
        eprintln!("dream: {e}");
    }
    let config = config()?;
    let here = installed_named(&config, what)?;
    let reg = registry();
    let target = match wanted {
        Some(w) => {
            let v = reg.choose(&here.id, Some(w), env!("CARGO_PKG_VERSION"))?;
            v.installable(&here.id)?;
            if v.sha256 == here.sha256 {
                return Err(format!("{} is at {} already", here.name, v.version));
            }
            v.version
        }
        None => reg
            .installed(&here.name)
            .into_iter()
            .rev()
            .find(|i| i.sha256 != here.sha256 && i.id == here.id)
            .map(|i| i.version)
            .ok_or_else(|| {
                format!(
                    "{} has no version installed before this one; `dream app versions {}` lists what the registry holds, and `dream app rollback {} VERSION` installs one",
                    here.name, here.id, here.name
                )
            })?,
    };
    let from = reg
        .versions(&here.id)?
        .into_iter()
        .find(|v| v.sha256 == here.sha256)
        .map(|v| v.version);
    crate::build::install_from_registry(&here.id, Some(&target), Some(here.name.clone()), as_json)?;
    if as_json {
        return print_json(
            &json!({ "name": here.name, "id": here.id, "version": target, "from": from }),
        );
    }
    println!(
        "rolled {} back to {target}{}",
        here.name,
        from.map(|f| format!(
            " (from {f}; `dream app rollback {}` returns to it)",
            here.name
        ))
        .unwrap_or_default()
    );
    Ok(())
}

/// Stop the instances of app `id` a running daemon supervises. A daemon
/// that is not running has none, and is not started for this.
fn stop_instances(id: &str) -> Vec<String> {
    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return Vec::new();
    };
    rt.block_on(async {
        let Ok(c) = client::Client::connect(&platform::socket_path(), "cli").await else {
            return Vec::new();
        };
        let Ok(api::Response::AppsInstances(all)) =
            c.call(api::Request::AppsInstances(api::Empty {})).await
        else {
            return Vec::new();
        };
        let mut stopped = Vec::new();
        for i in all.instances.into_iter().filter(|i| i.app_id == id) {
            let stop = api::Request::AppsStop(api::AppInstanceRef {
                instance: i.instance.clone(),
            });
            if c.call(stop).await.is_ok() {
                stopped.push(i.instance);
            }
        }
        stopped
    })
}

/// `dream app remove NAME [--json]`: uninstall it. Its versions stay in
/// the registry.
pub fn remove(args: &[String]) -> Result<(), String> {
    let (rest, as_json) = json_flag(args);
    let [what] = rest.as_slice() else {
        return Err(USAGE.into());
    };
    let config = config()?;
    let here = installed_named(&config, what)?;
    valid_name(&here.name)?;
    let stopped = stop_instances(&here.id);
    let apps = apps()?;
    let folder = apps.join(&here.name);
    let fail = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    // Hand edits are not thrown away with it.
    let edited = crate::installed::installed(&config)
        .into_iter()
        .any(|(n, s)| n == here.name && s == crate::installed::Standing::Edited);
    if edited {
        let aside = apps.join(format!(".edited-{}", here.name));
        let _ = std::fs::remove_dir_all(&aside);
        std::fs::rename(&folder, &aside).map_err(|e| fail(&folder, e))?;
    } else if folder.exists() {
        std::fs::remove_dir_all(&folder).map_err(|e| fail(&folder, e))?;
    }
    let rel = package_rel(&here.name);
    let package = config.join(&rel);
    std::fs::remove_file(&package).map_err(|e| fail(&package, e))?;
    let reg = registry();
    let kept = reg.versions(&here.id)?.len();
    reg.forget_installed(&reg.lock()?, &here.name)?;
    if as_json {
        print_json(&json!({
            "name": here.name,
            "id": here.id,
            "stopped": stopped,
            "versions_kept": kept,
            "edited_kept": edited,
        }))?;
    } else {
        println!("removed {} ({})", here.name, here.id);
        for i in &stopped {
            println!("  stopped its instance {i}");
        }
        if edited {
            println!(
                "  its folder had hand edits: kept as apps/.edited-{}",
                here.name
            );
        }
        println!(
            "  {kept} version(s) stay in the registry: `dream app install {}` installs it again",
            here.id
        );
        println!("  a pane that already shows it keeps running until it is closed");
    }
    crate::env::autosave(&[&rel], &format!("Remove app {}", here.name));
    Ok(())
}

/// `dream app prune [--keep N] [--json]`: drop the versions that are not
/// installed and that none of the environment's last N saves holds.
pub fn prune(args: &[String]) -> Result<(), String> {
    let (rest, as_json) = json_flag(args);
    let keep = match rest.as_slice() {
        [] => KEEP_SAVES,
        ["--keep", n] => n
            .parse()
            .map_err(|_| format!("--keep takes a number of saves, not `{n}`"))?,
        _ => return Err(USAGE.into()),
    };
    let config = config()?;
    let mut held: HashSet<String> = installed_here(&config)
        .into_iter()
        .map(|h| h.sha256)
        .collect();
    let env = environment::Environment::new(&config);
    let saved = if env.initialized().unwrap_or(false) {
        env.files_in_saves("packages", keep)?
    } else {
        Vec::new()
    };
    held.extend(saved.iter().map(|b| app_package::sha256_hex(b)));
    let reg = registry();
    let lock = reg.lock()?;
    let mut removed = Vec::new();
    let mut freed = 0u64;
    for id in reg.ids()? {
        for v in reg.versions(&id)? {
            if held.contains(&v.sha256) {
                continue;
            }
            if let Some(bytes) = reg.remove(&lock, &id, &v.version)? {
                freed += bytes;
                removed.push(
                    json!({ "id": id, "version": v.version, "sha256": v.sha256, "bytes": bytes }),
                );
            }
        }
    }
    if as_json {
        return print_json(
            &json!({ "removed": removed, "freed_bytes": freed, "saves_kept": keep }),
        );
    }
    if removed.is_empty() {
        println!(
            "nothing to remove: every version is installed or in one of the last {keep} saves"
        );
        return Ok(());
    }
    for r in &removed {
        println!(
            "removed {} {}",
            r["id"].as_str().unwrap_or_default(),
            r["version"].as_str().unwrap_or_default()
        );
    }
    println!(
        "{} version(s), {freed} bytes; kept what is installed and what the last {keep} saves hold",
        removed.len()
    );
    Ok(())
}

/// Move what an earlier Dreamer kept in `apps/.last-good/` into the
/// registry, as the version installed before the current one, and remove
/// the folder. What it moved.
pub(crate) fn migrate_last_good(config: &Path) -> Vec<String> {
    let last = config.join("apps").join(".last-good");
    let mut done = Vec::new();
    let Ok(entries) = std::fs::read_dir(&last) else {
        return done;
    };
    let reg = registry();
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let folder = e.path();
        let moved = (|| -> Result<(), String> {
            let packed = app_package::pack(&folder)?;
            let manifest = std::fs::read_to_string(folder.join(app_package::MANIFEST))
                .map_err(|e| format!("{}: {e}", folder.display()))?;
            let id = id_of(&manifest).unwrap_or_else(|| name.clone());
            let lock = reg.lock()?;
            // The version it was recorded as, if it was; else its
            // manifest's, or a dev version when that names other files.
            let known = reg
                .versions(&id)?
                .into_iter()
                .find(|v| v.sha256 == packed.sha256)
                .map(|v| v.version);
            drop(lock);
            let version = match known {
                Some(v) => v,
                None => {
                    let stated = manifest
                        .parse::<toml::Table>()
                        .ok()
                        .and_then(|t| t.get("version").and_then(|v| v.as_str()).map(str::to_owned))
                        .filter(|v| crate::installed::semver_ok(v))
                        .unwrap_or_else(|| "0.0.0".to_owned());
                    let taken = reg.versions(&id)?.iter().any(|v| v.version == stated);
                    let version = if taken {
                        reg.dev_version(&id, &stated, &packed.sha256)?
                    } else {
                        stated
                    };
                    crate::installed::record(&id, &version, &packed.bytes, &manifest, None)?;
                    version
                }
            };
            let lock = reg.lock()?;
            reg.note_installed(
                &lock,
                &name,
                Installed::now(&id, &version, &packed.sha256),
                true,
            )
        })();
        match moved {
            Ok(()) => {
                let _ = std::fs::remove_dir_all(&folder);
                done.push(name);
            }
            Err(e) => {
                eprintln!("dream: {name}: its kept version was not moved to the registry: {e}")
            }
        }
    }
    // Gone once it is empty.
    let _ = std::fs::remove_dir(&last);
    done
}

/// One check of `dream app publish`.
struct Check {
    what: &'static str,
    /// Why it failed; `None` when it passed.
    failed: Option<String>,
}

/// `dream app publish ID[@VERSION] [--json]`: every check publishing a
/// version will need, on the package the registry holds. Nothing is sent
/// anywhere: no registry accepts packages yet.
pub fn publish(args: &[String]) -> Result<(), String> {
    let (rest, as_json) = json_flag(args);
    let [spec] = rest.as_slice() else {
        return Err(USAGE.into());
    };
    let (what, wanted) = match spec.split_once('@') {
        Some((id, v)) => (id, Some(v)),
        None => (*spec, None),
    };
    let config = config()?;
    let id = id_named(&config, what);
    let reg = registry();
    let chosen = reg.choose(&id, wanted, env!("CARGO_PKG_VERSION"))?;
    let bytes = reg.package(&chosen.sha256)?;
    let manifest = manifest_of(&bytes)?;
    let table = manifest.parse::<toml::Table>().unwrap_or_default();
    let package = |key: &str| {
        table
            .get("package")
            .and_then(|p| p.get(key))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
    };
    let mut checks = Vec::new();

    // A namespace of its own: `local` is every machine's.
    let namespace = id.split_once('.').map(|(n, _)| n);
    checks.push(Check {
        what: "the id has a namespace of its own",
        failed: match namespace {
            None => Some(format!(
                "`{id}` has no namespace; an app is published as NAMESPACE.NAME, set in `id` of app.toml"
            )),
            Some(app_registry::LOCAL_NAMESPACE) => Some(format!(
                "`{id}` is in `local`, the namespace of apps that stay on one machine; give it yours in `id` of app.toml"
            )),
            Some(_) => None,
        },
    });

    let missing: Vec<&str> = ["description", "license"]
        .into_iter()
        .filter(|k| package(k).is_none())
        .collect();
    checks.push(Check {
        what: "[package] has a description and a license",
        failed: (!missing.is_empty()).then(|| {
            format!(
                "app.toml has no `{}` under [package]",
                missing.join("` and no `")
            )
        }),
    });

    // One version, one package: here, and what the index says of it.
    let lines: Vec<Version> = reg
        .versions(&id)?
        .into_iter()
        .filter(|v| v.version == chosen.version)
        .collect();
    let has = app_package::sha256_hex(&bytes);
    checks.push(Check {
        what: "the version names one package",
        failed: if lines.iter().any(|v| v.sha256 != has) {
            Some(format!(
                "{id} {} is in the index with other contents (sha256 {}); the package has {has}. A version is published once: raise `version`",
                chosen.version,
                lines
                    .iter()
                    .find(|v| v.sha256 != has)
                    .map_or("?", |v| v.sha256.as_str())
            ))
        } else {
            None
        },
    });

    // Packed again from its own files, twice: the same bytes each time.
    let scratch = std::env::temp_dir().join(format!("dreamer-publish-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    let repacked = app_package::unpack(&bytes, &scratch).and_then(|_| {
        let a = app_package::pack(&scratch)?;
        let b = app_package::pack(&scratch)?;
        Ok((a.sha256, b.sha256))
    });
    // A page built from a crate ([build]): the built files in the package
    // are those of the sources in it.
    let stale = repacked
        .is_ok()
        .then(|| crate::wasm::built(&scratch.join(app_package::MANIFEST)).err())
        .flatten();
    let _ = std::fs::remove_dir_all(&scratch);
    checks.push(Check {
        what: "the package is reproducible",
        failed: match repacked {
            Err(e) => Some(format!("it does not unpack and pack again: {e}")),
            Ok((a, b)) if a != b => Some(format!(
                "packing its files twice gave two packages (sha256 {a} and {b})"
            )),
            Ok((a, _)) if a != has => Some(format!(
                "packing its files gives sha256 {a}, not the package's {has}: it was not made by `dream app pack`"
            )),
            Ok(_) => None,
        },
    });

    checks.push(Check {
        what: "what is built is its sources'",
        failed: stale.map(|why| {
            format!("{why}; build the package (`dream app build`) and install it again")
        }),
    });

    // Nothing that must not leave this machine, as for the environment.
    let private = environment::Private::of(&config);
    let mut found = Vec::new();
    for e in app_package::entries(&bytes)? {
        let Ok(text) = std::str::from_utf8(&e.data) else {
            continue;
        };
        for (line, what) in environment::scan(text, &private) {
            found.push(format!("{}:{line}: {what}", e.path));
        }
    }
    checks.push(Check {
        what: "nothing private is in the package",
        failed: (!found.is_empty()).then(|| found.join("\n      ")),
    });

    let failed = checks.iter().filter(|c| c.failed.is_some()).count();
    if as_json {
        print_json(&json!({
            "id": id,
            "version": chosen.version,
            "sha256": has,
            "ready": failed == 0,
            "published": false,
            "checks": checks.iter().map(|c| json!({
                "check": c.what,
                "ok": c.failed.is_none(),
                "why": c.failed,
            })).collect::<Vec<_>>(),
        }))?;
    } else {
        println!("{id} {} (sha256 {has})", chosen.version);
        for c in &checks {
            match &c.failed {
                None => println!("  ok      {}", c.what),
                Some(why) => println!("  failed  {}\n      {why}", c.what),
            }
        }
    }
    if failed > 0 {
        return Err(format!(
            "{id} {} is not ready to publish: {failed} check(s) failed",
            chosen.version
        ));
    }
    if !as_json {
        println!(
            "every check passed. Publishing is not available yet: no registry accepts packages, and nothing was sent"
        );
    }
    Ok(())
}
