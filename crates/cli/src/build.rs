//! The small-app builder's steps, for people and agents alike:
//! check a package, preview it from its fixtures, install it (keeping the
//! version it replaces as the last good one), roll back, list, and launch
//! it in a real tmux pane with exactly the grant it declares.
//!
//! Checking and drawing are `dreamer-termapp`'s (`--check --json`,
//! `--preview`); this runs it and moves files. For a script app it first
//! builds the JavaScript from the `app.ts` (`strip`), so check, preview,
//! and install always run what the TypeScript says now.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use crate::daemon::DaemonArgs;

pub const USAGE: &str = "usage:
  dream app new NAME [--template table|form|monitor|browse|chat|window|web-rust] [--dir DIR]
                                          a working package to start from
  dream app build PATH [--json]           build what the package's [build] names: its Rust crate to WebAssembly for its pages
  dream app check PATH [--json]           validate a package (a directory or its app.toml); build and check its app.ts
  dream app types DIR                     write types/dreamer.d.ts (and a tsconfig.json) for editors;
                                          for a page in Rust, the bridge's module (src/dreamer.rs in its crate)
  dream app preview PATH [--text] [--size WxH] [--view NAME]
                                          draw it once from its fixtures as text, no daemon
  dream app preview PATH --open [--session $N]
                                          a live preview pane the desktop draws; reloads on save
  dream app preview PATH --png FILE [--session $N | --level observe|own|elsewhere]
                                          the desktop's drawing of the preview pane as a PNG;
                                          with --level, as an agent at that level takes it
  dream app test PATH [--update] [--size WxH]
                                          replay fixtures/events.jsonl and compare each screen with fixtures/expect/
  dream app pack PATH [-o FILE] [--json] check, then write <id>-<version>.dreamerapp and print its SHA-256
  dream app install PATH [--name NAME] [--dev]
                                          check, preview, record in the registry, and install (a folder or a .dreamerapp);
                                          --dev records the next VERSION-dev.N for work in progress
  dream app install ID[@VERSION] [--name NAME]
                                          install from the registry: the highest version that runs here, or VERSION
  dream app install URL[#REF] [--app NAME]... [--all] [--yes] [--name NAME]
                                          install from a git repository: its one app, the apps named, or all of them,
                                          at its default branch or at REF (a branch, a tag or a commit)
  dream app install ID [--yes]           when this machine does not hold ID: from the app repository that has it,
                                          asking first as an install from its address does
  dream app search [WORDS...] [--json]   the apps of the app repositories: id, version, tier, kind and origin
  dream app repo add URL[#REF] [--name NAME]
                                          look in a git repository of apps too; nothing of it is installed
  dream app repo list [--json]           the app repositories, and when each was last fetched
  dream app repo update [NAME...] [--quiet]
                                          fetch them again (the daemon does once a day unless catalog.refresh is off)
  dream app repo remove NAME             stop looking in one; what was installed from it stays
  dream app repo registry [URL|none|default]
                                          read the app registry at URL (an install by it fetches the commit it names
                                          and checks the package's hash), say which is read, read none, or read
                                          Dreamer's own again, which is the one read unless you say otherwise
  dream app verify PATH|NAME|ID|URL [--app FOLDER] [--no-review] [--with claude|codex]
                [--timeout SECONDS] [--json]
                                          a report on an app, kept by its package's SHA-256 and shown when it is
                                          installed or updated: what code checks found, and what an agent on your
                                          own Claude Code or Codex login found reading its files
  dream app update [NAME...] [--dry-run] [--yes]
                                          take the newer version of each app installed from a repository
  dream app versions ID [--json]          the versions the registry holds, and which is installed
  dream app info ID[@VERSION] [--json]    one version: its manifest, grant, hash, source and size
  dream app rollback NAME [VERSION] [--json]
                                          install the version installed before, or VERSION from the registry
  dream app remove NAME [--json]          uninstall it; its versions stay in the registry
  dream app prune [--keep N] [--json]     drop versions that are not installed and not in the last N saves (default 20)
  dream app publish ID[@VERSION] [--json]  run the checks publishing needs; nothing is sent (not available yet)
  dream app list                          installed packages, and any that differ from their package
  dream app sync [--quiet]                unpack each installed package whose folder is missing or edited
  dream app launch NAME [--session $N | --beside %N] [--request] [--new]
                                          run it in a new tmux window (or beside a pane) with the grant it declares;
                                          --request prints the apps.launch parameters instead;
                                          a window app (window.yaml) opens its window, or selects it with single: true
  dream app window show NAME [--json]     the window app's layout in force, and where it comes from
  dream app window edit NAME              edit your own layout (windows/<app id>.yaml), from the package's
  dream app window reset NAME             remove your layout: the package's opens again
  dream app start NAME [--json]           run an installed package as an app instance the daemon supervises, with no pane
  dream app ps [--json]                   the app instances the daemon runs
  dream app stop INSTANCE                 stop one
  dream app view INSTANCE [VIEW] [--beside %N | --session $N]
                                          show an instance's view (main when left out) in a new view pane,
                                          beside a pane or in a new window of a session
  dream app run APP_ID [--method M]... [--all-panes | --pane %N...] [--session $N] [--ttl-ms N]
                [--name NAME] -- PROGRAM [ARGS...]";

/// `dreamer-termapp` beside this program, else on `PATH`.
pub(crate) fn termapp() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|e| Some(e.parent()?.join("dreamer-termapp")))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("dreamer-termapp"))
}

/// A package's manifest: `PATH/app.toml` for a directory.
pub(crate) fn manifest(path: &str) -> PathBuf {
    let p = PathBuf::from(path);
    if p.is_dir() { p.join("app.toml") } else { p }
}

pub(crate) fn apps() -> Result<PathBuf, String> {
    workspace_config::config_dir()
        .map(|d| d.join("apps"))
        .ok_or_else(|| "cannot determine the configuration directory (HOME unset)".into())
}

/// The check's JSON: `ok`, and `id`, `version`, `title`, `needs`, or
/// `error`.
pub(crate) fn checked(manifest: &Path) -> Result<Value, String> {
    let out = Command::new(termapp())
        .arg("--check")
        .arg(manifest)
        .arg("--json")
        .output()
        .map_err(|e| format!("{}: {e}", termapp().display()))?;
    serde_json::from_slice(&out.stdout).map_err(|e| {
        format!(
            "dreamer-termapp --check: {e}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )
    })
}

/// What keeps a package that runs from being installed: an id or version
/// that is not one a registry takes, or a Dreamer older than it needs.
pub(crate) fn installable(v: &Value) -> Result<(), String> {
    let refused: Vec<&str> = v["identity"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .chain(v["runs_here"].as_str())
        .collect();
    if refused.is_empty() {
        Ok(())
    } else {
        Err(refused.join("\n"))
    }
}

pub(crate) fn ok_or_error(v: &Value) -> Result<(), String> {
    if v["ok"] == Value::Bool(true) {
        Ok(())
    } else {
        Err(v["error"].as_str().unwrap_or("invalid package").to_owned())
    }
}

pub(crate) fn preview_text(
    manifest: &Path,
    size: Option<&str>,
    view: Option<&str>,
) -> Result<String, String> {
    let mut cmd = Command::new(termapp());
    cmd.arg("--preview").arg(manifest);
    if let Some(s) = size {
        cmd.args(["--size", s]);
    }
    if let Some(v) = view {
        cmd.args(["--view", v]);
    }
    let out = cmd
        .output()
        .map_err(|e| format!("{}: {e}", termapp().display()))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
    }
}

pub fn check(args: &[String]) -> Result<(), String> {
    let (path, json) = match args {
        [p] => (p, false),
        [p, j] if j == "--json" => (p, true),
        _ => return Err(USAGE.into()),
    };
    let m = manifest(path);
    if let Err(e) = crate::strip::build(&m).and_then(|()| crate::wasm::fresh(&m)) {
        if json {
            println!(
                "{}",
                serde_json::json!({ "ok": false, "error": e, "problems": [] })
            );
            std::process::exit(1);
        }
        return Err(e);
    }
    let problems = crate::strip::type_problems(&m);
    let v = match checked(&m) {
        Ok(v) => v,
        Err(e) if !problems.is_empty() => serde_json::json!({ "ok": false, "error": e }),
        Err(e) => return Err(e),
    };
    let mut v = with_problems(v, &problems);
    if v["ok"] == Value::Bool(true)
        && let Err(e) = installable(&v)
    {
        v["ok"] = Value::Bool(false);
        v["error"] = Value::String(e);
    }
    if !json && !problems.is_empty() {
        let mut lines: Vec<String> = problems.iter().map(ToString::to_string).collect();
        if let Some(e) = v["error"].as_str().filter(|e| *e != lines[0]) {
            lines.push(e.to_owned());
        }
        return Err(lines.join("\n"));
    }
    if json {
        println!("{v}");
        if ok_or_error(&v).is_err() {
            // The JSON says why; only the exit status is left to give.
            std::process::exit(1);
        }
        return Ok(());
    }
    ok_or_error(&v)?;
    println!(
        "ok: {} {} ({}); needs {}",
        v["id"].as_str().unwrap_or(""),
        v["version"].as_str().unwrap_or(""),
        v["title"].as_str().unwrap_or(""),
        needs_text(&v["needs"])
    );
    for a in v["advice"].as_array().into_iter().flatten() {
        let (node, message) = (
            a["node"].as_str().unwrap_or(""),
            a["message"].as_str().unwrap_or(""),
        );
        if node.is_empty() {
            println!("advice: {message}");
        } else {
            println!("advice: `{node}`: {message}");
        }
    }
    Ok(())
}

/// The check's JSON with a script app's type-level mistakes as `problems`
/// (`file`, `line`, `column`, `message`); any of them fails the check, and
/// the first is the `error` when the package has none of its own.
fn with_problems(mut v: Value, problems: &[crate::typecheck::Problem]) -> Value {
    v["problems"] = serde_json::to_value(problems).unwrap_or_default();
    if let Some(first) = problems.first() {
        v["ok"] = Value::Bool(false);
        if !v["error"].is_string() {
            v["error"] = Value::String(first.to_string());
        }
    }
    v
}

/// The declarations an editor needs beside app.ts.
const TSCONFIG: &str = r#"{
  "compilerOptions": {
    "target": "es2023",
    "lib": ["es2023"],
    "module": "es2022",
    "moduleResolution": "bundler",
    "strict": true,
    "noEmit": true
  },
  "include": ["*.ts", "types/dreamer.d.ts"]
}
"#;

/// `dream app types DIR`: write `types/dreamer.d.ts` into a package, and a
/// `tsconfig.json` that uses it when the package has none. For a package
/// whose page is a Rust crate (`[build] builder = "rust-wasm"`), write the
/// bridge's module into the crate instead (`src/dreamer.rs`).
pub fn types(args: &[String]) -> Result<(), String> {
    let [path] = args else {
        return Err(USAGE.into());
    };
    let dir = PathBuf::from(path);
    if !dir.is_dir() {
        return Err(format!("{path} is not a directory"));
    }
    let fail = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    // A page written in Rust: the bridge as a module of its crate.
    let manifest = dir.join("app.toml");
    if manifest.is_file()
        && let Some(module) = crate::wasm::bridge_module(&manifest)?
    {
        if let Some(src) = module.parent() {
            std::fs::create_dir_all(src).map_err(|e| fail(src, e))?;
        }
        std::fs::write(&module, api::RUST_PAGE_BINDINGS).map_err(|e| fail(&module, e))?;
        println!(
            "wrote {}\n\
             add `mod dreamer;` to the crate, and these to its dependencies: \
             wasm-bindgen-futures, js-sys, serde (with `derive`), serde_json",
            module.display()
        );
        return Ok(());
    }
    let types = dir.join("types");
    std::fs::create_dir_all(&types).map_err(|e| fail(&types, e))?;
    let dts = types.join("dreamer.d.ts");
    std::fs::write(&dts, api::TYPESCRIPT_DECLARATIONS).map_err(|e| fail(&dts, e))?;
    println!("wrote {}", dts.display());
    let tsconfig = dir.join("tsconfig.json");
    if !tsconfig.exists() {
        std::fs::write(&tsconfig, TSCONFIG).map_err(|e| fail(&tsconfig, e))?;
        println!("wrote {}", tsconfig.display());
    }
    Ok(())
}

fn needs_text(n: &Value) -> String {
    let methods: Vec<&str> = n["methods"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let panes = if n["all_panes"] == Value::Bool(true) {
        "every pane".to_owned()
    } else {
        match n["panes"].as_array().map(Vec::len).unwrap_or(0) {
            0 => "no panes".to_owned(),
            k => format!("{k} panes"),
        }
    };
    let env: Vec<&str> = n["env"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let reads = if env.is_empty() {
        String::new()
    } else {
        format!("; reads {} from your shell", env.join(", "))
    };
    format!("{} on {panes}{reads}", methods.join(", "))
}

/// A package path and its options: the flags in `switches`, and
/// `--size WxH`.
fn path_and_flags<'a>(
    args: &'a [String],
    switches: &[&str],
) -> Result<(&'a str, Vec<&'a str>, Option<&'a str>), String> {
    let [path, rest @ ..] = args else {
        return Err(USAGE.into());
    };
    if path.starts_with('-') {
        return Err(USAGE.into());
    }
    let (mut on, mut size) = (Vec::new(), None);
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--size" => size = Some(it.next().ok_or("--size needs WIDTHxHEIGHT")?.as_str()),
            s if switches.contains(&s) => on.push(s),
            other => return Err(format!("unknown option {other}\n{USAGE}")),
        }
    }
    Ok((path, on, size))
}

/// Where a package's expected screens are: `fixtures/expect/` beside its
/// manifest.
fn expect_dir(manifest: &Path) -> PathBuf {
    manifest
        .parent()
        .unwrap_or(Path::new("."))
        .join("fixtures")
        .join("expect")
}

/// `NNN.txt`: the screen after event `n` (0, the first view).
fn screen_file(n: usize) -> String {
    format!("{n:03}.txt")
}

/// The screens of a package's test, from `dreamer-termapp --replay`: the
/// first view, then one after each event.
fn replayed(manifest: &Path, size: Option<&str>) -> Result<Vec<String>, String> {
    let mut cmd = Command::new(termapp());
    cmd.arg("--replay").arg(manifest);
    if let Some(s) = size {
        cmd.args(["--size", s]);
    }
    let out = cmd
        .output()
        .map_err(|e| format!("{}: {e}", termapp().display()))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    let v: Value = serde_json::from_slice(&out.stdout)
        .map_err(|e| format!("dreamer-termapp --replay: {e}"))?;
    Ok(v["screens"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|s| s.as_str().unwrap_or_default().to_owned())
                .collect()
        })
        .unwrap_or_default())
}

/// The expected screens kept now, by number.
fn kept_screens(dir: &Path) -> Vec<usize> {
    let mut kept: Vec<usize> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let n = name.strip_suffix(".txt")?;
            (n.len() == 3).then(|| n.parse().ok())?
        })
        .collect();
    kept.sort_unstable();
    kept
}

/// Replay a package's events and write each screen as its expected one,
/// removing expected screens no event makes any more. How many there are.
pub fn record(manifest: &Path, size: Option<&str>) -> Result<usize, String> {
    let screens = replayed(manifest, size)?;
    let dir = expect_dir(manifest);
    let fail = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    std::fs::create_dir_all(&dir).map_err(|e| fail(&dir, e))?;
    for (n, s) in screens.iter().enumerate() {
        let file = dir.join(screen_file(n));
        std::fs::write(&file, s).map_err(|e| fail(&file, e))?;
    }
    for n in kept_screens(&dir) {
        if n >= screens.len() {
            let file = dir.join(screen_file(n));
            std::fs::remove_file(&file).map_err(|e| fail(&file, e))?;
        }
    }
    Ok(screens.len())
}

/// The events of a test as written, for naming them in a failure.
fn event_lines(manifest: &Path) -> Vec<String> {
    let file = manifest
        .parent()
        .unwrap_or(Path::new("."))
        .join("fixtures")
        .join("events.jsonl");
    std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

/// The rows that differ between two screens: each row's number, then the
/// expected (`-`) and the drawn (`+`) row.
fn screen_diff(expected: &str, drawn: &str) -> String {
    let (a, b): (Vec<&str>, Vec<&str>) = (expected.lines().collect(), drawn.lines().collect());
    let mut out = String::new();
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i), b.get(i));
        if x != y {
            out.push_str(&format!(
                "  {:>3} - {}\n  {:>3} + {}\n",
                i + 1,
                x.copied().unwrap_or("<no row>"),
                i + 1,
                y.copied().unwrap_or("<no row>")
            ));
        }
    }
    out
}

/// `dream app test PATH [--update] [--size WxH]`.
pub fn test(args: &[String]) -> Result<(), String> {
    let (path, on, size) = path_and_flags(args, &["--update"])?;
    let m = manifest(path);
    crate::strip::build(&m)?;
    if on.contains(&"--update") {
        let n = record(&m, size)?;
        println!(
            "recorded {n} expected screens in {}",
            expect_dir(&m).display()
        );
        return Ok(());
    }
    let screens = replayed(&m, size)?;
    let dir = expect_dir(&m);
    let events = event_lines(&m);
    let mut failures = Vec::new();
    for (n, drawn) in screens.iter().enumerate() {
        let what = match n {
            0 => "the first view".to_owned(),
            n => format!(
                "after event {n} {}",
                events.get(n - 1).map_or("", String::as_str)
            ),
        };
        let file = dir.join(screen_file(n));
        match std::fs::read_to_string(&file) {
            Err(_) => failures.push(format!(
                "{what}: {} is missing; `dream app test {path} --update` records it",
                file.display()
            )),
            Ok(expected) if expected != *drawn => failures.push(format!(
                "{what}: the screen differs from {}\n{}",
                file.display(),
                screen_diff(&expected, drawn)
            )),
            Ok(_) => {}
        }
    }
    for n in kept_screens(&dir) {
        if n >= screens.len() {
            failures.push(format!(
                "{}: no event draws it any more",
                dir.join(screen_file(n)).display()
            ));
        }
    }
    if failures.is_empty() {
        println!(
            "ok: {} screens match ({} events)",
            screens.len(),
            screens.len().saturating_sub(1)
        );
        return Ok(());
    }
    Err(format!(
        "{}\n{} of {} screens differ; after a deliberate change, `dream app test {path} --update` records them",
        failures.join("\n"),
        failures.len(),
        screens.len()
    ))
}

/// A name for the installed directory: letters, digits, `-`, `_`, `.`.
pub(crate) fn valid_name(name: &str) -> Result<(), String> {
    let ok = !name.is_empty()
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    if ok {
        Ok(())
    } else {
        Err(format!(
            "`{name}` is not a package name (letters, digits, -, _, .)"
        ))
    }
}

/// `dream app pack PATH [-o FILE] [--json]`.
pub fn pack(args: &[String]) -> Result<(), String> {
    let (mut path, mut out, mut json) = (None, None, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-o" => out = Some(PathBuf::from(it.next().ok_or(USAGE)?)),
            "--json" => json = true,
            p if path.is_none() && !p.starts_with('-') => path = Some(p.to_owned()),
            _ => return Err(USAGE.into()),
        }
    }
    let m = manifest(&path.ok_or(USAGE)?);
    let dir = m.parent().ok_or("no package directory")?.to_path_buf();
    if m.file_name().and_then(|n| n.to_str()) != Some(app_package::MANIFEST) {
        return Err("pack a package directory, whose manifest is app.toml".into());
    }
    crate::strip::build(&m)?;
    crate::wasm::fresh(&m)?;
    let problems = crate::strip::type_problems(&m);
    if !problems.is_empty() {
        let lines: Vec<String> = problems.iter().map(ToString::to_string).collect();
        return Err(lines.join("\n"));
    }
    let v = checked(&m)?;
    ok_or_error(&v)?;
    installable(&v)?;
    let (id, version) = (
        v["id"].as_str().unwrap_or_default(),
        v["version"].as_str().unwrap_or_default(),
    );
    let packed = app_package::pack(&dir)?;
    let out = out.unwrap_or_else(|| PathBuf::from(app_package::file_name(id, version)));
    std::fs::write(&out, &packed.bytes).map_err(|e| format!("{}: {e}", out.display()))?;
    if json {
        println!(
            "{}",
            serde_json::json!({
                "ok": true,
                "id": id,
                "version": version,
                "file": out,
                "sha256": packed.sha256,
                "bytes": packed.bytes.len(),
                "files": packed.files,
            })
        );
    } else {
        println!(
            "packed {id} {version}: {} ({} files, {} bytes)\nsha256 {}",
            out.display(),
            packed.files.len(),
            packed.bytes.len(),
            packed.sha256
        );
    }
    Ok(())
}

pub fn install(args: &[String]) -> Result<(), String> {
    let (mut what, mut name, mut dev) = (None, None, false);
    // What only a repository takes.
    let (mut chosen, mut all, mut yes) = (Vec::new(), false, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--name" => name = Some(it.next().ok_or(USAGE)?.clone()),
            "--dev" => dev = true,
            "--app" => chosen.push(it.next().ok_or(USAGE)?.clone()),
            "--all" => all = true,
            "--yes" => yes = true,
            p if what.is_none() && !p.starts_with('-') => what = Some(p.to_owned()),
            _ => return Err(USAGE.into()),
        }
    }
    let what = what.ok_or(USAGE)?;
    // Installed by an earlier Dreamer: recorded before anything changes.
    if let Err(e) = crate::installed::migrate() {
        eprintln!("dream: {e}");
    }
    let file = Path::new(&what);
    if !file.exists() && crate::gitapps::is_repository(&what) {
        if dev {
            return Err("--dev is for a folder you are working on, not a repository".into());
        }
        return crate::gitapps::install(&what, &chosen, all, yes, name);
    }
    // An id may come from an app repository, which asks first.
    let by_id = !file.exists() && !what.contains('/') && !dev;
    if !chosen.is_empty() || all || (yes && !by_id) {
        return Err(format!(
            "--app, --all and --yes are for a git repository's address, and `{what}` is not one\n{USAGE}"
        ));
    }
    if file.is_file() && file.extension().and_then(|e| e.to_str()) == Some(app_package::EXTENSION) {
        return install_package(file, name, dev);
    }
    if file.exists() {
        return install_dir(&what, name, dev);
    }
    if what.contains('/') || dev {
        return Err(format!("{what}: no such folder or package file"));
    }
    install_registered(&what, name, yes)
}

/// Install a `.dreamerapp`: unpack it beside the installed apps, install
/// that folder, and remove it again.
fn install_package(file: &Path, name: Option<String>, dev: bool) -> Result<(), String> {
    let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let apps = apps()?;
    let unpacked = apps.join(format!(".unpack-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&unpacked);
    let result = app_package::unpack(&bytes, &unpacked)
        .map_err(|e| format!("{}: {e}", file.display()))
        .and_then(|u| {
            println!("unpacked {} (sha256 {})", file.display(), u.sha256);
            install_dir(&unpacked.display().to_string(), name, dev)
        });
    let _ = std::fs::remove_dir_all(&unpacked);
    result
}

/// Whether the install steps say what they do (not while a command
/// prints JSON).
static QUIET: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Print a line of an install's progress, unless the command prints JSON.
pub(crate) fn say(line: String) {
    if !QUIET.load(std::sync::atomic::Ordering::Relaxed) {
        println!("{line}");
    }
}

/// `ID[@VERSION]` from the registry.
fn install_registered(spec: &str, name: Option<String>, yes: bool) -> Result<(), String> {
    let (id, wanted) = match spec.split_once('@') {
        Some((id, v)) => (id, Some(v)),
        None => (spec, None),
    };
    // Not held on this machine: an app repository may have it. It is
    // fetched and asked about as an install from its address is.
    let held = crate::installed::registry()
        .versions(id)
        .is_ok_and(|v| !v.is_empty());
    if !held && wanted.is_none() {
        let hits = crate::catalog::by_id(id)?;
        match hits.as_slice() {
            [] => {}
            [hit] if hit.pinned.is_some() => {
                let Some((url, entry, release)) = &hit.pinned else {
                    return Err("no entry".into());
                };
                return crate::registry::install(url, entry, release, name, yes);
            }
            [hit] => {
                let spec = match &hit.repo.reference {
                    Some(r) => format!("{}#{r}", hit.repo.url),
                    None => hit.repo.url.clone(),
                };
                let app = if hit.app.path.is_empty() {
                    Vec::new()
                } else {
                    vec![hit.app.path.clone()]
                };
                return crate::gitapps::install(&spec, &app, false, yes, name);
            }
            several => {
                let from: Vec<String> = several
                    .iter()
                    .map(|h| {
                        format!(
                            "  {} ({}): dream app install {} --app {}",
                            h.repo.name,
                            h.tier.name(),
                            h.repo.url,
                            if h.app.path.is_empty() {
                                id
                            } else {
                                &h.app.path
                            }
                        )
                    })
                    .collect();
                return Err(format!(
                    "{id} is in {} repositories; install it from the one you mean:\n{}",
                    several.len(),
                    from.join("\n")
                ));
            }
        }
        if yes {
            return Err(format!(
                "{id} is not held on this machine and no app repository has it (`dream app search`)"
            ));
        }
    } else if yes {
        return Err(format!(
            "--yes is for an app fetched from a repository; {id} is held on this machine"
        ));
    }
    install_from_registry(id, wanted, name, false)
}

/// Install version `wanted` of `id` (or the one to choose) from the
/// registry as `name`. With `quiet`, nothing is printed.
pub(crate) fn install_from_registry(
    id: &str,
    wanted: Option<&str>,
    name: Option<String>,
    quiet: bool,
) -> Result<(), String> {
    QUIET.store(quiet, std::sync::atomic::Ordering::Relaxed);
    let reg = crate::installed::registry();
    let chosen = reg.choose(id, wanted, env!("CARGO_PKG_VERSION"))?;
    chosen.installable(id)?;
    // Listed by a registry and not held here: it is fetched by its entry
    // there, which names the commit, and checked against this hash.
    if let Ok(app_registry::Source::Registry(url)) = chosen.origin()
        && !reg.package_path(&chosen.sha256).is_file()
    {
        let entry = workspace_config::config_dir()
            .and_then(|c| crate::catalog::registry_url(&c))
            .filter(|set| *set == url)
            .and_then(|_| crate::registry::held(&url))
            .and_then(|h| h.served.apps.into_iter().find(|a| a.id == id));
        let release = entry.as_ref().and_then(|e| {
            e.versions
                .iter()
                .find(|r| r.version == chosen.version && r.sha256 == chosen.sha256)
        });
        return match (&entry, release) {
            (Some(e), Some(r)) => crate::registry::install(&url, e, r, name, false),
            _ => Err(format!(
                "{id} {} comes from the registry at {url}, and is not held on this machine. This machine does not read that registry, or it no longer lists that package: `dream app repo registry {url}` reads it",
                chosen.version
            )),
        };
    }
    let bytes = reg.package(&chosen.sha256).map_err(|e| {
        // Named by an index that came from elsewhere, and never fetched.
        match chosen.origin() {
            Ok(app_registry::Source::Git { url, rev }) => format!(
                "{id} {} is not held on this machine: it is commit {rev} of {url}. `dream app install {url}#{rev}` fetches it",
                chosen.version
            ),
            _ => e,
        }
    })?;
    let apps = apps()?;
    let unpacked = apps.join(format!(".unpack-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&unpacked);
    let result = app_package::unpack(&bytes, &unpacked).and_then(|_| {
        let m = unpacked.join(app_package::MANIFEST);
        crate::strip::build(&m)?;
        let v = checked(&m)?;
        ok_or_error(&v)?;
        // Only what makes it unable to run here: an id or version from
        // before the identity checks was recorded as it was installed.
        if let Some(why) = v["runs_here"].as_str() {
            return Err(why.to_owned());
        }
        Ok(())
    });
    let _ = std::fs::remove_dir_all(&unpacked);
    result?;
    say(format!(
        "{id} {} from the registry (sha256 {})",
        chosen.version, chosen.sha256
    ));
    crate::installed::deploy(
        &name.unwrap_or_else(|| id.to_owned()),
        id,
        &chosen.version,
        &bytes,
        None,
    )
}

fn install_dir(path: &str, name: Option<String>, dev: bool) -> Result<(), String> {
    let ready = prepare(path)?;
    ready.says_what_it_reads();
    ready.install(name, dev, None)
}

/// A package folder that passed every check an install makes, packed.
pub(crate) struct Ready {
    pub(crate) id: String,
    /// The check's JSON: `version`, `title`, `needs`.
    pub(crate) checked: Value,
    pub(crate) manifest: String,
    pub(crate) packed: app_package::Packed,
}

/// Build, check and pack the package folder at `path` (or its
/// `app.toml`), changing nothing outside it.
pub(crate) fn prepare(path: &str) -> Result<Ready, String> {
    let m = manifest(path);
    let dir = m.parent().ok_or("no package directory")?.to_path_buf();
    if m.file_name().and_then(|n| n.to_str()) != Some(app_package::MANIFEST) {
        return Err("install a package directory, whose manifest is app.toml".into());
    }
    crate::strip::build(&m)?;
    crate::wasm::fresh(&m)?;
    let problems = crate::strip::type_problems(&m);
    if !problems.is_empty() {
        let lines: Vec<String> = problems.iter().map(ToString::to_string).collect();
        return Err(lines.join("\n"));
    }
    let v = checked(&m)?;
    ok_or_error(&v)?;
    installable(&v)?;
    let id = v["id"].as_str().unwrap_or_default().to_owned();
    // A package with fixtures must draw from them.
    if dir.join("fixtures").is_dir() {
        preview_text(&m, None, None).map_err(|e| format!("the preview failed: {e}"))?;
    }
    let packed = app_package::pack(&dir)?;
    let manifest = std::fs::read_to_string(&m).map_err(|e| format!("{}: {e}", m.display()))?;
    Ok(Ready {
        id,
        checked: v,
        manifest,
        packed,
    })
}

impl Ready {
    pub(crate) fn version(&self) -> &str {
        self.checked["version"].as_str().unwrap_or_default()
    }

    /// The variables it reads from the shell.
    pub(crate) fn reads(&self) -> Vec<&str> {
        self.checked["needs"]["env"]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default()
    }

    /// What it will read from the shell, said before it is installed.
    fn says_what_it_reads(&self) {
        let reads = self.reads();
        if !reads.is_empty() {
            say(format!(
                "{} reads {} from your shell each time it starts (names only are kept; no value is stored)",
                self.id,
                reads.join(", ")
            ));
        }
    }

    /// Record it in the registry and install it as `name` (its id when
    /// left out). `from` is the repository it was taken from.
    pub(crate) fn install(
        &self,
        name: Option<String>,
        dev: bool,
        from: Option<app_registry::Origin>,
    ) -> Result<(), String> {
        let name = name.unwrap_or_else(|| self.id.clone());
        valid_name(&name)?;
        let version =
            crate::installed::version_for(&self.id, self.version(), &self.packed.sha256, dev)?;
        crate::installed::record(
            &self.id,
            &version,
            &self.packed.bytes,
            &self.manifest,
            from.as_ref(),
        )?;
        crate::installed::deploy(&name, &self.id, &version, &self.packed.bytes, from)
    }
}

pub fn list() -> Result<(), String> {
    let apps = apps()?;
    let config = apps
        .parent()
        .ok_or("no configuration directory")?
        .to_path_buf();
    let installed = crate::installed::installed(&config);
    if installed.is_empty() {
        println!("no packages in {}", apps.display());
    }
    let held = environment::arrival::waiting(&config, &platform::state_dir());
    for (n, standing) in installed {
        let waits = environment::arrival::held(&held, environment::arrival::Kind::App, &n);
        let note = format!(
            "{}{}",
            standing.note(),
            if waits {
                "  (waiting for approval: `dream env approve`)"
            } else {
                ""
            }
        );
        if standing == crate::installed::Standing::Missing {
            println!("{n}{note}");
            continue;
        }
        let v = checked(&apps.join(&n).join("app.toml"))?;
        // It runs; `dream app check` says what to fix before installing
        // it again.
        let fix = if installable(&v).is_err() {
            "  (needs a fix: see `dream app check`)"
        } else {
            ""
        };
        let id = v["id"].as_str().unwrap_or("");
        // The version it was recorded as, which for a `--dev` install is
        // not the manifest's. A folder edited by hand is not its package,
        // so it shows what its own manifest says.
        let recorded = (standing == crate::installed::Standing::Same)
            .then(|| crate::appversions::recorded_version(&config, &n, id))
            .flatten();
        match ok_or_error(&v) {
            Ok(()) => println!(
                "{n}  {id} {}  {}{fix}{note}",
                recorded.as_deref().or(v["version"].as_str()).unwrap_or(""),
                v["title"].as_str().unwrap_or("")
            ),
            Err(e) => println!("{n}  invalid: {e}{note}"),
        }
    }
    Ok(())
}

/// An app that arrived with the environment and is not approved is not
/// launched (the daemon refuses it too).
pub(crate) fn held_app(name: &str) -> Result<(), String> {
    use environment::arrival::{Kind, held, waiting};
    let Some(config) = workspace_config::config_dir() else {
        return Ok(());
    };
    if held(&waiting(&config, &platform::state_dir()), Kind::App, name) {
        return Err(format!(
            "app `{name}` arrived with the environment and has not run on this machine: it waits for approval (`dream env approve {name}`)"
        ));
    }
    Ok(())
}

/// The `apps.launch` request that runs the installed package `name` with
/// the grant it declares: in a new window of session 0 until the caller
/// says where (`session`, or `split` to open it beside a pane).
pub(crate) fn launch_request(name: &str) -> Result<api::LaunchApp, String> {
    valid_name(name)?;
    held_app(name)?;
    // An installed app, or one that ships with Dreamer.
    let Some(m) = workspace_config::builtin::app_folder(name).map(|d| d.join("app.toml")) else {
        return Err(format!("{name} is not installed (see `dream app list`)"));
    };
    let v = checked(&m)?;
    ok_or_error(&v)?;
    let n = &v["needs"];
    let grant = api::Grant {
        methods: n["methods"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        all_panes: n["all_panes"] == Value::Bool(true),
        panes: n["panes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .filter_map(|p| u32::try_from(p).ok())
            .collect(),
        ..api::Grant::default()
    };
    Ok(api::LaunchApp {
        app_id: v["id"].as_str().unwrap_or(name).to_owned(),
        grant: Some(grant),
        argv: vec![termapp().display().to_string(), m.display().to_string()],
        name: Some(name.to_owned()),
        ..api::LaunchApp::default()
    })
}

/// The session of `pane`, else the first session.
pub(crate) async fn session_of(c: &client::Client, pane: Option<u32>) -> Result<u32, String> {
    let api::Response::TmuxTopology(t) = c
        .call(api::Request::TmuxTopology(api::TopologyParams::default()))
        .await
        .map_err(crate::daemon::explain)?
    else {
        return Err("unexpected reply".into());
    };
    let window = pane.and_then(|p| t.panes.iter().find(|x| x.id == p).map(|x| x.window));
    window
        .and_then(|w| t.windows.iter().find(|x| x.id == w))
        .and_then(|w| w.sessions.first().copied())
        .or_else(|| t.sessions.first().map(|s| s.id))
        .ok_or_else(|| "tmux has no sessions".into())
}

/// What identifies the contents of the package installed in `dir`: a
/// digest of every file's path and bytes. The daemon starts a window
/// app's instance again when it differs from the one it was opened with.
fn stamp(dir: &Path) -> Option<String> {
    fn walk(dir: &Path, files: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, files);
            } else {
                files.push(p);
            }
        }
    }
    use std::hash::{Hash as _, Hasher as _};
    let mut files = Vec::new();
    walk(dir, &mut files);
    files.sort();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for f in &files {
        f.strip_prefix(dir).unwrap_or(f).hash(&mut h);
        std::fs::read(f).ok()?.hash(&mut h);
    }
    (!files.is_empty()).then(|| format!("{:016x}", h.finish()))
}

/// `dream app launch NAME [--session $N | --beside %N] [--request] [--new]`.
pub fn launch(d: &DaemonArgs, args: &[String]) -> Result<(), String> {
    let [name, rest @ ..] = args else {
        return Err(USAGE.into());
    };
    let (mut session_id, mut beside, mut request, mut another) = (None, None, false, false);
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        let mut value = || it.next().cloned().ok_or(format!("{a} needs a value"));
        match a.as_str() {
            "--session" => {
                let v = value()?;
                session_id = Some(
                    v.trim_start_matches('$')
                        .parse::<u32>()
                        .map_err(|_| format!("`{v}` is not a session id"))?,
                );
            }
            "--beside" => {
                let v = value()?;
                beside = Some(
                    v.trim_start_matches('%')
                        .parse::<u32>()
                        .map_err(|_| format!("`{v}` is not a pane (%N)"))?,
                );
            }
            "--request" => request = true,
            "--new" => another = true,
            other => return Err(format!("unknown option {other}\n{USAGE}")),
        }
    }
    let window = apps()?.join(name).join(workspace_config::window_app::FILE);
    if another && !window.is_file() {
        return Err(format!(
            "{name} is not a window app: launching it again already opens another pane (no --new)"
        ));
    }
    if window.is_file() {
        if beside.is_some() || request {
            return Err(format!(
                "{name} is a window app: it opens a window of its own (no --beside or --request)"
            ));
        }
        return launch_window(d, name, session_id, another);
    }
    let mut r = launch_request(name)?;
    r.split = beside;
    if request {
        // For a client that launches on a connection of its own (Dreamer's
        // pi extension): it says where.
        println!("{}", serde_json::to_string(&r).map_err(|e| e.to_string())?);
        return Ok(());
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(async {
        let c = crate::remote::session(d).await?;
        r.session = match session_id {
            Some(s) => s,
            None => session_of(&c, beside).await?,
        };
        let api::Response::AppsLaunch(l) = c
            .call(api::Request::AppsLaunch(r.clone()))
            .await
            .map_err(crate::daemon::explain)?
        else {
            return Err("unexpected reply".into());
        };
        println!(
            "launched {} in pane %{} (launch {})",
            r.app_id, l.pane, l.launch_id
        );
        Ok(())
    })
}

/// `dream app launch NAME` for a window app: its instance and the window
/// its `window.yaml` lays out, whose terminals start here.
/// The `apps.open_window` request for installed window app `name`, with
/// the layout in force (a layout of the user's that does not validate is
/// reported on stderr, and the package's is used); its terminals start
/// in `cwd`.
pub(crate) fn window_request(
    name: &str,
    cwd: Option<String>,
    session: Option<u32>,
) -> Result<api::OpenWindowApp, String> {
    held_app(name)?;
    let package = apps()?.join(name).join(workspace_config::window_app::FILE);
    let layout = layout_in_force(name, &package)?;
    if let Some(why) = &layout.refused {
        eprintln!(
            "dream: {why}\ndream: your layout does not validate; the package's opens instead"
        );
    }
    let launch = launch_request(name)?;
    let mut argv = launch.argv.clone();
    argv.insert(1, "--instance".into());
    Ok(api::OpenWindowApp {
        app_id: launch.app_id,
        grant: launch.grant,
        argv,
        cwd,
        layout: layout.text,
        session,
        stamp: stamp(&apps()?.join(name)),
        ..api::OpenWindowApp::default()
    })
}

fn launch_window(
    d: &DaemonArgs,
    name: &str,
    session: Option<u32>,
    another: bool,
) -> Result<(), String> {
    let mut r = window_request(
        name,
        std::env::current_dir()
            .ok()
            .map(|p| p.display().to_string()),
        session,
    )?;
    r.another = another;
    let app_id = r.app_id.clone();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(async {
        let c = crate::remote::session(d).await?;
        let api::Response::AppsOpenWindow(w) = c
            .call(api::Request::AppsOpenWindow(r))
            .await
            .map_err(crate::daemon::explain)?
        else {
            return Err("unexpected reply".into());
        };
        if w.restarted {
            println!(
                "started {app_id} again in its window @{} ({}): the package changed",
                w.window, w.instance
            );
        } else if w.existing {
            println!(
                "selected the window @{} of {app_id} ({}); `--new` opens another",
                w.window, w.instance
            );
        } else if let Some(old) = w.replaced {
            println!(
                "opened {app_id} in window @{} as instance {}, in place of window @{old}: the layout changed, so that window and its terminals were closed",
                w.window, w.instance
            );
        } else {
            println!(
                "opened {app_id} in window @{} as instance {}",
                w.window, w.instance
            );
        }
        Ok(())
    })
}

/// The layout installed window app `name` (whose package's `window.yaml`
/// is `package`) opens with: the user's `windows/<app id>.yaml` when it
/// validates, with the app's views when they are known.
fn layout_in_force(
    name: &str,
    package: &Path,
) -> Result<workspace_config::window_app::InForce, String> {
    let v = checked(&apps()?.join(name).join("app.toml"))?;
    ok_or_error(&v)?;
    let id = v["id"].as_str().unwrap_or(name);
    let views: Option<Vec<String>> = v["views"].as_array().map(|a| {
        a.iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    });
    workspace_config::window_app::in_force(
        workspace_config::config_dir().as_deref(),
        id,
        package,
        views.as_deref(),
    )
}

/// `dream app window show|edit|reset NAME`: the layout a window app opens
/// with, changed by hand in `windows/<app id>.yaml`. A change applies to
/// windows opened afterwards; an open window is tmux's.
pub fn window(args: &[String]) -> Result<(), String> {
    const WINDOW_USAGE: &str =
        "usage: dream app window show NAME [--json] | edit NAME | reset NAME";
    let (verb, name, json) = match args {
        [v, n] => (v.as_str(), n.as_str(), false),
        [v, n, j] if v == "show" && j == "--json" => (v.as_str(), n.as_str(), true),
        _ => return Err(WINDOW_USAGE.into()),
    };
    valid_name(name)?;
    let package = apps()?.join(name).join(workspace_config::window_app::FILE);
    if !package.is_file() {
        return Err(format!(
            "{name} is not an installed window app (its package has no window.yaml)"
        ));
    }
    let config = workspace_config::config_dir()
        .ok_or("cannot determine the configuration directory (HOME unset)")?;
    let v = checked(&apps()?.join(name).join("app.toml"))?;
    ok_or_error(&v)?;
    let id = v["id"].as_str().unwrap_or(name).to_owned();
    let user = workspace_config::window_app::user_path(&config, &id);
    match verb {
        "show" => {
            let layout = layout_in_force(name, &package)?;
            if json {
                println!(
                    "{}",
                    serde_json::json!({
                        "app_id": id,
                        "file": layout.file,
                        "source": if layout.user { "user" } else { "package" },
                        "refused": layout.refused,
                        "layout": layout.text,
                    })
                );
            } else {
                println!(
                    "# {} ({})",
                    layout.file.display(),
                    if layout.user {
                        "your layout"
                    } else {
                        "the package's layout"
                    }
                );
                if let Some(why) = &layout.refused {
                    println!("# not used: {}", why.replace('\n', "\n#   "));
                }
                print!("{}", layout.text);
            }
            Ok(())
        }
        "edit" => {
            if !user.exists() {
                let dir = user.parent().unwrap_or(&config);
                std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
                std::fs::copy(&package, &user).map_err(|e| format!("{}: {e}", user.display()))?;
                println!("copied the package's layout to {}", user.display());
            }
            let editor = std::env::var("VISUAL")
                .or_else(|_| std::env::var("EDITOR"))
                .unwrap_or_else(|_| "vi".to_owned());
            // The editor may carry arguments (`code -w`).
            let status = std::process::Command::new("/bin/sh")
                .arg("-c")
                .arg(format!("{editor} \"$1\""))
                .arg("sh")
                .arg(&user)
                .status()
                .map_err(|e| format!("{editor}: {e}"))?;
            if !status.success() {
                return Err(format!("{editor} ended with {status}"));
            }
            let layout = layout_in_force(name, &package)?;
            match layout.refused {
                Some(why) => Err(format!(
                    "{why}\nthe package's layout opens until this is fixed"
                )),
                None => {
                    println!(
                        "{}: windows of {id} opened from now on use it",
                        user.display()
                    );
                    Ok(())
                }
            }
        }
        "reset" => {
            match std::fs::remove_file(&user) {
                Ok(()) => println!(
                    "removed {}: {id} opens with the package's layout",
                    user.display()
                ),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    println!("{id} has no layout of yours: the package's is in force");
                }
                Err(e) => return Err(format!("{}: {e}", user.display())),
            }
            Ok(())
        }
        _ => Err(WINDOW_USAGE.into()),
    }
}

/// `dream app start NAME [--json]`: the installed package `NAME` as an app
/// instance, its logic run by the daemon with no pane.
pub fn start(d: &DaemonArgs, args: &[String]) -> Result<(), String> {
    let (name, json) = match args {
        [n] if !n.starts_with('-') => (n, false),
        [n, j] if j == "--json" => (n, true),
        _ => return Err(USAGE.into()),
    };
    let launch = launch_request(name)?;
    let mut argv = launch.argv.clone();
    argv.insert(1, "--instance".into());
    let r = api::StartApp {
        app_id: launch.app_id.clone(),
        grant: launch.grant.clone(),
        argv,
        cwd: None,
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(async {
        let c = crate::remote::session(d).await?;
        let api::Response::AppsStart(i) = c
            .call(api::Request::AppsStart(r))
            .await
            .map_err(crate::daemon::explain)?
        else {
            return Err("unexpected reply".into());
        };
        if json {
            println!(
                "{}",
                serde_json::to_string_pretty(&i).map_err(|e| e.to_string())?
            );
        } else {
            println!("started {} as instance {}", i.app_id, i.instance);
        }
        Ok(())
    })
}

/// `dream app ps [--json]`.
pub fn ps(d: &DaemonArgs, args: &[String]) -> Result<(), String> {
    let json = match args {
        [] => false,
        [j] if j == "--json" => true,
        _ => return Err(USAGE.into()),
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(async {
        let c = crate::remote::session(d).await?;
        let api::Response::AppsInstances(l) = c
            .call(api::Request::AppsInstances(api::Empty {}))
            .await
            .map_err(crate::daemon::explain)?
        else {
            return Err("unexpected reply".into());
        };
        if json {
            println!(
                "{}",
                serde_json::to_string_pretty(&l).map_err(|e| e.to_string())?
            );
            return Ok(());
        }
        if l.instances.is_empty() {
            println!("no app instances");
        }
        for i in &l.instances {
            let views = if i.views.is_empty() {
                "main".to_owned()
            } else {
                format!("main, {}", i.views.join(", "))
            };
            let pid = i.pid.map(|p| format!(", process {p}")).unwrap_or_default();
            let restarts = match i.restarts {
                0 => String::new(),
                n => format!(", started again {n}x"),
            };
            println!(
                "{}  {}  {}{pid}{restarts}  views: {views}",
                i.instance, i.app_id, i.state
            );
            if let Some(p) = &i.problem {
                println!("    last stop: {p}");
            }
        }
        Ok(())
    })
}

/// `dream app stop INSTANCE`.
pub fn stop(d: &DaemonArgs, args: &[String]) -> Result<(), String> {
    let [instance] = args else {
        return Err(USAGE.into());
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(async {
        let c = crate::remote::session(d).await?;
        c.call(api::Request::AppsStop(api::AppInstanceRef {
            instance: instance.clone(),
        }))
        .await
        .map_err(crate::daemon::explain)?;
        println!("stopped {instance}");
        Ok(())
    })
}

/// `dream app view INSTANCE [VIEW] [--beside %N] [--session $N]`.
pub fn view(d: &DaemonArgs, args: &[String]) -> Result<(), String> {
    let [instance, rest @ ..] = args else {
        return Err(USAGE.into());
    };
    let mut req = api::AppViewOpen {
        instance: instance.clone(),
        ..api::AppViewOpen::default()
    };
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        let mut value = || it.next().cloned().ok_or(format!("{a} needs a value"));
        match a.as_str() {
            "--beside" => {
                let v = value()?;
                req.beside = Some(
                    v.trim_start_matches('%')
                        .parse::<u32>()
                        .map_err(|_| format!("`{v}` is not a pane (%N)"))?,
                );
            }
            "--session" => {
                let v = value()?;
                req.session = Some(
                    v.trim_start_matches('$')
                        .parse::<u32>()
                        .map_err(|_| format!("`{v}` is not a session id"))?,
                );
            }
            v if !v.starts_with('-') && req.view.is_empty() => req.view = v.to_owned(),
            other => return Err(format!("unknown option {other}\n{USAGE}")),
        }
    }
    // Beside the pane this runs in, by default.
    if req.beside.is_none()
        && req.session.is_none()
        && let Ok(here) = std::env::var("TMUX_PANE")
    {
        req.beside = here.trim_start_matches('%').parse().ok();
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(async {
        let c = crate::remote::session(d).await?;
        let api::Response::AppsOpenView(o) = c
            .call(api::Request::AppsOpenView(req.clone()))
            .await
            .map_err(crate::daemon::explain)?
        else {
            return Err("unexpected reply".into());
        };
        let view = if req.view.is_empty() {
            "main"
        } else {
            &req.view
        };
        println!("{instance} {view} in pane %{}", o.pane);
        Ok(())
    })
}
