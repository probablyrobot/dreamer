//! `dream keys`: switch Dreamer's own tmux server to a well-known key
//! scheme, and back to the user's own keys.
//!
//! This command fetches a scheme when asked (`use`, `update`) and writes
//! the choice; the daemon applies it to the running server and writes what
//! came of it, which this command waits for and prints. With no daemon
//! running the choice is kept, and the server gets it when Dreamer starts.
//!
//! Three schemes are other projects' tmux configuration. Each is fetched
//! with the user's `git` over HTTPS from its repository on GitHub, at its
//! newest version tag or, where it has none, at the head of its default
//! branch; the commit is recorded and shown. Nothing is fetched at any
//! other time.

use std::path::Path;
use std::time::{Duration, Instant};

use tmux_backend::keys::scheme::{
    self, Choice, Dirs, Done, Fetched, Origin, Outcome, SCHEMES, Scheme,
};

pub const USAGE: &str = "usage:
  dream keys [list]         the key schemes: which is in use, which are downloaded and at what commit
  dream keys use NAME       switch Dreamer's tmux server to a scheme now (downloads it the first time)
  dream keys own            back to your own keys, options and hooks, now
  dream keys update [NAME]  fetch the newest version of a downloaded scheme (all of them without NAME)
  dream keys status         what is in use, and what the daemon last did about it
schemes: oh-my-tmux, sensible, pain-control (fetched from their repositories), zellij (part of Dreamer)";

/// How long the daemon may take to answer a choice: a scheme's own
/// configuration may run for a while.
const ANSWER: Duration = Duration::from_secs(150);

pub fn run(args: &[&str]) -> Result<(), String> {
    let dirs = Dirs::new(&platform::state_dir(), &platform::data_dir());
    match args {
        [] | ["list"] => list(&dirs),
        ["use", name] => use_scheme(&dirs, name),
        ["own"] => own(&dirs),
        ["update"] => update(&dirs, None),
        ["update", name] => update(&dirs, Some(name)),
        ["status"] => status(&dirs),
        _ => Err(USAGE.into()),
    }
}

fn known(name: &str) -> Result<&'static Scheme, String> {
    scheme::find(name).ok_or_else(|| {
        format!(
            "`{name}` is not a key scheme; there are {}",
            scheme::names()
        )
    })
}

/// A commit, shortened as git does.
fn short(commit: &str) -> &str {
    commit.get(..12).unwrap_or(commit)
}

/// `tag v3.0.0, commit 25cb91f42d02` or `the default branch, commit …`.
fn at(f: &Fetched) -> String {
    match &f.tag {
        Some(t) => format!("tag {t}, commit {}", short(&f.commit)),
        None => format!("the default branch, commit {}", short(&f.commit)),
    }
}

fn list(dirs: &Dirs) -> Result<(), String> {
    let choice = dirs.read_choice();
    let width = SCHEMES.iter().map(|s| s.name.len()).max().unwrap_or(0);
    for s in SCHEMES {
        let used = choice.scheme.as_deref() == Some(s.name);
        let state = match (s.origin, dirs.fetched(s.name)) {
            (Origin::Shipped, _) => format!("part of Dreamer {}", env!("CARGO_PKG_VERSION")),
            (Origin::Upstream { .. }, Some(f)) => format!("downloaded: {}", at(&f)),
            (Origin::Upstream { repository, .. }, None) => {
                format!("not downloaded (github.com/{repository})")
            }
        };
        println!(
            "{} {:width$}  {state}",
            if used { "*" } else { " " },
            s.name
        );
        println!("  {:width$}  {}", "", s.what);
    }
    println!(
        "in use: {}",
        choice.scheme.as_deref().unwrap_or("your own keys")
    );
    Ok(())
}

fn status(dirs: &Dirs) -> Result<(), String> {
    let choice = dirs.read_choice();
    match choice.scheme.as_deref().map(known).transpose()? {
        None => println!("in use: your own keys"),
        Some(s) => match (s.origin, dirs.fetched(s.name)) {
            (Origin::Shipped, _) => println!(
                "in use: {} (part of Dreamer {})",
                s.name,
                env!("CARGO_PKG_VERSION")
            ),
            (_, Some(f)) => println!("in use: {} ({}, from {})", s.name, at(&f), f.url),
            (_, None) => println!("in use: {} (not downloaded)", s.name),
        },
    }
    match dirs.read_outcome() {
        Some(o) if o.serial == choice.serial => {
            println!("server: {}", o.message);
            for d in &o.differences {
                println!("  not as recorded: {d}");
            }
        }
        _ if choice.serial == 0 => {}
        _ if daemon_runs() => println!("server: the daemon has not answered this choice yet"),
        _ => println!(
            "server: Dreamer is not running; its tmux server gets the choice when it starts"
        ),
    }
    if let Some(a) = dirs.read_applied() {
        println!(
            "your own keys, options and hooks, as they were before {}, are recorded in {}",
            a.scheme,
            dirs.applied().display()
        );
    }
    Ok(())
}

/// Why no scheme can be used: Dreamer is set to drive a tmux server that
/// is not its own. Said before anything is fetched or written.
fn own_server() -> Result<(), String> {
    let settings = workspace_config::load_settings()
        .map(|s| s.tmux)
        .unwrap_or_default();
    let server = tmux_backend::choose(None, &settings);
    if server.own {
        return Ok(());
    }
    Err(format!(
        "Dreamer is set to drive {} (`tmux.server` in dreamer.yaml), and key schemes change only Dreamer's own tmux server. Nothing was changed. With `tmux.server: dreamer` (the default) Dreamer has a server of its own to apply one to.",
        server.describe()
    ))
}

fn use_scheme(dirs: &Dirs, name: &str) -> Result<(), String> {
    let s = known(name)?;
    own_server()?;
    if let Origin::Upstream {
        repository,
        entry,
        runs,
        license,
        ..
    } = s.origin
    {
        match dirs.fetched(s.name) {
            Some(f) => println!("{}: {}, from {}", s.name, at(&f), f.url),
            None => {
                // The first time: what is about to run, and from where.
                println!("{} is not part of Dreamer. It is {runs}.", s.name);
                println!(
                    "Fetching it from {} ({license} license). Dreamer's tmux server will run its `{entry}`; your own tmux and its configuration are not touched.",
                    url(repository)?
                );
                let f = fetch(s, dirs)?;
                println!("{}: {}, in {}", s.name, at(&f), dirs.home(s.name).display());
            }
        }
    }
    let before = dirs.read_choice().scheme.filter(|b| b != s.name);
    let serial = choose(dirs, Some(s.name))?;
    match answer(dirs, serial)? {
        None => {
            println!(
                "Dreamer is not running: its tmux server gets {} when Dreamer starts.",
                s.name
            );
            Ok(())
        }
        Some(o) => said(dirs, &o, before.as_deref()),
    }
}

fn own(dirs: &Dirs) -> Result<(), String> {
    let serial = choose(dirs, None)?;
    match answer(dirs, serial)? {
        None => {
            println!(
                "Dreamer is not running: its tmux server has your own keys when Dreamer starts."
            );
            Ok(())
        }
        Some(o) => said(dirs, &o, None),
    }
}

fn update(dirs: &Dirs, name: Option<&str>) -> Result<(), String> {
    let which: Vec<&Scheme> = match name {
        Some(n) => {
            let s = known(n)?;
            match s.origin {
                Origin::Shipped => {
                    println!(
                        "{} is part of Dreamer and is updated with it (`dream update`).",
                        s.name
                    );
                    return Ok(());
                }
                Origin::Upstream { .. } if dirs.fetched(s.name).is_none() => {
                    return Err(format!(
                        "{} is not downloaded; `dream keys use {}` fetches it",
                        s.name, s.name
                    ));
                }
                Origin::Upstream { .. } => vec![s],
            }
        }
        None => SCHEMES
            .iter()
            .filter(|s| dirs.fetched(s.name).is_some())
            .collect(),
    };
    if which.is_empty() {
        println!("No key scheme is downloaded.");
        return Ok(());
    }
    let choice = dirs.read_choice();
    for s in which {
        let before = dirs.fetched(s.name);
        let now = fetch(s, dirs)?;
        if before.as_ref().map(|f| &f.commit) == Some(&now.commit) {
            println!("{}: already the newest ({})", s.name, at(&now));
            continue;
        }
        println!(
            "{}: {} (was commit {})",
            s.name,
            at(&now),
            before.as_ref().map_or("none", |f| short(&f.commit))
        );
        if choice.scheme.as_deref() == Some(s.name) {
            // In use: the server gets the new version now.
            let serial = choose(dirs, Some(s.name))?;
            if let Some(o) = answer(dirs, serial)? {
                said(dirs, &o, None)?;
            }
        }
    }
    Ok(())
}

/// Write the choice and return its serial.
fn choose(dirs: &Dirs, name: Option<&str>) -> Result<u64, String> {
    let serial = dirs.read_choice().serial + 1;
    scheme::write(
        &dirs.choice(),
        &Choice {
            scheme: name.map(str::to_owned),
            serial,
        },
    )?;
    Ok(serial)
}

fn daemon_runs() -> bool {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .is_ok_and(|rt| rt.block_on(crate::daemon::connect()).is_ok())
}

/// The daemon's answer to choice `serial`; `None` when no daemon runs.
fn answer(dirs: &Dirs, serial: u64) -> Result<Option<Outcome>, String> {
    if !daemon_runs() {
        return Ok(None);
    }
    let deadline = Instant::now() + ANSWER;
    loop {
        if let Some(o) = dirs.read_outcome().filter(|o| o.serial == serial) {
            return Ok(Some(o));
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "the daemon did not answer in {} s; the choice is kept, and `dream keys status` says what came of it (a daemon older than this `dream` does not know key schemes: `dream restart`)",
                ANSWER.as_secs()
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Print the daemon's answer. A scheme that was not applied is an error,
/// and the choice stays what it was: `before`, the scheme chosen until
/// now, or the user's own keys.
fn said(dirs: &Dirs, o: &Outcome, before: Option<&str>) -> Result<(), String> {
    match o.done {
        Done::Failed | Done::Refused => {
            let serial = choose(dirs, before)?;
            if before.is_some()
                && answer(dirs, serial)?
                    .is_some_and(|back| matches!(back.done, Done::Failed | Done::Refused))
            {
                // Nor the one before it: the user's own keys.
                choose(dirs, None)?;
            }
            Err(o.message.clone())
        }
        Done::Own if !o.differences.is_empty() => {
            Err(format!("{}:\n  {}", o.message, o.differences.join("\n  ")))
        }
        Done::Applied | Done::Own | Done::Waiting => {
            println!("{}", o.message);
            Ok(())
        }
    }
}

/// The repository's address. Only HTTPS, or a folder (`file://`, for a
/// mirror on this machine or a test).
fn url(repository: &str) -> Result<String, String> {
    let base = scheme::base_url();
    if !(base.starts_with("https://") || base.starts_with("file://")) {
        return Err(format!(
            "DREAMER_KEYS_URL is `{base}`: key schemes are fetched over https:// (or from file://) only"
        ));
    }
    Ok(format!("{}/{repository}", base.trim_end_matches('/')))
}

/// `git` for fetching a scheme: over HTTPS or from a folder, and nothing
/// else whatever an address redirects to.
fn git(dir: &Path) -> std::process::Command {
    let mut c = crate::gitapps::git(dir);
    c.env("GIT_ALLOW_PROTOCOL", "https:file");
    c
}

fn git_out(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = git(dir).args(args).output().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            environment::NO_GIT.to_owned()
        } else {
            format!("git: {e}")
        }
    })?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
    }
}

/// The numbers of a version tag (`v3.0.0`, `1.2`); `None` for any other
/// tag.
fn version(tag: &str) -> Option<Vec<u64>> {
    let t = tag.strip_prefix('v').unwrap_or(tag);
    let parts: Option<Vec<u64>> = t.split('.').map(|p| p.parse().ok()).collect();
    parts.filter(|p| !p.is_empty())
}

/// The newest version tag among `git ls-remote --tags --refs` lines.
fn newest_tag(listing: &str) -> Option<String> {
    listing
        .lines()
        .filter_map(|l| l.split_whitespace().nth(1)?.strip_prefix("refs/tags/"))
        .filter_map(|t| Some((version(t)?, t)))
        .max()
        .map(|(_, t)| t.to_owned())
}

/// Fetch `scheme` at its newest version tag (the default branch's head
/// when it has none) into Dreamer's data directory, in place of the copy
/// there, and record the commit.
fn fetch(s: &Scheme, dirs: &Dirs) -> Result<Fetched, String> {
    let Origin::Upstream {
        repository, entry, ..
    } = s.origin
    else {
        return Err(format!("{} is part of Dreamer", s.name));
    };
    let url = url(repository)?;
    let home = dirs.home(s.name);
    std::fs::create_dir_all(&home).map_err(|e| format!("{}: {e}", home.display()))?;
    let failed = |e: String| format!("{} could not be fetched from {url}: {e}", s.name);
    let tag =
        newest_tag(&git_out(&home, &["ls-remote", "--tags", "--refs", &url]).map_err(failed)?);
    let new = home.join(format!("repo.new-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&new);
    let new_arg = new.display().to_string();
    let mut args = vec![
        "-c",
        "advice.detachedHead=false",
        "clone",
        "--quiet",
        "--depth",
        "1",
        "--no-recurse-submodules",
    ];
    if let Some(t) = &tag {
        args.extend(["--branch", t.as_str()]);
    }
    args.extend(["--", url.as_str(), new_arg.as_str()]);
    let done = (|| {
        git_out(&home, &args)?;
        let commit = git_out(&new, &["rev-parse", "HEAD"])?;
        if !new.join(entry).is_file() {
            return Err(format!("it has no `{entry}`"));
        }
        // The files only: nothing here updates by itself.
        std::fs::remove_dir_all(new.join(".git")).map_err(|e| e.to_string())?;
        Ok(commit)
    })();
    let commit = match done {
        Ok(c) => c,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&new);
            return Err(failed(e));
        }
    };
    let checkout = dirs.checkout(s.name);
    let _ = std::fs::remove_dir_all(&checkout);
    std::fs::rename(&new, &checkout).map_err(|e| format!("{}: {e}", checkout.display()))?;
    let fetched = Fetched {
        url,
        tag,
        commit,
        at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    };
    scheme::write(&dirs.fetched_file(s.name), &fetched)?;
    Ok(fetched)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_version_tag_is_chosen_by_its_numbers() {
        let listing = "\
8478e668197b78c46e2fe934ea2b582587731be9\trefs/tags/v2.0.0
ccb68a6b1cf9b75818b93240240d6d266f2f12c4\trefs/tags/v10.0.0
a4f9a791e09178abcb7a9625cfea9e210f14210e\trefs/tags/v2.3.0
0000000000000000000000000000000000000000\trefs/tags/nightly
";
        assert_eq!(newest_tag(listing).as_deref(), Some("v10.0.0"));
        // No version tag: the default branch's head.
        assert_eq!(newest_tag("abc\trefs/tags/nightly\n"), None);
        assert_eq!(newest_tag(""), None);
    }
}
