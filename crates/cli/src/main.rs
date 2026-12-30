//! `dream`: Dreamer's command-line interface.
//!
//! Implemented so far:
//!
//! ```text
//! dream config-dir                      print the configuration directory
//! dream themes                        built-in terminal color schemes, the configured one marked
//! dream workspace list                  list workspace files and whether they are valid
//! dream workspace check <name|path>     validate a workspace, show its plan and
//!                                       what it names that this machine lacks
//! dream workspace up <name|path> [-L socket] [--tmux PATH]
//!                                       create the workspace's tmux session
//! dream workspace save [SESSION]...     write the running sessions as workspace files
//! dream workspace restore [NAME]...     bring up saved workspaces whose sessions are gone
//! dream version                       client and daemon versions
//! dream status [--perf] [--json]        daemon process, socket, log, tmux endpoint
//!                                       (and performance diagnostics)
//! dream diagnostics on|off|reset [--json]
//!                                       turn performance diagnostics on or off, or zero them
//! dream ensure-running [-L socket | --tmux-socket-path P] [--tmux PATH]
//!                                       start dreamerd unless it is running
//! dream shutdown                        stop dreamerd (tmux keeps running)
//! dream restart [-L socket | ...]       stop dreamerd and start this version's (tmux keeps running)
//! dream ls [--json] [-L socket]         sessions, windows, and panes through dreamerd
//! dream act <action> ... [-L socket]    run a typed action (see `dream act`)
//! dream actions [ID] [--limit N] [--json]
//!                                       the action ledger
//! dream doctor                          diagnostics; never starts the daemon
//! dream read %PANE [--history N] [--json]
//!                                       a pane's text from the daemon's mirror
//! dream mirrors [--json]                mirror state, tier, and journal of every pane
//! dream tier %PANE hot|warm|cold        set a pane's observation tier
//! dream bridge --stdio [-L socket | --tmux-socket-path P] [--tmux PATH]
//!                                       the daemon's protocol over stdin/stdout (for SSH)
//! dream hosts connect|list|call|disconnect ...
//!                                       the local daemon's connections to other hosts
//! dream service install [--no-start] [tmux options] | status | uninstall [--no-stop]
//!                                       an optional per-user service for dreamerd
//! dream app run APP_ID [--method M]... -- PROGRAM ARGS
//!                                       start a program as a registered app with a narrow grant
//! dream --version
//! ```

mod agents;
mod app;
mod appdir;
mod appversions;
mod ask;
mod bridge;
mod build;
mod catalog;
mod collect;
mod daemon;
mod declare;
mod delegate;
mod env;
mod extprobe;
mod filters;
mod gitapps;
mod harness;
mod hosts;
mod installed;
mod jobrun;
mod keys;
mod mcp;
mod memory;
mod preview;
mod profile;
mod readiness;
mod registry;
mod remote;
mod service;
mod sessions;
mod strip;
mod templates;
mod typecheck;
mod update;
mod usage;
mod verify;
mod wasm;
mod webcomp;
mod workspace_apps;
mod workspace_preflight;
mod workspace_save;

use std::process::ExitCode;

use tmux_backend::workspace::{ApplyError, apply, apply_adopted, new_session_args};
use tmux_backend::{Connection, ConnectionConfig, Socket};
use workspace_config::{Plan, Start, config_dir, load, workspace_dir, workspace_path};

fn version_line() -> String {
    format!("{} {}", env!("CARGO_BIN_NAME"), env!("CARGO_PKG_VERSION"))
}

const USAGE: &str = "usage:
  dream config-dir
  dream themes
  dream config check | dream config schema [--json]
  dream env init|status|save|log|diff|restore|publish|push|pull|clone|take|approve ...
                                        (the configuration directory, versioned with git; see `dream env help`)
  dream skills [list | show NAME | install [--claude] [--codex] [--opencode] | status [--claude] [--codex] [--opencode]]   (agent skills for configuring Dreamer and building apps; status says whether the installed ones are this version's)
  dream workspace list
  dream workspace check <name|path>
  dream workspace up <name|path> [-L socket] [--tmux PATH]
  dream workspace save [SESSION]... [--no-commands] [--print] [--force] [-L socket] [--tmux PATH]
                                        (the running sessions, written as workspaces)
  dream workspace restore [NAME]... [-L socket] [--tmux PATH]   (saved workspaces whose sessions are not running)
  dream version
  dream update [--check | --version V]   (install the latest release over this one)
  dream keys [list] | use NAME | own | update [NAME] | status   (a well-known key scheme on Dreamer's tmux server, and back to your own: oh-my-tmux, sensible, pain-control, zellij)
  dream status [--perf] [--json]
  dream diagnostics on|off|reset [--json]
  dream ensure-running [-L socket | --tmux-socket-path PATH] [--tmux PATH]
  dream shutdown
  dream restart [-L socket | --tmux-socket-path PATH] [--tmux PATH]
  dream ls [--json] [-L socket | --tmux-socket-path PATH] [--tmux PATH]
  dream act <action> ... [-L socket | --tmux-socket-path PATH] [--tmux PATH]
  dream actions [ID] [--limit N] [--json]
  dream doctor
  dream read %PANE [--history N] [--json]
  dream mirrors [--json]
  dream tier %PANE hot|warm|cold
  dream bridge --stdio [-L socket | --tmux-socket-path PATH] [--tmux PATH]
  dream rpc [-L socket | --tmux-socket-path PATH] [--tmux PATH]
  dream extensions [--json] | dream extensions restart NAME
  dream mcp [--level observe|own|elsewhere] [--method M]... [--pane %N]... [--all-panes] [--web-inspect] [--hosts NAME[,NAME...]|all] [--describe [--json]]
  dream approvals [--json] | allow ID [--pane] | deny ID
  dream pin list [--json] | dream pin show|hide [NAME] [--window @N] [--pane %N] [--json]   (pinned panes: `pinned:` in dreamer.yaml)
  dream web open URL [--session $N|NAME | --pane %N] [--json]   (a web page in a new pane; drawn by the desktop)
  dream web ps [--json]   (every web pane's page, and what its process uses)
  dream web install [ARCHIVE | DIR | URL] | dream web status | dream web remove   (Dreamer Web: Chromium for web panes, installed apart from Dreamer)
  dream browser ADDRESS [--pane %N | --session $N|NAME] [--json] | dream browser clear   (the browser: a new pane, or another address in web pane %N)
  dream agents status [--json] | update [--version X.Y.Z] | rollback   (the pi Dreamer installs)
  dream agents open [--pane %N | --session $N|NAME] [--harness NAME] [--json]   (a harness in a new pane)
  dream agents check [HARNESS] [--json]   (whether each harness is found, logged in, and has Dreamer's tools)
  dream agents pi [ARGS...] | dream agents profile init|status|log|diff|revert|commit|check   (its profile)
  dream agents runs [--host NAME]... [--json] | dream agents hooks [--write FILE]
  dream agents providers [--json]
  dream agents sessions [--json] | create [--harness H] [--cwd DIR] | send ID TEXT [--wait] | events ID [--follow] | approve|deny ID APPROVAL | cancel|resume|close ID
  dream agents delegate --to claude|codex [--cwd DIR] [--timeout S] [--json] [--result FILE] -- PROMPT
  dream agents ask [--provider claude|codex] [--pane %N]... [--all-panes] [--no-tools] [--timeout S] -- PROMPT
  dream jobs [--json] | start [--cwd DIR] [--name NAME] -- PROGRAM [ARGS...] | cancel ID | artifacts ID
  dream scripts [--json] | check FILE | load NAME FILE [options] | reload NAME FILE | stop NAME
  dream collect create -f FILE | create NAME ... | create --preset NAME ... | list | query NAME ... | stop NAME [--delete] | save NAME
  dream filters [list] [--json] | save NAME | remove NAME
  dream memory recall|remember|list|get|update|forget ... (see `dream memory`)
  dream hosts connect|list|verify|install|upgrade|reconnect|call|disconnect ... (see `dream hosts`)
  dream usage [--host NAME] [--json]      CPU, memory, load, and uptime of this machine, or of a connected host
  dream service install [--no-start] [-L socket | --tmux-socket-path PATH] [--tmux PATH]
  dream service status
  dream service uninstall [--no-stop]
  dream app new|check|preview|test|pack|install|update|rollback|list|launch|types ... (see `dream app`)
  dream app run APP_ID [--method M]... [--all-panes | --pane %N...] [--session $N] [--ttl-ms N] [--name NAME] -- PROGRAM [ARGS...]
  dream --version";

/// End quietly when whoever read the output has gone (`dream ... |
/// head`): `println!` panics on a closed pipe, and a command-line tool
/// should stop there, as one stopped by SIGPIPE does (status 141).
fn end_quietly_on_a_closed_pipe() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let said = info
            .payload()
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| info.payload().downcast_ref::<&str>().copied())
            .unwrap_or_default();
        if said.starts_with("failed printing to std") && said.contains("os error 32") {
            std::process::exit(141);
        }
        usual(info);
    }));
}

fn main() -> ExitCode {
    end_quietly_on_a_closed_pipe();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["--version" | "-V"] => {
            println!("{}", version_line());
            Ok(())
        }
        ["update", rest @ ..] => update::run(rest),
        ["keys", rest @ ..] => keys::run(rest),
        ["config-dir"] => config_dir()
            .map(|d| println!("{}", d.display()))
            .ok_or_else(|| "cannot determine the configuration directory (HOME unset)".into()),
        ["workspace", "list"] => list(),
        ["themes"] => themes(),
        ["config", "check"] => config_check(),
        ["env", rest @ ..] => env::run(&to_owned(rest)),
        ["skills"] | ["skills", "list"] => skills_list(),
        ["skills", "show", name] => skills_show(name),
        ["skills", "install", rest @ ..] => skills_install(rest, true),
        ["skills", "status", rest @ ..] => skills_install(rest, false),
        ["config", "schema"] => config_schema(false),
        ["config", "schema", "--json"] => config_schema(true),
        ["workspace", "check", target] => check(target),
        ["workspace", "up", target, rest @ ..] => up(target, rest),
        ["workspace", "save", rest @ ..] => workspace_save::save(rest),
        ["workspace", "restore", rest @ ..] => workspace_save::restore(rest),
        ["version"] => daemon::version(),
        ["status"] => daemon::status(false, false),
        ["status", "--json"] => daemon::status(true, false),
        ["status", "--perf"] => daemon::status(false, true),
        ["status", "--perf", "--json"] | ["status", "--json", "--perf"] => {
            daemon::status(true, true)
        }
        ["diagnostics", what @ ("on" | "off" | "reset")] => daemon::diagnostics(what, false),
        ["diagnostics", what @ ("on" | "off" | "reset"), "--json"] => {
            daemon::diagnostics(what, true)
        }
        ["shutdown"] => daemon::shutdown(),
        ["restart", rest @ ..] => daemon::split_daemon_args(rest).and_then(|(d, extra)| {
            if extra.is_empty() {
                daemon::restart(&d)
            } else {
                Err(format!("unexpected arguments {extra:?}\n{USAGE}"))
            }
        }),
        ["ls", rest @ ..] => {
            daemon::split_daemon_args(rest).and_then(|(d, extra)| match extra.as_slice() {
                [] => remote::ls(&d, false),
                [j] if j == "--json" => remote::ls(&d, true),
                _ => Err(format!("unexpected arguments {extra:?}\n{USAGE}")),
            })
        }
        ["act", rest @ ..] => {
            match daemon::split_daemon_args(rest).and_then(|(d, extra)| remote::act(&d, &extra)) {
                Ok(code) => return ExitCode::from(code),
                Err(e) => Err(e),
            }
        }
        ["actions", rest @ ..] => {
            remote::actions(&rest.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>())
        }
        ["doctor"] => remote::doctor(),
        ["read", rest @ ..] => {
            daemon::split_daemon_args(rest).and_then(|(d, extra)| remote::read(&d, &extra))
        }
        ["tier", rest @ ..] => {
            daemon::split_daemon_args(rest).and_then(|(d, extra)| remote::tier(&d, &extra))
        }
        ["mirrors", rest @ ..] => {
            daemon::split_daemon_args(rest).and_then(|(d, extra)| match extra.as_slice() {
                [] => remote::mirrors(&d, false),
                [j] if j == "--json" => remote::mirrors(&d, true),
                _ => Err(format!("unexpected arguments {extra:?}\n{USAGE}")),
            })
        }
        ["app", "new", rest @ ..] => templates::new(&to_owned(rest)),
        ["app", "build", rest @ ..] => wasm::build(&to_owned(rest)),
        ["app", "check", rest @ ..] => build::check(&to_owned(rest)),
        ["app", "test", rest @ ..] => build::test(&to_owned(rest)),
        ["app", "preview", rest @ ..] => {
            daemon::split_daemon_args(rest).and_then(|(d, extra)| preview::run(&d, &extra))
        }
        ["app", "pack", rest @ ..] => build::pack(&to_owned(rest)),
        ["app", "install", rest @ ..] => build::install(&to_owned(rest)),
        ["app", "update", rest @ ..] => gitapps::update(&to_owned(rest)),
        ["registry", rest @ ..] => registry::run(&to_owned(rest)),
        ["app", "verify", rest @ ..] => {
            return match verify::run(&to_owned(rest)) {
                Ok(code) => code,
                Err(e) => {
                    eprintln!("dream: {e}");
                    ExitCode::FAILURE
                }
            };
        }
        ["app", "search", rest @ ..] => catalog::search(&to_owned(rest)),
        ["app", "repo", rest @ ..] => catalog::repo(&to_owned(rest)),
        ["app", "rollback", rest @ ..] => appversions::rollback(&to_owned(rest)),
        ["app", "versions", rest @ ..] => appversions::versions(&to_owned(rest)),
        ["app", "info", rest @ ..] => appversions::info(&to_owned(rest)),
        ["app", "remove", rest @ ..] => appversions::remove(&to_owned(rest)),
        ["app", "prune", rest @ ..] => appversions::prune(&to_owned(rest)),
        ["app", "publish", rest @ ..] => appversions::publish(&to_owned(rest)),
        ["app", "list"] => build::list(),
        ["app", "window", rest @ ..] => build::window(&to_owned(rest)),
        ["app", "sync", rest @ ..] => installed::sync(&to_owned(rest)),
        ["app", "types", rest @ ..] => build::types(&to_owned(rest)),
        ["usage", rest @ ..] => {
            daemon::split_daemon_args(rest).and_then(|(d, extra)| usage::run(&d, &extra))
        }
        ["app", "launch", rest @ ..] => {
            daemon::split_daemon_args(rest).and_then(|(d, extra)| build::launch(&d, &extra))
        }
        ["app", "start", rest @ ..] => {
            daemon::split_daemon_args(rest).and_then(|(d, extra)| build::start(&d, &extra))
        }
        ["app", "ps", rest @ ..] => {
            daemon::split_daemon_args(rest).and_then(|(d, extra)| build::ps(&d, &extra))
        }
        ["app", "view", rest @ ..] => {
            daemon::split_daemon_args(rest).and_then(|(d, extra)| build::view(&d, &extra))
        }
        ["app", "stop", rest @ ..] => {
            daemon::split_daemon_args(rest).and_then(|(d, extra)| build::stop(&d, &extra))
        }
        ["app"] => Err(build::USAGE.into()),
        ["app", "run", rest @ ..] => {
            daemon::split_daemon_args(rest).and_then(|(d, extra)| app::run(&d, &extra))
        }
        ["web", "install"] => webcomp::install(None),
        ["web", "install", from] => webcomp::install(Some(from)),
        ["web", "status"] => webcomp::status(),
        ["web", "remove"] => webcomp::remove(),
        ["web", "install" | "status" | "remove", ..] => Err(webcomp::USAGE.into()),
        ["web", rest @ ..] => {
            daemon::split_daemon_args(rest).and_then(|(d, extra)| remote::web(&d, &extra))
        }
        ["browser", rest @ ..] => {
            daemon::split_daemon_args(rest).and_then(|(d, extra)| remote::browser(&d, &extra))
        }
        ["pin", rest @ ..] => {
            daemon::split_daemon_args(rest).and_then(|(d, extra)| remote::pin(&d, &extra))
        }
        ["approvals", rest @ ..] => {
            daemon::split_daemon_args(rest).and_then(|(d, extra)| remote::approvals(&d, &extra))
        }
        ["jobs", rest @ ..] => {
            daemon::split_daemon_args(rest).and_then(|(d, extra)| remote::jobs(&d, &extra))
        }
        ["memory", rest @ ..] => {
            daemon::split_daemon_args(rest).and_then(|(d, extra)| memory::run(&d, &extra))
        }
        ["collect", rest @ ..] => {
            daemon::split_daemon_args(rest).and_then(|(d, extra)| collect::run(&d, &extra))
        }
        ["filters", rest @ ..] => {
            daemon::split_daemon_args(rest).and_then(|(d, extra)| filters::run(&d, &extra))
        }
        ["scripts", rest @ ..] => {
            daemon::split_daemon_args(rest).and_then(|(d, extra)| remote::scripts(&d, &extra))
        }
        ["extensions", rest @ ..] => {
            daemon::split_daemon_args(rest).and_then(|(d, extra)| remote::extensions(&d, &extra))
        }
        ["mcp", rest @ ..] => {
            daemon::split_daemon_args(rest).and_then(|(d, extra)| mcp::run(&d, &extra))
        }
        ["hook", rest @ ..] => {
            return agents::hook(&rest.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>());
        }
        ["agents", rest @ ..] => {
            daemon::split_daemon_args(rest).and_then(|(d, extra)| agents::run(&d, &extra))
        }
        ["job-run", rest @ ..] => {
            return match jobrun::run(&rest.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>()) {
                Ok(code) => code,
                Err(e) => {
                    eprintln!("dream: {e}");
                    ExitCode::FAILURE
                }
            };
        }
        ["extension-probe", rest @ ..] => {
            extprobe::run(&rest.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>())
        }
        ["app", "probe", rest @ ..] => {
            app::probe(&rest.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>())
        }
        ["hosts", rest @ ..] => {
            daemon::split_daemon_args(rest).and_then(|(d, extra)| hosts::run(&d, &extra))
        }
        ["service", "install", rest @ ..] => {
            daemon::split_daemon_args(rest).and_then(|(d, extra)| match extra.as_slice() {
                [] => service::install(&d.start, true),
                [n] if n == "--no-start" => service::install(&d.start, false),
                _ => Err(format!("unexpected arguments {extra:?}\n{USAGE}")),
            })
        }
        ["service", "status"] => service::status(),
        ["service", "uninstall"] => service::uninstall(true),
        ["service", "uninstall", "--no-stop"] => service::uninstall(false),
        ["rpc", rest @ ..] => daemon::split_daemon_args(rest).and_then(|(d, extra)| {
            if extra.is_empty() {
                bridge::rpc(&d)
            } else {
                Err(format!("unexpected arguments {extra:?}\n{USAGE}"))
            }
        }),
        ["bridge", rest @ ..] => daemon::split_daemon_args(rest).and_then(|(d, extra)| {
            if extra == ["--stdio"] {
                bridge::stdio(&d)
            } else {
                Err(format!("dream bridge needs --stdio\n{USAGE}"))
            }
        }),
        ["ensure-running", rest @ ..] => daemon::split_daemon_args(rest).and_then(|(d, extra)| {
            if extra.is_empty() {
                daemon::ensure(&d)
            } else {
                Err(format!("unexpected arguments {extra:?}\n{USAGE}"))
            }
        }),
        _ => Err(USAGE.to_owned()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("dream: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Every built-in color scheme with a swatch of its colors, the configured
/// one marked. Swatches use 24-bit color only on a terminal.
/// Agent skills that ship with Dreamer: instructions an agent (Claude
/// Code, Codex, opencode) reads to help with Dreamer, so people need not
/// edit its files by hand. The same files are part of Dreamer's pi profile.
fn skills() -> Vec<(&'static str, &'static str)> {
    providers::pi_profile::shared_skills()
}

fn skill_description(text: &str) -> &str {
    text.lines()
        .find_map(|l| l.strip_prefix("description: "))
        .map(|d| d.trim_matches('"'))
        .unwrap_or_default()
}

fn skills_list() -> Result<(), String> {
    for (name, text) in skills() {
        println!("{name}\n    {}", skill_description(text));
    }
    println!(
        "\nInstall for your agents with `dream skills install` (Claude Code, Codex, and opencode)."
    );
    Ok(())
}

fn skills_show(name: &str) -> Result<(), String> {
    let (_, text) = skills()
        .into_iter()
        .find(|(n, _)| *n == name)
        .ok_or_else(|| format!("no skill `{name}`; see `dream skills`"))?;
    print!("{text}");
    Ok(())
}

/// `dream skills install [--claude] [--codex] [--opencode]`: write the
/// skills where the agents look for them (`~/.claude/skills/NAME/SKILL.md`,
/// `~/.codex/skills/NAME/SKILL.md`, and opencode's
/// `$XDG_CONFIG_HOME/opencode/skills/NAME/SKILL.md`, by default under
/// `~/.config`). All three by default. Only what Dreamer ships is written,
/// each skill in its own directory, and each line says whether the skill
/// was new (`installed`), differed (`updated`), or was this version's
/// already (`up to date`, left alone).
///
/// `dream skills status` (`write` false) takes the same options and
/// writes nothing: it says the same of each skill, and fails when one
/// that is installed is not this version's.
fn skills_install(args: &[&str], write: bool) -> Result<(), String> {
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .ok_or("HOME is not set")?;
    // XDG requires an absolute path; a relative one is ignored.
    let opencode = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".config"))
        .join("opencode/skills");
    let mut targets = Vec::new();
    for a in args {
        match *a {
            "--claude" => targets.push(home.join(".claude/skills")),
            "--codex" => targets.push(home.join(".codex/skills")),
            "--opencode" => targets.push(opencode.clone()),
            other => {
                return Err(format!(
                    "unknown option `{other}`; use --claude, --codex, --opencode, or none for all three"
                ));
            }
        }
    }
    if targets.is_empty() {
        targets = vec![
            home.join(".claude/skills"),
            home.join(".codex/skills"),
            opencode,
        ];
    }
    let mut stale = 0;
    for dir in targets {
        for (name, text) in skills() {
            let d = dir.join(name);
            let f = d.join("SKILL.md");
            let had = std::fs::read(&f).ok();
            let same = had.as_deref() == Some(text.as_bytes());
            if !write {
                let state = match (&had, same) {
                    (None, _) => "not installed",
                    (Some(_), true) => "up to date",
                    (Some(_), false) => {
                        stale += 1;
                        "out of date"
                    }
                };
                println!("{state} {}", f.display());
                continue;
            }
            if same {
                println!("up to date {}", f.display());
                continue;
            }
            std::fs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
            std::fs::write(&f, text).map_err(|e| format!("{}: {e}", f.display()))?;
            let did = if had.is_some() {
                "updated"
            } else {
                "installed"
            };
            println!("{did} {}", f.display());
        }
    }
    if stale > 0 {
        return Err(format!(
            "{stale} installed skill(s) are not the ones Dreamer {} ships; `dream skills install` brings them up to date",
            env!("CARGO_PKG_VERSION")
        ));
    }
    Ok(())
}

/// `dream config check`: every configuration file, checked with the
/// parsers the programs use. Exit status 1 if any has a problem.
fn config_check() -> Result<(), String> {
    let dir = config_dir().ok_or("cannot determine the configuration directory (HOME unset)")?;
    let results = workspace_config::check::check_with(
        &dir,
        &workspace_config::startup::Checks {
            script: &script_runtime::check,
            definition: &declare::defined,
        },
    );
    let mut bad = 0;
    for c in &results {
        match (&c.problem, c.exists) {
            (Some(p), _) => {
                bad += 1;
                println!("✗ {}\n  {p}", c.file.display());
            }
            (None, true) => println!("✓ {}", c.file.display()),
            (None, false) => println!("· {} (absent: defaults)", c.file.display()),
        }
        for n in &c.notes {
            println!("  note: {n}");
        }
    }
    let mut pins = 0;
    if let Ok(s) = workspace_config::load_settings() {
        // Pinned apps: installed pane apps that pass their check.
        for pin in &s.pinned {
            let workspace_config::pins::PinWhat::App { app, .. } = &pin.what else {
                continue;
            };
            match pinned_app_problem(app) {
                Some(why) => {
                    pins += 1;
                    println!("✗ pinned `{}` (app {app})\n  {why}", pin.name);
                }
                None => println!("✓ pinned `{}` (app {app})", pin.name),
            }
        }
        harness::print_check(&s.agents);
    }
    // A pin whose app cannot run is a problem of the app, not of the
    // file: the settings were applied, and the pin shows nothing.
    let files = (bad > 0).then(|| {
        format!(
            "{bad} file(s) with problems; Dreamer keeps the settings in force until they are fixed"
        )
    });
    let apps = (pins > 0).then(|| {
        format!(
            "{pins} pinned app(s) cannot run; the settings are in force, and each of those pins shows nothing until its app can"
        )
    });
    match (files, apps) {
        (None, None) => Ok(()),
        (Some(a), Some(b)) => Err(format!("{a}\n{b}")),
        (a, b) => Err(a.or(b).unwrap_or_default()),
    }
}

/// Why installed app `app` cannot be pinned, if it cannot.
fn pinned_app_problem(app: &str) -> Option<String> {
    let Some(dir) = workspace_config::builtin::app_folder(app) else {
        return Some(format!(
            "app `{app}` is not installed (see `dream app list`)"
        ));
    };
    if dir.join(workspace_config::window_app::FILE).is_file() {
        return Some(format!("`{app}` is a window app; it cannot be pinned"));
    }
    build::checked(&dir.join("app.toml"))
        .and_then(|v| build::ok_or_error(&v))
        .err()
}

/// `dream config schema [--json]`: every key of dreamer.yaml with its kind,
/// default, meaning, an example, and whether it applies live.
fn config_schema(json: bool) -> Result<(), String> {
    let keys = workspace_config::check::SCHEMA;
    if json {
        let v: Vec<serde_json::Value> = keys
            .iter()
            .map(|k| {
                serde_json::json!({
                    "path": k.path, "kind": k.kind, "default": k.default,
                    "doc": k.doc, "example": k.example, "live": k.live,
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    for k in keys {
        println!("{}  ({})", k.path, k.kind);
        println!("    {}", k.doc);
        println!(
            "    default: {}   example: {}{}",
            k.default,
            k.example,
            if k.live {
                "   applies live"
            } else {
                "   applies to what starts next"
            }
        );
    }
    println!(
        "\nThe file: {}. Theme files: {}/themes. Check with `dream config check`.",
        workspace_config::settings_path()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "dreamer.yaml".into()),
        config_dir()
            .map(|d| d.display().to_string())
            .unwrap_or_else(|| "<config dir>".into())
    );
    Ok(())
}

fn themes() -> Result<(), String> {
    use std::io::IsTerminal as _;
    let configured = workspace_config::load_settings()
        .map(|s| s.scheme().name)
        .unwrap_or(terminal_core::schemes::default().name);
    let color = std::io::stdout().is_terminal();
    let dir = workspace_config::themes::themes_dir();
    let (listed, problems) = workspace_config::themes::all(dir.as_deref());
    for l in &listed {
        let s = l.scheme;
        let mark = if s.name == configured { "*" } else { " " };
        let kind = match s.appearance {
            terminal_core::schemes::Appearance::Dark => "dark ",
            terminal_core::schemes::Appearance::Light => "light",
        };
        let swatch = if color {
            let bg = s.background;
            let mut out = format!("\x1b[48;2;{};{};{}m ", bg.r, bg.g, bg.b);
            for c in &s.ansi[..8] {
                out.push_str(&format!("\x1b[38;2;{};{};{}m●", c.r, c.g, c.b));
            }
            let fg = s.foreground;
            out.push_str(&format!("\x1b[38;2;{};{};{}m Aa \x1b[0m", fg.r, fg.g, fg.b));
            out
        } else {
            String::new()
        };
        let mine = if l.file.is_some() { "  (yours)" } else { "" };
        println!("{mark} {:<22} {kind} {swatch} {}{mine}", s.name, s.title);
    }
    for p in &problems {
        eprintln!("dream: theme {p}");
    }
    println!(
        "\nSet one with `terminal: {{theme: NAME}}` in {}; it applies at once, to every open window.\n\
         Add your own: an alacritty-theme .toml or a Ghostty theme file in {}.",
        workspace_config::settings_path()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "dreamer.yaml".into()),
        dir.map(|d| d.display().to_string())
            .unwrap_or_else(|| "<config dir>/themes".into())
    );
    Ok(())
}

fn resolve(target: &str) -> Result<std::path::PathBuf, String> {
    workspace_path(target).ok_or_else(|| {
        format!(
            "no workspace `{target}` (looked for a file, then {}/{target}.yaml)",
            workspace_dir().map_or_else(|| "<config dir>".into(), |d| d.display().to_string())
        )
    })
}

fn load_plan(target: &str) -> Result<Plan, String> {
    let path = resolve(target)?;
    load(&path).map_err(|errors| {
        errors
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    })
}

fn list() -> Result<(), String> {
    let dir = workspace_dir().ok_or("cannot determine the configuration directory")?;
    let Ok(entries) = std::fs::read_dir(&dir) else {
        println!("no workspaces yet; create {}/<name>.yaml", dir.display());
        return Ok(());
    };
    let mut paths: Vec<_> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "yaml" || x == "yml"))
        .collect();
    paths.sort();
    for path in paths {
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        match load(&path) {
            Ok(plan) => println!(
                "{name:<20} {} window(s), {} pane(s)",
                plan.windows.len(),
                plan.windows.iter().map(|w| w.panes.len()).sum::<usize>()
            ),
            Err(errors) => println!("{name:<20} invalid ({} error(s))", errors.len()),
        }
    }
    Ok(())
}

/// `dream workspace check`: the plan, then what it needs that this machine
/// lacks and what could not be told (see [`workspace_preflight`]). Nothing
/// is run or created. It fails when the file is invalid or an app cannot
/// be opened, as `up` would.
fn check(target: &str) -> Result<(), String> {
    let plan = load_plan(target)?;
    let apps = workspace_apps::survey(&plan, &resolve(target)?)?;
    println!("session {}  (root {})", plan.session, plan.root.display());
    for (i, w) in plan.windows.iter().enumerate() {
        let focus = if plan.focus_window == Some(i) {
            " *"
        } else {
            ""
        };
        println!(
            "  window {}{focus}",
            w.name.as_deref().unwrap_or("(unnamed)")
        );
        if let Some(line) = apps.window_line(i) {
            println!("    {line}");
            continue;
        }
        if let Some(name) = &w.app {
            println!("    window app {name} (cannot be opened here)");
            continue;
        }
        for r in &w.declared {
            let p = &w.panes[r.0];
            let what = match &p.start {
                Start::Shell => "shell".to_owned(),
                Start::Exec(argv) => format!("exec {argv:?}"),
                Start::ShellCommand(c) => format!("sh -c {c:?}"),
                Start::Run(c) => format!("run {c:?}"),
            };
            let what = match (apps.pane_line(i, *r), w.apps.get(r)) {
                (Some(line), _) => line,
                (None, Some(name)) => format!("app {name} (cannot be opened here)"),
                (None, None) => what,
            };
            println!(
                "    pane {:<14} {what}{}",
                p.title.as_deref().unwrap_or("-"),
                if p.keep { " (keep)" } else { "" }
            );
        }
    }
    let report = workspace_preflight::survey(
        &plan,
        &workspace_preflight::Machine::local(),
        &apps.problems,
    );
    print!("{}", report.text());
    if apps.problems.is_empty() {
        Ok(())
    } else {
        Err(apps.problems.join("\n"))
    }
}

fn up(target: &str, rest: &[&str]) -> Result<(), String> {
    let plan = load_plan(target)?;
    // Apps are checked before anything is created, and what else the
    // workspace names that this machine lacks is said first.
    let apps = workspace_apps::survey(&plan, &resolve(target)?)?;
    let report = workspace_preflight::survey(
        &plan,
        &workspace_preflight::Machine::local(),
        &apps.problems,
    );
    if let Some(warning) = report.warning(&plan.session) {
        eprint!("dream: {warning}");
    }
    if !apps.problems.is_empty() {
        return Err(apps.problems.join("\n"));
    }
    let mut socket = None;
    let mut tmux = std::env::var_os("DREAMER_TMUX")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "tmux".into());
    let mut it = rest.iter();
    while let Some(arg) = it.next() {
        match *arg {
            "-L" => {
                socket = Some(Socket::Name(
                    it.next().ok_or("-L needs a name")?.to_string(),
                ))
            }
            "--tmux" => tmux = it.next().ok_or("--tmux needs a path")?.into(),
            other => return Err(format!("unknown option `{other}`\n{USAGE}")),
        }
    }
    // The server the daemon drives: `-L`, else `tmux:` in dreamer.yaml,
    // else Dreamer's own.
    let settings = match socket {
        Some(_) => workspace_config::TmuxSettings::default(),
        None => workspace_config::load_settings()
            .map(|s| s.tmux)
            .unwrap_or_default(),
    };
    // The daemon launches the apps, on the server it drives: the one `-L`
    // names, or the one it would choose.
    let daemon_args = crate::daemon::DaemonArgs {
        start: match &socket {
            Some(Socket::Name(n)) => vec![
                "--tmux-socket".to_owned(),
                n.clone(),
                "--tmux".to_owned(),
                tmux.display().to_string(),
            ],
            _ => Vec::new(),
        },
    };
    let server = tmux_backend::choose(socket, &settings);
    if let Some(why) = tmux_backend::choice::forbidden(&server.socket) {
        return Err(why.into());
    }
    let socket = server.socket.clone();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    runtime.block_on(async {
        // Reached before the session exists, so a daemon that cannot run
        // the apps stops `up` before anything is created.
        let daemon = if apps.is_empty() {
            None
        } else {
            Some(crate::remote::session(&daemon_args).await?)
        };
        let existing = first_session(&tmux, &socket);
        let applied = match existing {
            Some(session) => {
                let config = ConnectionConfig::new(&tmux, socket.clone(), session);
                let (conn, _events) = Connection::spawn(config).await.map_err(|e| e.to_string())?;
                apply(&conn, &plan).await
            }
            None => {
                let mut config = ConnectionConfig::new(&tmux, socket.clone(), &plan.session);
                // Starting Dreamer's own server: it reads `tmux.config`.
                server.prepare()?;
                config.config_file = server.config_file.clone();
                config.new_session_args = Some(new_session_args(&plan));
                let (conn, _events) = Connection::spawn(config).await.map_err(|e| e.to_string())?;
                apply_adopted(&conn, &plan).await
            }
        };
        match applied {
            Ok(done) => {
                if let Some(c) = &daemon {
                    apps.launch(c, &plan, &done).await?;
                }
                let panes: usize = done.windows.iter().map(|(_, p)| p.len()).sum();
                println!(
                    "created session `{}`: {} window(s), {panes} pane(s)",
                    plan.session,
                    done.windows.len()
                );
                let socket_arg = match &socket {
                    Socket::Default => String::new(),
                    Socket::Name(n) => format!(" -L {n}"),
                    Socket::Path(p) => format!(" -S {}", p.display()),
                };
                println!(
                    "attach with: tmux{socket_arg} attach -t '={}'",
                    plan.session
                );
                Ok(())
            }
            Err(ApplyError::SessionExists(name)) => Err(format!(
                "session `{name}` already exists; attach to it or rename the workspace"
            )),
            Err(e) => Err(e.to_string()),
        }
    })
}

/// The name of any session on the server, or `None` if no server runs.
fn first_session(tmux: &std::path::Path, socket: &Socket) -> Option<String> {
    let mut cmd = std::process::Command::new(tmux);
    match socket {
        Socket::Default => {}
        Socket::Name(n) => {
            cmd.args(["-L", n]);
        }
        Socket::Path(p) => {
            cmd.arg("-S").arg(p);
        }
    }
    let out = cmd
        .args(["list-sessions", "-F", "#{session_name}"])
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()
        .map(|s| format!("={s}"))
}

fn to_owned(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| (*s).to_owned()).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_line_names_the_binary() {
        assert!(super::version_line().starts_with("dream "));
    }

    /// `dream` and `dream web` list the same `dream web` commands.
    #[test]
    fn both_usages_list_every_dream_web_command() {
        for verb in ["open", "ps", "install", "status", "remove"] {
            let command = format!("dream web {verb}");
            assert!(super::USAGE.contains(&command), "{command}");
            assert!(crate::webcomp::USAGE.contains(&command), "{command}");
        }
    }
}
