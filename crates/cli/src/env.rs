//! `dream env`: the configuration directory, versioned with git (see
//! docs/environment.md).

use std::path::{Path, PathBuf};

use environment::arrival;
use environment::{
    Change, Environment, Finding, InitOptions, Private, Problem, Published, Restored, Saved, Status,
};

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Save what a command of Dreamer's just changed (`env.autosave`). Never
/// fails the command: a problem is reported and the command carries on.
pub(crate) fn autosave(paths: &[&str], message: &str) {
    let Some(dir) = workspace_config::config_dir() else {
        return;
    };
    match Environment::new(&dir).autosave(paths, message) {
        Ok(Some(save)) => {
            known_here(&dir);
            crate::build::say(format!(
                "environment saved: {} {}",
                save.short, save.message
            ));
        }
        Ok(None) => {}
        Err(e) => eprintln!("dream: the environment was not saved: {e}"),
    }
}

const USAGE: &str = "\
dream env init [--name NAME] [--nested]   make the configuration directory an environment (or adopt its repository)
dream env status [--json]                 what changed since the last save, and whether it validates
dream env save [-m TEXT] [--force]        check everything, then save what changed
dream env log [-n N] [--json]             saves, newest first
dream env diff [REV] [--patch] [--json]   what changed since the last save (or REV)
dream env restore REV [--dry-run] [--json] bring the files back to save REV (saving what is there first)
dream env check [--publish] [--json]      whether everything validates; with --publish, also what must not leave this machine
dream env publish URL [--replace] [--allow PATH]...
                                          set the remote, check what would leave this machine, and send the saves
dream env push [--allow PATH]...          check, then send the saves the remote lacks
dream env pull [--dry-run] [--json]       take the remote's saves (saving what is there first)
dream env clone URL [--replace] [--json]  on a machine with no environment: take one from a repository
dream env take URL[#REF] [PATH...] [--replace] [--yes]
                                          copy themes or workspaces out of another repository into yours;
                                          with no PATH, list what it offers
dream env approve [NAME...] [--all] [--yes] [--json]
                                          what arrived with a restore or a pull and waits to run; approve it
dream env revoke NAME                     take an approval back: it is held again, and stopped";

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    let dir = workspace_config::config_dir()
        .ok_or("cannot determine the configuration directory (HOME unset)")?;
    let env = Environment::new(&dir);
    let (verb, rest) = args
        .split_first()
        .map_or(("status", &[][..]), |(v, r)| (v.as_str(), r));
    match verb {
        "init" => init(&env, rest),
        "status" => status(&env, rest),
        "save" => save(&env, rest),
        "log" => log(&env, rest),
        "diff" => diff(&env, rest),
        "restore" => restore(&env, rest),
        "check" => check(&env, rest),
        "publish" => publish(&env, rest),
        "push" => push(&env, rest),
        "pull" => pull(&env, rest),
        "clone" => clone(&env, rest),
        "take" => take(&env, rest),
        "approve" => approve(&env, rest),
        "revoke" => revoke(&env, rest),
        "help" | "--help" | "-h" => {
            println!("{USAGE}");
            Ok(())
        }
        other => Err(format!("unknown `dream env {other}`\n{USAGE}")),
    }
}

/// Flags of one command: `--name value` pairs and bare switches; the
/// rest are positional. Unknown flags are errors.
struct Flags {
    values: Vec<(String, String)>,
    switches: Vec<String>,
    positional: Vec<String>,
}

fn flags(args: &[String], with_value: &[&str], switches: &[&str]) -> Result<Flags, String> {
    let mut f = Flags {
        values: Vec::new(),
        switches: Vec::new(),
        positional: Vec::new(),
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if with_value.contains(&a.as_str()) {
            let v = it.next().ok_or_else(|| format!("{a} needs a value"))?;
            f.values.push((a.clone(), v.clone()));
        } else if switches.contains(&a.as_str()) {
            f.switches.push(a.clone());
        } else if a.starts_with('-') && a.len() > 1 {
            return Err(format!("unknown option {a}\n{USAGE}"));
        } else {
            f.positional.push(a.clone());
        }
    }
    Ok(f)
}

impl Flags {
    fn value(&self, name: &str) -> Option<&str> {
        self.values
            .iter()
            .rev()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    fn all(&self, name: &str) -> Vec<&str> {
        self.values
            .iter()
            .filter(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
            .collect()
    }

    fn on(&self, name: &str) -> bool {
        self.switches.iter().any(|s| s == name)
    }

    fn none_positional(&self) -> Result<(), String> {
        match self.positional.first() {
            Some(p) => Err(format!("unexpected argument {p:?}\n{USAGE}")),
            None => Ok(()),
        }
    }
}

fn json(v: &impl serde::Serialize) -> Result<(), String> {
    println!(
        "{}",
        serde_json::to_string_pretty(v).map_err(|e| e.to_string())?
    );
    Ok(())
}

fn init(env: &Environment, args: &[String]) -> Result<(), String> {
    let f = flags(args, &["--name"], &["--nested"])?;
    f.none_positional()?;
    let done = env.init(
        &InitOptions {
            name: f.value("--name").map(str::to_owned),
            nested: f.on("--nested"),
        },
        VERSION,
    )?;
    let dir = env.dir().display();
    match (&done.saved, done.adopted) {
        (None, _) => println!("{dir} is already an environment; nothing changed"),
        (Some(s), false) => println!(
            "{dir} is now an environment: saved as {} ({})",
            s.short, s.message
        ),
        (Some(s), true) => println!(
            "{dir}: adopted its git repository, history unchanged; saved {} ({})",
            s.short, s.message
        ),
    }
    if !done.ignored.is_empty() {
        println!("never versioned: {}", done.ignored.join(" "));
    }
    let problems = problems(env.dir());
    if !problems.is_empty() {
        println!("does not validate yet (saves will refuse until it does):");
        print_problems(&problems);
    }
    Ok(())
}

fn status(env: &Environment, args: &[String]) -> Result<(), String> {
    let f = flags(args, &[], &["--json"])?;
    f.none_positional()?;
    let s = env.status()?;
    let problems = problems(env.dir());
    // Installed apps are not versioned; their packages are.
    let differing = crate::installed::differing(env.dir());
    let held = arrival::waiting(env.dir(), &platform::state_dir());
    let needs = overlay_needs(env.dir());
    if f.on("--json") {
        #[derive(serde::Serialize)]
        struct Out<'a> {
            #[serde(flatten)]
            status: &'a Status,
            valid: bool,
            problems: &'a [Problem],
            apps_differing: &'a [String],
            held: &'a [arrival::Item],
            needs: &'a [String],
        }
        return json(&Out {
            status: &s,
            valid: problems.is_empty(),
            problems: &problems,
            apps_differing: &differing,
            held: &held,
            needs: &needs,
        });
    }
    let branch = s.branch.as_deref().unwrap_or("(no branch)");
    match &s.head {
        Some(h) => println!(
            "{} on {branch}; last saved {} {} {}",
            env.dir().display(),
            h.short,
            day(&h.date),
            h.message
        ),
        None => println!("{} on {branch}; nothing saved yet", env.dir().display()),
    }
    if s.changes.is_empty() {
        println!("no changes since the last save");
    } else {
        println!("changed since the last save:");
        print_changes(&s.changes);
    }
    if !s.tracked_but_ignored.is_empty() {
        println!(
            "saved although the ignore list keeps them out (they would be pushed): {}",
            s.tracked_but_ignored.join(" ")
        );
    }
    if !differing.is_empty() {
        println!(
            "installed apps that differ from their package (`dream app sync` puts the package back): {}",
            differing.join(" ")
        );
    }
    if problems.is_empty() {
        println!("validates");
    } else {
        println!("does not validate:");
        print_problems(&problems);
    }
    if let Some(b) = &s.blocked {
        println!("{b}");
    }
    print_needs(&needs);
    print_held(&held);
    for line in lock_standing(env) {
        println!("{line}");
    }
    Ok(())
}

/// Whether `env.lock` says what the files do, in words; nothing when it
/// does.
fn lock_standing(env: &Environment) -> Vec<String> {
    use environment::lock::{FILE, Lock};
    match Lock::read(env.dir()) {
        None => vec![format!(
            "no {FILE} yet: the next `dream env save` writes it"
        )],
        Some(Err(e)) => vec![format!("{e}; the next `dream env save` writes it again")],
        Some(Ok(lock)) => {
            let behind = lock.differences(&env.lock_now());
            if behind.is_empty() {
                return Vec::new();
            }
            let mut out = vec![format!(
                "{FILE} is behind the files (`dream env save` brings it up to date):"
            )];
            out.extend(behind.into_iter().map(|d| format!("  {d}")));
            out
        }
    }
}

/// What this machine saves, it has seen: bringing one of its own saves
/// back later is not an arrival. What is held stays held.
fn known_here(dir: &Path) {
    let _ = arrival::before(dir, &platform::state_dir());
}

fn save(env: &Environment, args: &[String]) -> Result<(), String> {
    let f = flags(args, &["-m", "--message"], &["--force"])?;
    f.none_positional()?;
    let message = f.value("-m").or_else(|| f.value("--message"));
    let problems = problems(env.dir());
    match env.save(message, &problems, f.on("--force"))? {
        Saved::Nothing => println!("nothing changed since the last save"),
        Saved::Saved { save, changes } => {
            known_here(env.dir());
            println!("saved {} {}", save.short, save.message);
            print_changes(&changes);
            if !problems.is_empty() {
                println!("saved with --force although it does not validate:");
                print_problems(&problems);
            }
        }
    }
    Ok(())
}

fn log(env: &Environment, args: &[String]) -> Result<(), String> {
    let f = flags(args, &["-n"], &["--json"])?;
    f.none_positional()?;
    let n = match f.value("-n") {
        Some(v) => v
            .parse::<usize>()
            .map_err(|_| format!("-n needs a number, not {v:?}"))?,
        None => 20,
    };
    let saves = env.log(n)?;
    if f.on("--json") {
        return json(&saves);
    }
    if saves.is_empty() {
        println!("nothing saved yet");
    }
    for s in saves {
        let auto = if s.automatic { "  (automatic)" } else { "" };
        println!("{}  {}  {}{auto}", s.short, day(&s.date), s.message);
    }
    Ok(())
}

fn diff(env: &Environment, args: &[String]) -> Result<(), String> {
    let f = flags(args, &[], &["--patch", "--json"])?;
    if f.positional.len() > 1 {
        return Err(format!("one revision at most\n{USAGE}"));
    }
    let rev = f.positional.first().map(String::as_str);
    if f.on("--patch") {
        print!("{}", env.patch(rev)?);
        return Ok(());
    }
    let changes = env.diff(rev)?;
    // What runs, by name and version, since that save's lock.
    let locked = match env.lock_at(rev.unwrap_or("HEAD")) {
        Ok(Some(then)) => then.differences(&env.lock_now()),
        _ => Vec::new(),
    };
    if f.on("--json") {
        #[derive(serde::Serialize)]
        struct Out<'a> {
            changes: &'a [Change],
            locked: &'a [String],
        }
        return json(&Out {
            changes: &changes,
            locked: &locked,
        });
    }
    if changes.is_empty() {
        println!("no changes");
    } else {
        print_changes(&changes);
    }
    for l in &locked {
        println!("  {l}");
    }
    Ok(())
}

fn restore(env: &Environment, args: &[String]) -> Result<(), String> {
    let f = flags(args, &[], &["--dry-run", "--json"])?;
    let [rev] = f.positional.as_slice() else {
        return Err(format!(
            "which save? `dream env restore REV` (see `dream env log`)\n{USAGE}"
        ));
    };
    let dry = f.on("--dry-run");
    // What the restore brings and this machine has not run is held.
    let was = if dry {
        None
    } else {
        Some(arrival::before(env.dir(), &platform::state_dir())?)
    };
    let done: Restored = env.restore(rev, &arriving, dry)?;
    let held = arrived(env, was.as_deref())?;
    if f.on("--json") {
        return json_with_held(&done, &held);
    }
    if dry {
        if done.changes.is_empty() {
            println!("restoring {} would change nothing", done.revision);
        } else {
            println!("restoring {} would change:", done.revision);
            print_changes(&done.changes);
        }
        return Ok(());
    }
    if let Some(b) = &done.saved_before {
        println!("saved what was there first: {} {}", b.short, b.message);
    }
    match &done.restored {
        Some(r) => {
            println!(
                "restored {}: saved as {} {}",
                done.revision, r.short, r.message
            );
            print_changes(&done.changes);
            if let Some(b) = &done.saved_before {
                println!("to undo: dream env restore {}", b.short);
            }
        }
        None => println!("the files already match {}; nothing changed", done.revision),
    }
    Ok(())
}

/// What must not leave this machine, in the saves the remote lacks:
/// the publish check, with the files `env.toml` allows let through.
fn findings(env: &Environment) -> Result<Vec<Finding>, String> {
    let file = workspace_config::env::env_path(env.dir());
    let allow = std::fs::read_to_string(&file)
        .ok()
        .and_then(|t| workspace_config::env::parse_env(&t, Some(&file)).ok())
        .map(|e| e.publish_allow)
        .unwrap_or_default();
    env.publish_check(&Private::of(env.dir()), &allow)
}

/// Record each `--allow PATH` in `env.toml` and save that file alone.
fn allow(env: &Environment, paths: &[&str]) -> Result<(), String> {
    if paths.is_empty() {
        return Ok(());
    }
    let file = workspace_config::env::env_path(env.dir());
    let mut text =
        std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut added = Vec::new();
    for p in paths {
        let p = p.trim_start_matches("./");
        if !env.dir().join(p).exists() {
            return Err(format!(
                "--allow {p}: no such file in {} (give the path as the check printed it)",
                env.dir().display()
            ));
        }
        if let Some(next) = workspace_config::env::with_allowed(&text, p)? {
            text = next;
            added.push(p);
        }
    }
    if added.is_empty() {
        return Ok(());
    }
    app_registry::write_atomic(&file, text.as_bytes())?;
    let message = format!("Allow {} to be published", added.join(", "));
    if let Some(save) = env.save_only(&[workspace_config::env::ENV_FILE], &message)? {
        println!("saved {} {}", save.short, save.message);
    }
    Ok(())
}

fn print_findings(env: &Environment, found: &[Finding]) {
    println!("not sent: these would leave this machine");
    for f in found {
        println!("  {f}");
    }
    println!(
        "fix them and save again, or let a file through as it is with --allow PATH (recorded in env.toml)"
    );
    // Saves are checked newest first: the last one named is the oldest.
    if let Some(oldest) = found.iter().rev().find_map(|f| f.save.as_deref()) {
        match env.save_before(oldest) {
            Some(before) => println!(
                "a save made before the fix still holds it, and would be sent as history: undo the saves back to before it with `git -C {} reset --soft {before}` (your files stay as they are), then `dream env save`",
                env.dir().display()
            ),
            None => println!(
                "the first save holds it, and would be sent as history: let the file through with --allow PATH, or version the directory afresh"
            ),
        }
    }
}

/// Say that unsaved changes are not part of what is sent.
fn note_unsaved(env: &Environment) {
    if let Ok(s) = env.status()
        && !s.changes.is_empty()
    {
        println!(
            "note: {} unsaved change(s) are not sent; `dream env save` first to include them",
            s.changes.len()
        );
    }
}

fn published(env: &Environment, done: Published) -> Result<(), String> {
    match done {
        Published::Sent { saves, url } => println!("sent {saves} save(s) to {url}"),
        Published::UpToDate { url } => println!("{url} already has every save"),
        Published::OtherRemote { now } => {
            return Err(format!(
                "this environment already publishes to {now}; nothing was changed. To publish to the new address instead, add --replace"
            ));
        }
        Published::Stopped(found) => {
            print_findings(env, &found);
            return Err("the publish check stopped it".into());
        }
    }
    Ok(())
}

fn check(env: &Environment, args: &[String]) -> Result<(), String> {
    let f = flags(args, &[], &["--publish", "--json"])?;
    f.none_positional()?;
    let problems = problems(env.dir());
    let found = if f.on("--publish") {
        if let Some(b) = env.blocked()? {
            return Err(b.to_string());
        }
        findings(env)?
    } else {
        Vec::new()
    };
    if f.on("--json") {
        json(&serde_json::json!({ "problems": problems, "findings": found }))?;
    } else {
        if problems.is_empty() {
            println!("everything validates");
        } else {
            println!("does not validate:");
            print_problems(&problems);
        }
        if f.on("--publish") {
            if found.is_empty() {
                println!("nothing in the saves to send must stay on this machine");
            } else {
                print_findings(env, &found);
            }
        }
    }
    if problems.is_empty() && found.is_empty() {
        Ok(())
    } else {
        Err("the check found problems".into())
    }
}

fn publish(env: &Environment, args: &[String]) -> Result<(), String> {
    let f = flags(args, &["--allow"], &["--replace"])?;
    let [url] = f.positional.as_slice() else {
        return Err(format!(
            "where to? `dream env publish URL`, with the address of a repository you made\n{USAGE}"
        ));
    };
    if let Some(b) = env.blocked()? {
        return Err(b.to_string());
    }
    // Asked on a terminal; elsewhere --replace says it.
    let mut replace = f.on("--replace");
    if !replace
        && let Some(now) = env.remote()?
        && now != *url
        && std::io::IsTerminal::is_terminal(&std::io::stdin())
    {
        use std::io::Write as _;
        print!("this environment publishes to {now}. Publish to {url} instead? [y/N] ");
        let _ = std::io::stdout().flush();
        let mut answer = String::new();
        let _ = std::io::stdin().read_line(&mut answer);
        if !matches!(answer.trim(), "y" | "Y" | "yes") {
            return Err("nothing was changed".into());
        }
        replace = true;
    }
    allow(env, &f.all("--allow"))?;
    note_unsaved(env);
    published(env, env.publish(url, replace, &findings)?)
}

fn push(env: &Environment, args: &[String]) -> Result<(), String> {
    let f = flags(args, &["--allow"], &[])?;
    f.none_positional()?;
    if let Some(b) = env.blocked()? {
        return Err(b.to_string());
    }
    allow(env, &f.all("--allow"))?;
    note_unsaved(env);
    published(env, env.push(findings(env)?)?)
}

fn pull(env: &Environment, args: &[String]) -> Result<(), String> {
    let f = flags(args, &[], &["--dry-run", "--json"])?;
    f.none_positional()?;
    let dry = f.on("--dry-run");
    let was = if dry {
        None
    } else {
        Some(arrival::before(env.dir(), &platform::state_dir())?)
    };
    let done = env.pull(&arriving, dry)?;
    let held = arrived(env, was.as_deref())?;
    if f.on("--json") {
        return json_with_held(&done, &held);
    }
    let Some(done) = done else {
        println!("this machine already has every save of the remote");
        return Ok(());
    };
    if dry {
        println!("pulling would take {} save(s) and change:", done.saves);
        print_changes(&done.changes);
        return Ok(());
    }
    if let Some(b) = &done.saved_before {
        println!("saved what was there first: {} {}", b.short, b.message);
    }
    println!("took {} save(s) from the remote", done.saves);
    print_changes(&done.changes);
    if let Some(b) = &done.saved_before {
        println!("to undo: dream env restore {}", b.short);
    }
    print_held(&held);
    Ok(())
}

/// After a restore or a pull: hold what it changed that has not run on
/// this machine. `was` is what was there before; `None` on a dry run.
/// `dream env clone URL [--replace] [--json]`: the environment at URL onto
/// a machine with none. Everything it brings that runs with a grant is
/// held, as after a pull.
fn clone(env: &Environment, args: &[String]) -> Result<(), String> {
    let f = flags(args, &[], &["--replace", "--json"])?;
    let [url] = f.positional.as_slice() else {
        return Err(format!("which repository? `dream env clone URL`\n{USAGE}"));
    };
    let state = platform::state_dir();
    // What ran here before (with --replace) has run here: it is not held.
    let was = arrival::before(env.dir(), &state)?;
    let done = env.clone_from(url, &arriving, f.on("--replace"))?;
    // Apps come as packages; unpack them. A daemon does the same when it
    // sees the files, so a failure here is only reported.
    let apps = crate::installed::sync(&["--quiet".to_owned()]).err();
    let held = arrival::arrived(env.dir(), &state, &was)?;
    let needs = overlay_needs(env.dir());
    if f.on("--json") {
        #[derive(serde::Serialize)]
        struct Out<'a> {
            #[serde(flatten)]
            done: &'a environment::Cloned,
            held: &'a [arrival::Item],
            needs: &'a [String],
            #[serde(skip_serializing_if = "Option::is_none")]
            apps_problem: Option<&'a str>,
        }
        return json(&Out {
            done: &done,
            held: &held,
            needs: &needs,
            apps_problem: apps.as_deref(),
        });
    }
    if let Some(aside) = &done.moved_aside {
        println!("moved what was there to {}", aside.display());
    }
    println!(
        "{} is now the environment from {}: {} save(s), at {} {}",
        env.dir().display(),
        done.url,
        done.saves,
        done.now.short,
        done.now.message
    );
    if let Some(e) = apps {
        println!("some apps were not unpacked (`dream app sync` tries again):\n{e}");
    }
    print_needs(&needs);
    print_held(&held);
    Ok(())
}

/// What the extensions still need from this machine before they can run:
/// a variable that is not set, or a command that is not here. Each is
/// given in `local/extensions.yaml`, which is this machine's and is never
/// versioned.
/// What `take` copies from another repository: files that do nothing
/// until the user chooses to use them.
const TAKEN: &[&str] = &["themes", "workspaces"];

/// One file to take: its path, its bytes, and the bytes of the file it
/// replaces here, if any.
type Taken = (String, Vec<u8>, Option<Vec<u8>>);

/// The files of `root` that `take` offers, as paths from it, sorted.
fn offered(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for top in TAKEN {
        for e in std::fs::read_dir(root.join(top))
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = e.file_name().to_string_lossy().into_owned();
            // A regular file: a link could name anything on this machine.
            if e.file_type().is_ok_and(|t| t.is_file()) && !name.starts_with('.') {
                out.push(format!("{top}/{name}"));
            }
        }
    }
    out.sort();
    out
}

/// The offered files `wanted` names: a file, a file without its
/// extension, or a whole folder.
fn chosen(offered: &[String], wanted: &str) -> Vec<String> {
    let wanted = wanted.trim_end_matches('/');
    offered
        .iter()
        .filter(|o| {
            o.as_str() == wanted
                || o.rsplit_once('.').is_some_and(|(stem, _)| stem == wanted)
                || o.split_once('/').is_some_and(|(top, _)| top == wanted)
        })
        .cloned()
        .collect()
}

/// `dream env take URL[#REF] [PATH...] [--replace] [--yes]`: copy themes
/// or workspaces from another repository (someone's environment, or any
/// repository with those folders) into this configuration. Nothing else
/// of this configuration changes, and nothing taken is used until the
/// user says so in their own settings.
fn take(env: &Environment, args: &[String]) -> Result<(), String> {
    let f = flags(args, &[], &["--replace", "--yes"])?;
    let Some((spec, paths)) = f.positional.split_first() else {
        return Err(format!(
            "from where? `dream env take URL [PATH...]`, with the address of a repository\n{USAGE}"
        ));
    };
    let (url, reference) = crate::gitapps::address(spec)?;
    let checkout = crate::gitapps::fetch(&url, reference.as_deref())?;
    let offered = offered(&checkout.dir);
    let at = crate::gitapps::short(&checkout.rev);
    if offered.is_empty() {
        return Err(format!(
            "{url} holds nothing to take: no file in a `themes` or `workspaces` folder at its root"
        ));
    }
    if paths.is_empty() {
        println!("{url} at {at} offers:");
        for o in &offered {
            println!("  {o}");
        }
        println!(
            "take some with `dream env take {spec} PATH...` (a file, or `themes` for all of them)"
        );
        return Ok(());
    }
    let mut picked: Vec<String> = Vec::new();
    for p in paths {
        let found = chosen(&offered, p);
        if found.is_empty() {
            let apps = if p.starts_with("packages") || p.starts_with("apps") {
                "\nAn app is installed from its own repository: `dream app install URL`."
            } else {
                ""
            };
            return Err(format!(
                "{url} offers no `{p}`. It offers:\n  {}{apps}",
                offered.join("\n  ")
            ));
        }
        for o in found {
            if !picked.contains(&o) {
                picked.push(o);
            }
        }
    }
    let dir = env.dir();
    // What each would do here: add a file, replace yours, or nothing.
    let mut plan: Vec<Taken> = Vec::new();
    for rel in &picked {
        let new = std::fs::read(checkout.dir.join(rel)).map_err(|e| format!("{rel}: {e}"))?;
        let old = std::fs::read(dir.join(rel)).ok();
        if old.as_deref() == Some(new.as_slice()) {
            println!("  = {rel}  (you have it already)");
        } else {
            plan.push((rel.clone(), new, old));
        }
    }
    if plan.is_empty() {
        println!("nothing to take: what was asked for is here already");
        return Ok(());
    }
    let yours: Vec<&str> = plan
        .iter()
        .filter(|(_, _, old)| old.is_some())
        .map(|(rel, _, _)| rel.as_str())
        .collect();
    if !yours.is_empty() && !f.on("--replace") {
        return Err(format!(
            "these are files of yours with other contents, so nothing was changed:\n  {}\n--replace takes the repository's in their place",
            yours.join("\n  ")
        ));
    }
    println!("from {url} at {at}:");
    for (rel, _, old) in &plan {
        match old {
            Some(_) => println!("  ~ {rel}  (replaces yours)"),
            None => println!("  + {rel}"),
        }
    }
    if !f.on("--yes") {
        if !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
            return Err(
                "nothing was changed: there is no terminal to ask on. Read what is listed above, then run it again with --yes".into(),
            );
        }
        use std::io::Write as _;
        print!(
            "Take {}? [y/N] ",
            if plan.len() == 1 { "it" } else { "them" }
        );
        let _ = std::io::stdout().flush();
        let mut answer = String::new();
        let _ = std::io::stdin().read_line(&mut answer);
        if !matches!(answer.trim(), "y" | "Y" | "yes") {
            return Err("nothing was changed".into());
        }
    }
    // Written, checked, and put back as it was when one does not
    // validate: a file from elsewhere never leaves the configuration
    // broken.
    let known = |p: &Problem| format!("{}: {}", p.file.display(), p.message);
    let before: Vec<String> = problems(dir).iter().map(known).collect();
    let put_back = |plan: &[Taken]| {
        for (rel, _, old) in plan {
            let path = dir.join(rel);
            let _ = match old {
                Some(bytes) => std::fs::write(&path, bytes),
                None => std::fs::remove_file(&path),
            };
        }
    };
    for (n, (rel, new, _)) in plan.iter().enumerate() {
        let path = dir.join(rel);
        let written = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&path, new));
        if let Err(e) = written {
            put_back(&plan[..=n]);
            return Err(format!("{}: {e}", path.display()));
        }
    }
    let broken: Vec<String> = problems(dir)
        .iter()
        .map(known)
        .filter(|p| !before.contains(p))
        .collect();
    if !broken.is_empty() {
        put_back(&plan);
        return Err(format!(
            "what was taken does not validate here, so nothing was changed:\n  {}",
            broken.join("\n  ")
        ));
    }
    let rels: Vec<&str> = plan.iter().map(|(rel, _, _)| rel.as_str()).collect();
    println!("took {} file(s)", rels.len());
    autosave(&rels, &format!("Take {} from {url}", rels.join(", ")));
    // Using them is the user's choice.
    let stem = |rel: &str| {
        let name = rel.rsplit('/').next().unwrap_or(rel);
        name.rsplit_once('.').map_or(name, |(s, _)| s).to_owned()
    };
    if let Some(theme) = rels.iter().find(|r| r.starts_with("themes/")) {
        println!(
            "nothing changed how Dreamer looks: to use a theme, set `terminal.theme: {}` in dreamer.yaml",
            stem(theme)
        );
    }
    if let Some(w) = rels.iter().find(|r| r.starts_with("workspaces/")) {
        println!(
            "nothing was opened: `dream workspace up {}` opens a workspace",
            stem(w)
        );
    }
    Ok(())
}

fn overlay_needs(dir: &Path) -> Vec<String> {
    let list = match workspace_config::extensions::load_extensions_in(dir) {
        Ok(list) => list,
        Err(e) => return vec![e.to_string()],
    };
    list.iter()
        .filter(|x| x.enabled)
        .filter_map(|x| {
            let cmd = x.argv.first()?;
            let found = if cmd.contains('/') {
                let base = x.cwd.as_deref().map_or(dir, Path::new);
                base.join(cmd).is_file()
            } else {
                std::env::var_os("PATH").is_some_and(|p| {
                    std::env::split_paths(&p).any(|d| d.join(cmd).is_file())
                })
            };
            (!found).then(|| {
                format!(
                    "extension `{}`: `{cmd}` is not on this machine; give `{}` its `argv` in local/extensions.yaml",
                    x.name, x.name
                )
            })
        })
        .collect()
}

fn print_needs(needs: &[String]) {
    if needs.is_empty() {
        return;
    }
    println!("the extensions still need, on this machine:");
    for n in needs {
        println!("  {n}");
    }
}

fn arrived(env: &Environment, was: Option<&[arrival::Item]>) -> Result<Vec<arrival::Item>, String> {
    match was {
        Some(was) => arrival::arrived(env.dir(), &platform::state_dir(), was),
        None => Ok(Vec::new()),
    }
}

fn json_with_held(done: &impl serde::Serialize, held: &[arrival::Item]) -> Result<(), String> {
    let mut v = serde_json::to_value(done).map_err(|e| e.to_string())?;
    if let Some(o) = v.as_object_mut() {
        o.insert(
            "held".into(),
            serde_json::to_value(held).map_err(|e| e.to_string())?,
        );
    }
    json(&v)
}

fn print_item(i: &arrival::Item) {
    println!("  {} {}", i.kind.label(), i.name);
    for line in &i.asks {
        println!("      {line}");
    }
    match &i.before {
        Some(before) if *before != i.asks => {
            println!("    the one that ran here before:");
            for line in before {
                println!("      {line}");
            }
        }
        Some(_) => {
            println!("    asks for what the one that ran here before did; its content changed")
        }
        None => println!("    new on this machine"),
    }
}

/// Say what is held, and how to let it run.
fn print_held(held: &[arrival::Item]) {
    if held.is_empty() {
        return;
    }
    println!(
        "{} thing(s) arrived that this machine has not run; they are off until you approve them:",
        held.len()
    );
    held.iter().for_each(print_item);
    println!("approve with `dream env approve` (one by name, or --all)");
}

/// `dream env approve [NAME...] [--all] [--yes] [--json]`.
fn approve(env: &Environment, args: &[String]) -> Result<(), String> {
    let f = flags(args, &[], &["--all", "--yes", "--json"])?;
    let state = platform::state_dir();
    let waiting = arrival::waiting(env.dir(), &state);
    let names = &f.positional;
    if names.is_empty() && !f.on("--all") {
        // Only what waits.
        if f.on("--json") {
            return json(&waiting);
        }
        if waiting.is_empty() {
            println!("nothing waits for approval");
        } else {
            println!("waiting for approval:");
            waiting.iter().for_each(print_item);
            println!("approve with `dream env approve NAME...`, or all of them with --all");
        }
        return Ok(());
    }
    let chosen: Vec<&arrival::Item> = waiting
        .iter()
        .filter(|i| f.on("--all") || names.contains(&i.name))
        .collect();
    if let Some(missing) = names
        .iter()
        .find(|n| !waiting.iter().any(|i| &i.name == *n))
    {
        return Err(format!(
            "nothing named `{missing}` waits for approval (see `dream env approve`)"
        ));
    }
    if chosen.is_empty() {
        println!("nothing waits for approval");
        return Ok(());
    }
    // Naming things one by one is the confirmation; --all shows them and
    // asks, unless --yes.
    if f.on("--all") && !f.on("--yes") && !f.on("--json") {
        println!("to approve:");
        chosen.iter().for_each(|i| print_item(i));
        if !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
            return Err(
                "not approved: say --yes to approve all of these without being asked".into(),
            );
        }
        use std::io::Write as _;
        print!("Let all {} run on this machine? [y/N] ", chosen.len());
        let _ = std::io::stdout().flush();
        let mut answer = String::new();
        let _ = std::io::stdin().read_line(&mut answer);
        if !matches!(answer.trim(), "y" | "Y" | "yes") {
            return Err("nothing was approved".into());
        }
    }
    let only = (!f.on("--all")).then_some(names.as_slice());
    let done = arrival::approve(env.dir(), &state, only)?;
    if f.on("--json") {
        return json(&done);
    }
    for i in &done {
        println!("approved {} {}", i.kind.label(), i.name);
    }
    println!("a running Dreamer starts them now; no restart is needed");
    Ok(())
}

/// `dream env revoke NAME`.
fn revoke(env: &Environment, args: &[String]) -> Result<(), String> {
    let f = flags(args, &[], &["--json"])?;
    let [name] = f.positional.as_slice() else {
        return Err(format!("revoke what? `dream env revoke NAME`\n{USAGE}"));
    };
    let done = arrival::revoke(env.dir(), &platform::state_dir(), name)?;
    if f.on("--json") {
        return json(&done);
    }
    for i in &done {
        println!("revoked {} {}: it is held again", i.kind.label(), i.name);
    }
    println!("a running Dreamer stops it now; `dream env approve {name}` lets it run again");
    Ok(())
}

/// What stops a save: Dreamer's own checks and each installed app's.
/// The check of files a restore, a pull or a clone is about to put in
/// place: they validate, and each app's package is the one their lock
/// names.
fn arriving(dir: &Path) -> Vec<Problem> {
    let mut out = problems(dir);
    out.extend(environment::lock::verify_packages(dir));
    out
}

fn problems(dir: &Path) -> Vec<Problem> {
    let mut out = environment::validate(dir, VERSION);
    let Ok(entries) = std::fs::read_dir(dir.join("apps")) else {
        return out;
    };
    let mut apps: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_dir()
                && !p
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with('.'))
        })
        .collect();
    apps.sort();
    for app in apps {
        let manifest = app.join("app.toml");
        if !manifest.is_file() {
            continue;
        }
        let verdict = crate::build::checked(&manifest).and_then(|v| crate::build::ok_or_error(&v));
        if let Err(message) = verdict {
            out.push(Problem {
                file: manifest,
                message,
            });
        }
    }
    out
}

fn print_changes(changes: &[Change]) {
    for c in changes {
        println!("  {:<12} {} {}", c.kind.label(), c.what.sign(), c.path);
    }
}

fn print_problems(problems: &[Problem]) {
    for p in problems {
        println!("  {}: {}", p.file.display(), p.message);
    }
}

/// The date of an RFC 3339 time.
fn day(rfc3339: &str) -> &str {
    rfc3339.get(..10).unwrap_or(rfc3339)
}
