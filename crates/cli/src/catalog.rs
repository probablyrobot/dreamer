//! App repositories and the catalog: `dream app repo` and
//! `dream app search`.
//!
//! An app repository is any git repository with package folders in it,
//! as `dream app install URL` takes them. The ones to look in are listed
//! in `app-repos.yaml` in the configuration directory; Dreamer's own
//! repository is among them unless it was removed. Fetching one reads
//! each `app.toml` and nothing else: no file of a repository is built,
//! checked or run. What was read is the catalog, kept in the state
//! directory, and searching reads only that.
//!
//! Every row of a search says where an app comes from and what stands
//! behind it (its tier): a title alone is free text anyone can write.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::build::USAGE;

/// The list of repositories, in the configuration directory.
pub const REPOS_FILE: &str = "app-repos.yaml";

/// The catalog, in the state directory.
const CATALOG_FILE: &str = "app-catalog.json";

/// The name of Dreamer's own repository in the list.
pub const OFFICIAL: &str = "official";

/// Where Dreamer's own apps are, unless `DREAMER_OFFICIAL_APPS` says
/// otherwise (an address, or empty for none).
const OFFICIAL_URL: &str = "https://github.com/probablyrobot/dreamer";
pub const OFFICIAL_ENV: &str = "DREAMER_OFFICIAL_APPS";

/// How old a repository's entries may be before the daily fetch takes
/// them again.
const DAY: u64 = 24 * 60 * 60;

/// `app-repos.yaml`.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReposFile {
    /// `false` once Dreamer's own repository was removed.
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    official: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    repos: Vec<Repo>,
}

fn yes() -> bool {
    true
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_yes(b: &bool) -> bool {
    *b
}

/// One repository to look in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Repo {
    pub(crate) name: String,
    pub(crate) url: String,
    /// The branch or tag to read; the default branch when left out.
    #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
    pub(crate) reference: Option<String>,
}

/// What stands behind an app: how its repository came to be listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tier {
    /// From Dreamer's own repository.
    Official,
    /// From a repository the user added: nobody has looked at it for them.
    Unlisted,
}

impl Tier {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Tier::Official => "official",
            Tier::Unlisted => "unlisted",
        }
    }
}

/// One app of a repository, as its manifest describes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct App {
    /// Its folder in the repository; empty for the root.
    pub(crate) path: String,
    pub(crate) id: String,
    pub(crate) version: String,
    pub(crate) title: String,
    #[serde(default)]
    pub(crate) description: String,
    /// `script`, `process`, `web` or `view`.
    pub(crate) kind: String,
    #[serde(default)]
    pub(crate) capabilities: Vec<String>,
}

/// What one fetch of a repository found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Fetched {
    url: String,
    /// The commit read.
    rev: String,
    /// When, in seconds since the epoch.
    at: u64,
    apps: Vec<App>,
    /// Why the last fetch failed, when it did: the entries are then the
    /// ones from before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

/// The catalog: each repository's entries, by its name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Catalog {
    #[serde(default)]
    repos: BTreeMap<String, Fetched>,
}

fn config() -> Result<PathBuf, String> {
    workspace_config::config_dir()
        .ok_or_else(|| "cannot determine the configuration directory (HOME unset)".into())
}

fn official() -> Option<Repo> {
    let url = match std::env::var(OFFICIAL_ENV) {
        Ok(u) if u.trim().is_empty() => return None,
        Ok(u) => u,
        // A test's environment never fetches from the network: it has no
        // repository of Dreamer's own unless it names one.
        Err(_) if std::env::var_os("DREAMER_FORBID_DEFAULT_TMUX").is_some() => return None,
        Err(_) => OFFICIAL_URL.to_owned(),
    };
    Some(Repo {
        name: OFFICIAL.to_owned(),
        url,
        reference: None,
    })
}

fn read_file(config: &Path) -> Result<ReposFile, String> {
    let path = config.join(REPOS_FILE);
    match std::fs::read_to_string(&path) {
        Ok(text) if text.trim().is_empty() => Ok(ReposFile {
            official: true,
            repos: Vec::new(),
        }),
        Ok(text) => serde_norway::from_str(&text).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(ReposFile {
            official: true,
            repos: Vec::new(),
        }),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn write_file(config: &Path, file: &ReposFile) -> Result<(), String> {
    let path = config.join(REPOS_FILE);
    let text = format!(
        "# The app repositories `dream app search` looks in (`dream app repo`).\n{}",
        serde_norway::to_string(file).map_err(|e| e.to_string())?
    );
    std::fs::create_dir_all(config)
        .and_then(|()| std::fs::write(&path, text))
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// The repositories to look in: Dreamer's own first, then the user's.
pub(crate) fn repos(config: &Path) -> Result<Vec<Repo>, String> {
    let file = read_file(config)?;
    Ok(official()
        .filter(|_| file.official)
        .into_iter()
        .chain(file.repos)
        .collect())
}

fn tier(repo: &str) -> Tier {
    if repo == OFFICIAL {
        Tier::Official
    } else {
        Tier::Unlisted
    }
}

/// The tier of the repository named `repo`, as a row shows it.
pub(crate) fn tier_of(repo: &str) -> &'static str {
    tier(repo).name()
}

fn catalog_path() -> PathBuf {
    platform::state_dir().join(CATALOG_FILE)
}

fn read_catalog() -> Catalog {
    std::fs::read(catalog_path())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn write_catalog(c: &Catalog) -> Result<(), String> {
    let path = catalog_path();
    let fail = |e: std::io::Error| format!("{}: {e}", path.display());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(fail)?;
    }
    // Whole or not at all: a search may be reading it.
    let partial = path.with_extension("json.new");
    std::fs::write(&partial, serde_json::to_vec(c).map_err(|e| e.to_string())?)
        .and_then(|()| std::fs::rename(&partial, &path))
        .map_err(fail)
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// A string of a manifest as the catalog keeps and prints it: one line,
/// no control characters, not longer than a row can show.
fn clean(text: &str) -> String {
    let one: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let one = one.split_whitespace().collect::<Vec<_>>().join(" ");
    one.chars().take(200).collect()
}

/// An app's entry, from the text of its manifest and its folder. `None`
/// for a manifest with no id: not an app to offer.
fn entry(path: &str, dir: &Path, manifest: &str) -> Option<App> {
    let table = manifest.parse::<toml::Table>().ok()?;
    let text = |t: &toml::Table, key: &str| {
        t.get(key)
            .and_then(toml::Value::as_str)
            .map(clean)
            .unwrap_or_default()
    };
    let id = text(&table, "id");
    if id.is_empty() {
        return None;
    }
    let has = |key: &str| table.get(key).is_some();
    let kind = if has("process") {
        "process"
    } else if has("script") || dir.join("app.ts").is_file() {
        "script"
    } else if has("web") && !has("root") {
        "web"
    } else {
        "view"
    };
    let mut capabilities: Vec<String> = table
        .get("capabilities")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|c| c.as_str().map(clean))
        .collect();
    if table.get("all_panes").and_then(toml::Value::as_bool) == Some(true) {
        capabilities.push("all_panes".into());
    }
    Some(App {
        path: path.to_owned(),
        id,
        version: text(&table, "version"),
        title: text(&table, "title"),
        description: table
            .get("package")
            .and_then(toml::Value::as_table)
            .map(|p| text(p, "description"))
            .unwrap_or_default(),
        kind: kind.to_owned(),
        capabilities,
    })
}

/// Fetch `repo` and read its manifests.
fn fetch(repo: &Repo) -> Result<Fetched, String> {
    let checkout = crate::gitapps::fetch(&repo.url, repo.reference.as_deref())?;
    let apps = crate::gitapps::folders(&checkout.dir)
        .into_iter()
        .filter_map(|path| {
            let dir = checkout.dir.join(&path);
            let manifest = std::fs::read_to_string(dir.join(app_package::MANIFEST)).ok()?;
            entry(&path, &dir, &manifest)
        })
        .collect();
    Ok(Fetched {
        url: repo.url.clone(),
        rev: checkout.rev.clone(),
        at: now(),
        apps,
        error: None,
    })
}

/// A repository's name, and how many apps a fetch found or why it failed.
type Refreshed = (String, Result<usize, String>);

/// Fetch each of `repos` into the catalog; a failure keeps what the
/// catalog had and is returned with the repository's name.
fn refresh(repos: &[Repo]) -> Result<Vec<Refreshed>, String> {
    let mut done = Vec::new();
    for repo in repos {
        let got = fetch(repo);
        // Read again for each: a fetch takes a while, and another
        // command may have written meanwhile.
        let mut catalog = read_catalog();
        let result = match got {
            Ok(f) => {
                let n = f.apps.len();
                catalog.repos.insert(repo.name.clone(), f);
                Ok(n)
            }
            Err(e) => {
                let kept = catalog.repos.entry(repo.name.clone()).or_default();
                kept.url.clone_from(&repo.url);
                kept.at = now();
                kept.error = Some(clean(&e));
                Err(e)
            }
        };
        write_catalog(&catalog)?;
        done.push((repo.name.clone(), result));
    }
    Ok(done)
}

/// A repository's name: lowercase letters, digits and `-`.
fn valid_name(name: &str) -> Result<(), String> {
    let ok = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if ok {
        Ok(())
    } else {
        Err(format!(
            "`{name}` is not a repository name (lowercase letters, digits and -)"
        ))
    }
}

/// A name for a repository from its address: its owner, or its last part.
fn name_of(url: &str) -> String {
    let parts: Vec<&str> = url
        .trim_end_matches('/')
        .trim_end_matches(".git")
        .split(['/', ':'])
        .filter(|p| !p.is_empty())
        .collect();
    let pick = match parts.len() {
        0 => "repo",
        1 => parts[0],
        n => parts[n - 2],
    };
    let name: String = pick
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let name = name.trim_matches('-').to_owned();
    if name.is_empty() { "repo".into() } else { name }
}

fn age(at: u64) -> String {
    match now().saturating_sub(at) {
        s if s < 120 => "just now".into(),
        s if s < 2 * 3600 => format!("{} minutes ago", s / 60),
        s if s < 2 * DAY => format!("{} hours ago", s / 3600),
        s => format!("{} days ago", s / DAY),
    }
}

/// `dream app repo add|list|remove|update`.
pub fn repo(args: &[String]) -> Result<(), String> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["add", rest @ ..] => add(rest),
        ["list"] => list(false),
        ["list", "--json"] => list(true),
        ["remove", name] => remove(name),
        ["update", rest @ ..] => update(rest),
        _ => Err(USAGE.into()),
    }
}

fn add(args: &[&str]) -> Result<(), String> {
    let (mut spec, mut name) = (None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match *a {
            "--name" => name = Some((*it.next().ok_or(USAGE)?).to_owned()),
            u if spec.is_none() && !u.starts_with('-') => spec = Some(u),
            _ => return Err(USAGE.into()),
        }
    }
    let (url, reference) = crate::gitapps::address(spec.ok_or(USAGE)?)?;
    let config = config()?;
    let mut file = read_file(&config)?;
    if let Some(have) = file.repos.iter().find(|r| r.url == url) {
        return Err(format!(
            "{url} is already added, as {} (`dream app repo update {}` fetches it again)",
            have.name, have.name
        ));
    }
    let name = name.unwrap_or_else(|| name_of(&url));
    valid_name(&name)?;
    if name == OFFICIAL || file.repos.iter().any(|r| r.name == name) {
        return Err(format!(
            "a repository is already named {name}; give this one another with --name"
        ));
    }
    let repo = Repo {
        name: name.clone(),
        url: url.clone(),
        reference,
    };
    // Fetched before it is written down: an address that cannot be read
    // is not added.
    let found = fetch(&repo)?;
    let mut catalog = read_catalog();
    let apps = found.apps.clone();
    catalog.repos.insert(name.clone(), found);
    write_catalog(&catalog)?;
    file.repos.push(repo);
    write_file(&config, &file)?;
    println!(
        "added {name}: {url}, {} ({})",
        count(apps.len()),
        tier(&name).name()
    );
    for a in &apps {
        println!("  {}", row(a, &name, &url));
    }
    if apps.is_empty() {
        println!("  no folder of it has an app.toml, up to three folders down");
    } else {
        println!("nothing of it was installed: `dream app install ID` installs one");
    }
    Ok(())
}

fn count(n: usize) -> String {
    if n == 1 {
        "1 app".into()
    } else {
        format!("{n} apps")
    }
}

fn list(json: bool) -> Result<(), String> {
    let repos = repos(&config()?)?;
    let catalog = read_catalog();
    if json {
        let rows: Vec<serde_json::Value> = repos
            .iter()
            .map(|r| {
                let f = catalog.repos.get(&r.name);
                serde_json::json!({
                    "name": r.name,
                    "url": r.url,
                    "ref": r.reference,
                    "tier": tier(&r.name).name(),
                    "apps": f.map(|f| f.apps.len()),
                    "rev": f.map(|f| f.rev.clone()).filter(|r| !r.is_empty()),
                    "fetched": f.map(|f| f.at),
                    "error": f.and_then(|f| f.error.clone()),
                })
            })
            .collect();
        println!("{}", serde_json::json!({ "repos": rows }));
        return Ok(());
    }
    if repos.is_empty() {
        println!("no app repositories; `dream app repo add URL` adds one");
        return Ok(());
    }
    for r in &repos {
        let state = match catalog.repos.get(&r.name) {
            None => "not fetched yet (`dream app repo update`)".to_owned(),
            Some(f) => match &f.error {
                Some(e) => format!("{}, not fetched {}: {e}", count(f.apps.len()), age(f.at)),
                None => format!("{}, fetched {}", count(f.apps.len()), age(f.at)),
            },
        };
        println!(
            "{:<12} {:<9} {}{}  {state}",
            r.name,
            tier(&r.name).name(),
            r.url,
            r.reference
                .as_deref()
                .map(|x| format!("#{x}"))
                .unwrap_or_default()
        );
    }
    Ok(())
}

fn remove(name: &str) -> Result<(), String> {
    let config = config()?;
    let mut file = read_file(&config)?;
    if name == OFFICIAL {
        if !file.official || official().is_none() {
            return Err(format!("{OFFICIAL} is not among the repositories"));
        }
        file.official = false;
    } else {
        let before = file.repos.len();
        file.repos.retain(|r| r.name != name);
        if file.repos.len() == before {
            return Err(format!(
                "no repository is named {name} (see `dream app repo list`)"
            ));
        }
    }
    write_file(&config, &file)?;
    let mut catalog = read_catalog();
    catalog.repos.remove(name);
    write_catalog(&catalog)?;
    println!("removed {name}; the apps installed from it stay installed");
    Ok(())
}

/// Whether the daily fetch is on (`catalog.refresh` in `dreamer.yaml`).
fn daily_on(config: &Path) -> bool {
    let path = config.join("dreamer.yaml");
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| workspace_config::settings::parse_settings(&t, Some(&path)).ok())
        .is_none_or(|s| s.catalog.refresh)
}

fn update(args: &[&str]) -> Result<(), String> {
    let (mut names, mut daily, mut quiet) = (Vec::new(), false, false);
    for a in args {
        match *a {
            // What the daemon runs: only when the setting allows it, and
            // only what was last fetched more than a day ago.
            "--daily" => daily = true,
            "--quiet" => quiet = true,
            n if !n.starts_with('-') => names.push(n),
            _ => return Err(USAGE.into()),
        }
    }
    let config = config()?;
    if daily && !daily_on(&config) {
        return Ok(());
    }
    let mut repos = repos(&config)?;
    for n in &names {
        if !repos.iter().any(|r| r.name == *n) {
            return Err(format!(
                "no repository is named {n} (see `dream app repo list`)"
            ));
        }
    }
    if !names.is_empty() {
        repos.retain(|r| names.contains(&r.name.as_str()));
    }
    if daily {
        let catalog = read_catalog();
        repos.retain(|r| {
            catalog
                .repos
                .get(&r.name)
                .is_none_or(|f| now().saturating_sub(f.at) >= DAY || f.url != r.url)
        });
    }
    let mut failed = Vec::new();
    for (name, result) in refresh(&repos)? {
        match result {
            Ok(n) if !quiet => println!("{name}: {}", count(n)),
            Ok(_) => {}
            Err(e) => failed.push(format!("{name}: {e}")),
        }
    }
    if failed.is_empty() {
        Ok(())
    } else {
        Err(failed.join("\n"))
    }
}

/// A repository's address as a row shows it: without its scheme.
fn origin(url: &str) -> &str {
    url.split_once("://").map_or(url, |(_, rest)| rest)
}

fn row(a: &App, repo: &str, url: &str) -> String {
    format!(
        "{:<28} {:<8} {:<9} {:<8} {}",
        a.id,
        a.version,
        tier(repo).name(),
        a.kind,
        origin(url)
    )
}

/// One app found in the catalog, with where it is from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Hit {
    pub(crate) repo: Repo,
    pub(crate) app: App,
}

/// Every app of the catalog's repositories that are still listed, in the
/// list's order.
fn all(config: &Path) -> Result<(Vec<Hit>, Vec<String>), String> {
    let catalog = read_catalog();
    let (mut hits, mut unfetched) = (Vec::new(), Vec::new());
    for repo in repos(config)? {
        match catalog.repos.get(&repo.name).filter(|f| f.url == repo.url) {
            Some(f) if !f.rev.is_empty() => {
                hits.extend(f.apps.iter().map(|a| Hit {
                    repo: repo.clone(),
                    app: a.clone(),
                }));
            }
            _ => unfetched.push(repo.name),
        }
    }
    Ok((hits, unfetched))
}

/// Every id this machine knows: the catalog's and the installed apps'.
pub(crate) fn known_ids() -> std::collections::BTreeSet<String> {
    let Ok(config) = config() else {
        return Default::default();
    };
    let listed = all(&config).map(|(hits, _)| hits).unwrap_or_default();
    let installed = crate::installed::installed(&config)
        .into_iter()
        .filter_map(|(name, _)| {
            let text =
                std::fs::read_to_string(config.join("apps").join(name).join(app_package::MANIFEST))
                    .ok()?;
            let table = text.parse::<toml::Table>().ok()?;
            Some(table.get("id")?.as_str()?.to_owned())
        });
    listed
        .into_iter()
        .map(|h| h.app.id)
        .chain(installed)
        .collect()
}

/// The apps of the catalog with id `id`.
pub(crate) fn by_id(id: &str) -> Result<Vec<Hit>, String> {
    Ok(all(&config()?)?
        .0
        .into_iter()
        .filter(|h| h.app.id == id)
        .collect())
}

fn matches(a: &App, words: &[String]) -> bool {
    let hay = format!("{} {} {}", a.id, a.title, a.description).to_lowercase();
    words.iter().all(|w| hay.contains(w))
}

/// `dream app search [WORDS...] [--json]`.
pub fn search(args: &[String]) -> Result<(), String> {
    let json = args.iter().any(|a| a == "--json");
    if let Some(bad) = args.iter().find(|a| a.starts_with('-') && *a != "--json") {
        return Err(format!("unknown option {bad}\n{USAGE}"));
    }
    let words: Vec<String> = args
        .iter()
        .filter(|a| !a.starts_with('-'))
        .map(|w| w.to_lowercase())
        .collect();
    let (hits, unfetched) = all(&config()?)?;
    let found: Vec<&Hit> = hits.iter().filter(|h| matches(&h.app, &words)).collect();
    if json {
        let rows: Vec<serde_json::Value> = found
            .iter()
            .map(|h| {
                serde_json::json!({
                    "id": h.app.id,
                    "version": h.app.version,
                    "title": h.app.title,
                    "description": h.app.description,
                    "kind": h.app.kind,
                    "capabilities": h.app.capabilities,
                    "tier": tier(&h.repo.name).name(),
                    "repo": h.repo.name,
                    "url": h.repo.url,
                    "path": h.app.path,
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::json!({ "apps": rows, "not_fetched": unfetched })
        );
        return Ok(());
    }
    for h in &found {
        println!("{}", row(&h.app, &h.repo.name, &h.repo.url));
        let about = [h.app.title.as_str(), h.app.description.as_str()]
            .into_iter()
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(": ");
        if !about.is_empty() {
            println!("    {about}");
        }
    }
    if found.is_empty() {
        println!(
            "no app{} in the catalog",
            if words.is_empty() {
                String::new()
            } else {
                format!(" matches `{}`", words.join(" "))
            }
        );
    }
    if !unfetched.is_empty() {
        println!(
            "not fetched yet: {} (`dream app repo update` fetches)",
            unfetched.join(", ")
        );
    }
    if found.iter().any(|h| tier(&h.repo.name) == Tier::Unlisted) {
        println!(
            "unlisted: from a repository you added; nobody has looked at these apps for you. \
             `dream app install ID` shows what one asks for before it installs"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_is_read_from_a_manifest_alone() {
        let dir = std::env::temp_dir();
        let a = entry(
            "tools/fx",
            &dir,
            "id = \"ada.fx\"\nversion = \"0.2.1\"\ntitle = \"FX\\u001b[2J rates\"\n\
             capabilities = [\"net.fetch\"]\nall_panes = true\n\
             [package]\ndescription = \"Rates,\\n  live\"\n[process]\ncommand = [\"python3\", \"fx.py\"]\n",
        )
        .expect("entry");
        assert_eq!(
            (a.id.as_str(), a.version.as_str(), a.kind.as_str()),
            ("ada.fx", "0.2.1", "process")
        );
        // One line each, with no control characters.
        assert_eq!(a.title, "FX [2J rates");
        assert_eq!(a.description, "Rates, live");
        assert_eq!(a.capabilities, ["net.fetch", "all_panes"]);
        let web = entry("", &dir, "id = \"a.b\"\n[web]\n").expect("web");
        assert_eq!(web.kind, "web");
        assert_eq!(entry("", &dir, "title = \"no id\"\n"), None);
        assert_eq!(entry("", &dir, "not toml ["), None);
    }

    #[test]
    fn a_repository_is_named_after_its_owner() {
        for (url, name) in [
            ("https://github.com/ada/dreamer-apps", "ada"),
            ("https://github.com/Ada_L/dreamer-apps.git", "ada-l"),
            ("git@github.com:ada/apps.git", "ada"),
            ("file:///srv/shared", "srv"),
        ] {
            assert_eq!(name_of(url), name, "{url}");
            assert_eq!(valid_name(&name_of(url)), Ok(()));
        }
        assert!(valid_name("Ada").is_err() && valid_name("").is_err());
    }

    #[test]
    fn a_search_needs_every_word_somewhere() {
        let a = App {
            path: String::new(),
            id: "ada.fx".into(),
            version: "0.2.1".into(),
            title: "FX".into(),
            description: "Currency rates".into(),
            kind: "script".into(),
            capabilities: Vec::new(),
        };
        let words = |w: &[&str]| w.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>();
        assert!(matches(&a, &words(&[])));
        assert!(matches(&a, &words(&["rates", "ada"])));
        assert!(!matches(&a, &words(&["rates", "weather"])));
        assert_eq!(
            row(&a, "ada", "https://github.com/ada/dreamer-apps"),
            "ada.fx                       0.2.1    unlisted  script   github.com/ada/dreamer-apps"
        );
    }
}
