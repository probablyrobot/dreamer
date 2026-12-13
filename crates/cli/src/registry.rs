//! The app registry: a git repository with one index file per app, and
//! what this machine does with it.
//!
//! ```text
//! apps/<namespace>/<name>.toml   one app: its owner, its tier, its versions
//! revoked.toml                   versions taken back, and why
//! catalog.json                   generated from the two: what a client reads
//! ```
//!
//! An index file names, for each version, the repository it is in, the
//! commit, the app's folder and the SHA-256 of the package made from that
//! folder. The registry holds no packages: an install fetches the commit
//! from its source and refuses a package whose hash is not the one
//! listed.
//!
//! `dream registry entry|check|build` are for the registry's side: making
//! an entry, checking a submission, and generating `catalog.json`. The
//! client's side is here too: fetching the registry with its history,
//! refusing a history that was rewritten or a list that lost a version,
//! installing by an entry, and holding what the registry marks malicious.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const USAGE: &str = "usage:
  dream registry entry URL[#REF] --app FOLDER --account NAME --account-id N [--host HOST] --into DIR
                                          write, or add a version to, an app's index file in the registry at DIR
  dream registry check DIR [--submitter NAME --submitter-id N] [--base REV] [FILE...]
                                          check the index files (the ones named, or all): the namespace is the
                                          owner's account, the name is not close to another, nothing listed
                                          before changed, and each new version's package has the hash given
  dream registry build DIR               write catalog.json from the index files and revoked.toml";

/// The name the registry has among the app repositories.
pub const NAME: &str = "registry";

const APPS: &str = "apps";
const REVOKED: &str = "revoked.toml";
const SERVED: &str = "catalog.json";
const FORMAT: u32 = 1;

/// What this machine keeps of the registry, in the state directory.
const STATE: &str = "app-registry.json";
/// Its history, as a bare repository beside it.
const HISTORY: &str = "app-registry.git";

/// The reason that holds an app; any other warns.
pub const MALICIOUS: &str = "malicious";

/// The owner of a `file://` source: a registry of repositories on this
/// machine or a shared disk, which no hosting account stands behind.
const LOCAL_HOST: &str = "local";

/// Whose hosting account a namespace is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Owner {
    pub(crate) host: String,
    pub(crate) account: String,
    /// The account's number at the host, which a rename does not change.
    pub(crate) account_id: u64,
}

/// One version of an app: where its files are, and their hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Release {
    pub(crate) version: String,
    pub(crate) source: String,
    #[serde(default)]
    pub(crate) path: String,
    pub(crate) commit: String,
    pub(crate) sha256: String,
}

fn listed() -> String {
    "listed".into()
}

/// An app's index file, and its entry in `catalog.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Entry {
    pub(crate) id: String,
    #[serde(default = "listed")]
    pub(crate) tier: String,
    pub(crate) title: String,
    #[serde(default)]
    pub(crate) description: String,
    pub(crate) kind: String,
    #[serde(default)]
    pub(crate) capabilities: Vec<String>,
    pub(crate) owner: Owner,
    #[serde(default)]
    pub(crate) versions: Vec<Release>,
}

impl Entry {
    /// The newest version listed.
    pub(crate) fn latest(&self) -> Option<&Release> {
        self.versions
            .iter()
            .max_by(|a, b| order(&a.version, &b.version))
    }
}

/// A version taken back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Revoked {
    pub(crate) id: String,
    /// One version; every version when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) version: Option<String>,
    /// One package; every package of the version when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) sha256: Option<String>,
    /// `malicious` holds the app; anything else warns.
    pub(crate) reason: String,
    #[serde(default)]
    pub(crate) note: String,
}

impl Revoked {
    fn covers(&self, id: &str, version: &str, sha256: &str) -> bool {
        self.id == id
            && self.version.as_deref().is_none_or(|v| v == version)
            && self.sha256.as_deref().is_none_or(|s| s == sha256)
    }

    fn malicious(&self) -> bool {
        self.reason == MALICIOUS
    }

    /// One line for a person: the reason and the registry's note.
    fn says(&self) -> String {
        let note = crate::gitapps::shown(self.note.trim());
        let reason = crate::gitapps::shown(&self.reason);
        if note.is_empty() {
            reason
        } else {
            format!("{reason}: {note}")
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RevokedFile {
    #[serde(default)]
    revoked: Vec<Revoked>,
}

/// `catalog.json`: everything a client reads, in one file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Served {
    pub(crate) format: u32,
    #[serde(default)]
    pub(crate) apps: Vec<Entry>,
    #[serde(default)]
    pub(crate) revoked: Vec<Revoked>,
}

/// Versions compared as numbers, part by part; a version with a
/// pre-release tag comes before the one without.
fn order(a: &str, b: &str) -> std::cmp::Ordering {
    let parts = |v: &str| {
        let (core, pre) = match v.split_once('-') {
            Some((c, p)) => (c, Some(p.to_owned())),
            None => (v, None),
        };
        let numbers: Vec<u64> = core.split('.').map(|n| n.parse().unwrap_or(0)).collect();
        (numbers, pre.is_none(), pre)
    };
    parts(a).cmp(&parts(b))
}

/// The host and the account of a source address: `github.com` and `ada`
/// for `https://github.com/ada/apps`. A `file://` address is `local`,
/// with no account.
fn hosted(source: &str) -> Result<(String, String), String> {
    if source.starts_with("file://") {
        return Ok((LOCAL_HOST.to_owned(), String::new()));
    }
    let rest = source
        .strip_prefix("https://")
        .ok_or(format!("{source}: a source is an https:// address"))?;
    let mut parts = rest.split('/');
    let host = parts.next().unwrap_or_default().to_ascii_lowercase();
    let account = parts.next().unwrap_or_default().to_ascii_lowercase();
    if host.is_empty() || account.is_empty() || parts.next().is_none_or(str::is_empty) {
        return Err(format!(
            "{source}: a source is https://HOST/ACCOUNT/REPOSITORY"
        ));
    }
    Ok((host, account))
}

/// `apps/<namespace>/<name>.toml` for `id`.
fn index_rel(id: &str) -> Result<String, String> {
    match id.split_once('.') {
        Some((ns, name)) if !ns.is_empty() && !name.is_empty() && !id.contains(['/', '\\']) => {
            Ok(format!("{APPS}/{ns}/{name}.toml"))
        }
        _ => Err(format!("`{id}` is not <namespace>.<name>")),
    }
}

fn quoted(s: &str) -> String {
    toml::Value::String(s.to_owned()).to_string()
}

/// An index file's text: written by hand, so its order is the same every
/// time and a change reads well in a pull request.
fn index_text(e: &Entry) -> String {
    let caps: Vec<String> = e.capabilities.iter().map(|c| quoted(c)).collect();
    let mut t = format!(
        "id = {}\ntier = {}\ntitle = {}\ndescription = {}\nkind = {}\ncapabilities = [{}]\n\n\
         [owner]\nhost = {}\naccount = {}\naccount_id = {}\n",
        quoted(&e.id),
        quoted(&e.tier),
        quoted(&e.title),
        quoted(&e.description),
        quoted(&e.kind),
        caps.join(", "),
        quoted(&e.owner.host),
        quoted(&e.owner.account),
        e.owner.account_id,
    );
    for r in &e.versions {
        t.push_str(&format!(
            "\n[[versions]]\nversion = {}\nsource = {}\npath = {}\ncommit = {}\nsha256 = {}\n",
            quoted(&r.version),
            quoted(&r.source),
            quoted(&r.path),
            quoted(&r.commit),
            quoted(&r.sha256),
        ));
    }
    t
}

fn read_entry(path: &Path) -> Result<Entry, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// Every index file under `dir`, by its path from `dir`.
fn entries(dir: &Path) -> Result<BTreeMap<String, Entry>, String> {
    let mut out = BTreeMap::new();
    let apps = dir.join(APPS);
    let list = |d: &Path| -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(d)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .collect();
        v.sort();
        v
    };
    for ns in list(&apps).into_iter().filter(|p| p.is_dir()) {
        for file in list(&ns) {
            if file.extension().and_then(|e| e.to_str()) != Some("toml") {
                continue;
            }
            let rel = file
                .strip_prefix(dir)
                .map_err(|e| e.to_string())?
                .to_string_lossy()
                .replace('\\', "/");
            out.insert(rel, read_entry(&file)?);
        }
    }
    Ok(out)
}

/// What a source has at a commit: the app's catalog entry and the hash of
/// its package. The commit must be the one asked for, in full.
fn at_source(
    source: &str,
    reference: &str,
    path: &str,
) -> Result<(String, crate::catalog::App, String), String> {
    let checkout = crate::gitapps::fetch(source, Some(reference))?;
    let dir = if path.is_empty() {
        checkout.dir.clone()
    } else {
        checkout.dir.join(path)
    };
    let manifest_path = dir.join(app_package::MANIFEST);
    let manifest = std::fs::read_to_string(&manifest_path)
        .map_err(|_| format!("{source} at {reference} has no app.toml in `{path}`"))?;
    app_model::manifest::Manifest::parse(&manifest)
        .map_err(|problems| format!("its app.toml is not valid: {}", problems.join("; ")))?;
    let app = crate::catalog::entry(path, &dir, &manifest).ok_or("its app.toml has no id")?;
    let packed = app_package::pack(&dir)?;
    Ok((checkout.rev.clone(), app, packed.sha256))
}

struct EntryArgs {
    spec: String,
    app: String,
    account: String,
    account_id: u64,
    host: Option<String>,
    into: PathBuf,
}

fn entry_args(args: &[String]) -> Result<EntryArgs, String> {
    let (mut spec, mut app, mut account, mut id, mut host, mut into) =
        (None, None, None, None, None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = || {
            it.next()
                .cloned()
                .ok_or(format!("{a} needs a value\n{USAGE}"))
        };
        match a.as_str() {
            "--app" => app = Some(value()?),
            "--account" => account = Some(value()?),
            "--account-id" => {
                id = Some(
                    value()?
                        .parse::<u64>()
                        .map_err(|_| "--account-id needs the account's number")?,
                );
            }
            "--host" => host = Some(value()?),
            "--into" => into = Some(PathBuf::from(value()?)),
            o if o.starts_with('-') => return Err(format!("unknown option {o}\n{USAGE}")),
            s if spec.is_none() => spec = Some(s.to_owned()),
            extra => return Err(format!("unexpected {extra}\n{USAGE}")),
        }
    }
    Ok(EntryArgs {
        spec: spec.ok_or(USAGE)?,
        app: app.unwrap_or_default(),
        account: account.ok_or(format!("--account is required\n{USAGE}"))?,
        account_id: id.ok_or(format!("--account-id is required\n{USAGE}"))?,
        host,
        into: into.ok_or(format!("--into is required\n{USAGE}"))?,
    })
}

/// `dream registry entry`: an app's index file, from what its source has.
fn entry(args: &[String]) -> Result<(), String> {
    let a = entry_args(args)?;
    let (source, reference) = crate::gitapps::address(&a.spec)?;
    let (commit, app, sha256) = at_source(&source, reference.as_deref().unwrap_or("HEAD"), &a.app)?;
    let rel = index_rel(&app.id)?;
    let file = a.into.join(&rel);
    let release = Release {
        version: app.version.clone(),
        source: source.clone(),
        path: a.app.clone(),
        commit,
        sha256,
    };
    let mut e = if file.is_file() {
        read_entry(&file)?
    } else {
        Entry {
            id: app.id.clone(),
            tier: listed(),
            title: String::new(),
            description: String::new(),
            kind: String::new(),
            capabilities: Vec::new(),
            owner: Owner {
                host: match a.host {
                    Some(h) => h,
                    None => hosted(&source)?.0,
                },
                account: a.account.clone(),
                account_id: a.account_id,
            },
            versions: Vec::new(),
        }
    };
    match e.versions.iter().find(|r| r.version == release.version) {
        Some(known) if *known == release => {
            println!("{} {} is listed already", e.id, release.version);
            return Ok(());
        }
        Some(_) => {
            return Err(format!(
                "{} {} is listed with another commit or package: a version that is listed never changes; raise `version` in app.toml",
                e.id, release.version
            ));
        }
        None => e.versions.push(release.clone()),
    }
    // The entry describes its newest version.
    if e.latest() == Some(&release) {
        e.title = app.title;
        e.description = app.description;
        e.kind = app.kind;
        e.capabilities = app.capabilities;
    }
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    std::fs::write(&file, index_text(&e)).map_err(|e| format!("{}: {e}", file.display()))?;
    println!(
        "{rel}: {} {} at {} (sha256 {})",
        e.id,
        release.version,
        crate::gitapps::short(&release.commit),
        release.sha256
    );
    Ok(())
}

/// The problems of one index file, `rel`, among `all` of them. `before`
/// is the file as the registry had it, when it did; `submitter` is who
/// proposes the change, when that is known.
fn problems(
    rel: &str,
    e: &Entry,
    all: &BTreeMap<String, Entry>,
    before: Option<&Entry>,
    submitter: Option<(&str, u64)>,
) -> Vec<String> {
    let mut out = Vec::new();
    match index_rel(&e.id) {
        Ok(want) if want == rel => {}
        Ok(want) => out.push(format!("{} belongs in {want}", e.id)),
        Err(why) => out.push(why),
    }
    let namespace = e.id.split('.').next().unwrap_or_default();
    let own = e.id.starts_with(crate::gitapps::OWN_NAMESPACE);
    if !own && namespace != e.owner.account.to_ascii_lowercase() {
        out.push(format!(
            "the namespace `{namespace}` is not the owner's account, `{}`: an id is <account>.<name>, in lowercase",
            e.owner.account
        ));
    }
    if !["official", "reviewed", "listed"].contains(&e.tier.as_str()) {
        out.push(format!(
            "tier `{}` is not official, reviewed or listed",
            e.tier
        ));
    }
    if e.tier == "official" && !own {
        out.push("only Dreamer's own apps are official".into());
    }
    if e.versions.is_empty() {
        out.push("it lists no version".into());
    }
    if let Some((who, number)) = submitter
        && (!who.eq_ignore_ascii_case(&e.owner.account) || number != e.owner.account_id)
    {
        out.push(format!(
            "it is submitted by {who} ({number}), and its owner is {} ({})",
            e.owner.account, e.owner.account_id
        ));
    }
    if let Some(was) = before {
        // The number, not the name: an account that was renamed keeps
        // its namespace, and one that took a freed name does not get it.
        if was.owner.account_id != e.owner.account_id || was.owner.host != e.owner.host {
            out.push(format!(
                "its owner was account {} at {}, and is now {} at {}",
                was.owner.account_id, was.owner.host, e.owner.account_id, e.owner.host
            ));
        }
        for r in &was.versions {
            if !e.versions.contains(r) {
                out.push(format!(
                    "{} was listed and is gone or changed: a version is taken back in {REVOKED}, never removed",
                    r.version
                ));
            }
        }
    } else {
        let others: BTreeSet<String> = all
            .values()
            .map(|o| o.id.clone())
            .filter(|id| id != &e.id)
            .collect();
        if let Some(other) = crate::verify::close_to(&e.id, &others) {
            out.push(format!(
                "its id is close to {other}, which is listed: choose a name that cannot be taken for it"
            ));
        }
    }
    let mut seen = BTreeSet::new();
    for r in &e.versions {
        if !seen.insert(&r.version) {
            out.push(format!("{} is listed twice", r.version));
        }
        if r.commit.len() != 40 || !r.commit.chars().all(|c| c.is_ascii_hexdigit()) {
            out.push(format!(
                "{}: `{}` is not a full commit",
                r.version, r.commit
            ));
        }
        if let Err(why) = crate::gitapps::own_name(&e.id, &r.source) {
            out.push(format!("{}: {why}", r.version));
        }
        match hosted(&r.source) {
            Err(why) => out.push(format!("{}: {why}", r.version)),
            Ok((host, account)) => {
                if host != e.owner.host.to_ascii_lowercase() {
                    out.push(format!(
                        "{}: its source is at {host}, and its owner's account is at {}",
                        r.version, e.owner.host
                    ));
                } else if !own
                    && host != LOCAL_HOST
                    && account != e.owner.account.to_ascii_lowercase()
                {
                    out.push(format!(
                        "{}: its source is {account}'s repository, not {}'s",
                        r.version, e.owner.account
                    ));
                }
            }
        }
    }
    out
}

/// The problems of the versions of `e` that `before` did not list, each
/// fetched from its source: the package there must be the one listed.
fn package_problems(e: &Entry, before: Option<&Entry>) -> Vec<String> {
    let mut out = Vec::new();
    let latest = e.latest().cloned();
    for r in &e.versions {
        if before.is_some_and(|b| b.versions.contains(r)) {
            continue;
        }
        match at_source(&r.source, &r.commit, &r.path) {
            Err(why) => out.push(format!("{}: {why}", r.version)),
            Ok((rev, app, sha256)) => {
                if rev != r.commit {
                    out.push(format!(
                        "{}: {} is not a commit of its source",
                        r.version, r.commit
                    ));
                }
                if app.id != e.id || app.version != r.version {
                    out.push(format!(
                        "{}: that commit has {} {} there",
                        r.version, app.id, app.version
                    ));
                }
                if sha256 != r.sha256 {
                    out.push(format!(
                        "{}: the package at that commit has sha256 {sha256}, not {}",
                        r.version, r.sha256
                    ));
                }
                if latest.as_ref() == Some(r)
                    && (app.title != e.title
                        || app.description != e.description
                        || app.kind != e.kind
                        || app.capabilities != e.capabilities)
                {
                    out.push(format!(
                        "its title, description, kind or capabilities are not those of {}: `dream registry entry` writes them",
                        r.version
                    ));
                }
            }
        }
    }
    out
}

/// `dream registry check`.
fn check(args: &[String]) -> Result<(), String> {
    let (mut dir, mut who, mut number, mut base, mut files) = (None, None, None, None, Vec::new());
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = || {
            it.next()
                .cloned()
                .ok_or(format!("{a} needs a value\n{USAGE}"))
        };
        match a.as_str() {
            "--submitter" => who = Some(value()?),
            "--submitter-id" => {
                number = Some(
                    value()?
                        .parse::<u64>()
                        .map_err(|_| "--submitter-id needs the account's number")?,
                );
            }
            "--base" => base = Some(value()?),
            o if o.starts_with('-') => return Err(format!("unknown option {o}\n{USAGE}")),
            d if dir.is_none() => dir = Some(PathBuf::from(d)),
            f => files.push(f.replace('\\', "/")),
        }
    }
    let dir = dir.ok_or(USAGE)?;
    let submitter = match (&who, number) {
        (Some(w), Some(n)) => Some((w.as_str(), n)),
        (None, None) => None,
        _ => return Err("--submitter and --submitter-id go together".into()),
    };
    let all = entries(&dir)?;
    for f in &files {
        if !all.contains_key(f) {
            return Err(format!(
                "{f} is not an index file of the registry at {}",
                dir.display()
            ));
        }
    }
    let mut failed = 0;
    for (rel, e) in all
        .iter()
        .filter(|(rel, _)| files.is_empty() || files.contains(rel))
    {
        // The file as the registry had it at the base, when it did.
        let before = base.as_ref().and_then(|b| {
            let text = crate::gitapps::run(&dir, &["show", &format!("{b}:{rel}")]).ok()?;
            toml::from_str::<Entry>(&text).ok()
        });
        let mut found = problems(rel, e, &all, before.as_ref(), submitter);
        if found.is_empty() {
            found = package_problems(e, before.as_ref());
        }
        if found.is_empty() {
            println!("ok      {rel}  {} ({} versions)", e.id, e.versions.len());
        } else {
            failed += 1;
            for p in found {
                println!("FAILED  {rel}  {p}");
            }
        }
    }
    read_revoked(&dir)?;
    if failed == 0 {
        Ok(())
    } else {
        Err(format!("{failed} index files do not pass"))
    }
}

fn read_revoked(dir: &Path) -> Result<Vec<Revoked>, String> {
    let path = dir.join(REVOKED);
    match std::fs::read_to_string(&path) {
        Ok(text) => toml::from_str::<RevokedFile>(&text)
            .map(|f| f.revoked)
            .map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// `dream registry build`.
fn build(args: &[String]) -> Result<(), String> {
    let [dir] = args else {
        return Err(USAGE.into());
    };
    let dir = Path::new(dir);
    let served = Served {
        format: FORMAT,
        apps: entries(dir)?.into_values().collect(),
        revoked: read_revoked(dir)?,
    };
    let path = dir.join(SERVED);
    let text = serde_json::to_string_pretty(&served).map_err(|e| e.to_string())?;
    std::fs::write(&path, format!("{text}\n")).map_err(|e| format!("{}: {e}", path.display()))?;
    println!(
        "{}: {} apps, {} revocations",
        path.display(),
        served.apps.len(),
        served.revoked.len()
    );
    Ok(())
}

pub fn run(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("entry") => entry(&args[1..]),
        Some("check") => check(&args[1..]),
        Some("build") => build(&args[1..]),
        _ => Err(USAGE.into()),
    }
}

/// What this machine has of the registry.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Held {
    pub(crate) url: String,
    /// The commit read.
    pub(crate) rev: String,
    /// When, in seconds since the epoch.
    pub(crate) at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) error: Option<String>,
    #[serde(default)]
    pub(crate) served: Served,
    /// Revocations already acted on here, so that an app the user
    /// released is not held again by the same one.
    #[serde(default)]
    applied: BTreeSet<String>,
}

fn state_path() -> PathBuf {
    platform::state_dir().join(STATE)
}

/// What is held of the registry at `url`; nothing when it is another's.
pub(crate) fn held(url: &str) -> Option<Held> {
    std::fs::read(state_path())
        .ok()
        .and_then(|b| serde_json::from_slice::<Held>(&b).ok())
        .filter(|h| h.url == url)
}

fn save(h: &Held) -> Result<(), String> {
    let path = state_path();
    let fail = |e: std::io::Error| format!("{}: {e}", path.display());
    // The state directory is the user's alone, as the daemon makes it.
    platform::private_dir(&platform::state_dir())?;
    let partial = path.with_extension("json.new");
    std::fs::write(&partial, serde_json::to_vec(h).map_err(|e| e.to_string())?)
        .and_then(|()| std::fs::rename(&partial, &path))
        .map_err(fail)
}

/// Why `new` may not replace `old`: a version that was listed is gone or
/// names another commit or package, or a revocation was withdrawn.
fn shrank(old: &Served, new: &Served) -> Option<String> {
    for was in &old.apps {
        let now = new.apps.iter().find(|a| a.id == was.id);
        for r in &was.versions {
            if !now.is_some_and(|a| a.versions.contains(r)) {
                return Some(format!(
                    "{} {} was listed and is now gone or changed",
                    was.id, r.version
                ));
            }
        }
        if let Some(now) = now
            && now.owner.account_id != was.owner.account_id
        {
            return Some(format!("{} has another owner", was.id));
        }
    }
    None
}

/// Fetch the registry at `url` with its history, and take its catalog
/// when it only grew. On a refusal what was held stays in force.
pub(crate) fn refresh(url: &str, now: u64) -> Result<usize, String> {
    let before = held(url);
    let fetched = fetch_served(url, before.as_ref());
    let mut h = before.unwrap_or_else(|| Held {
        url: url.to_owned(),
        ..Held::default()
    });
    h.at = now;
    match fetched {
        Ok((rev, served)) => {
            let n = served.apps.len();
            h.rev = rev;
            h.served = served;
            h.error = None;
            save(&h)?;
            Ok(n)
        }
        Err(why) => {
            h.error = Some(crate::gitapps::shown(&why));
            save(&h)?;
            Err(why)
        }
    }
}

fn fetch_served(url: &str, before: Option<&Held>) -> Result<(String, Served), String> {
    let history = platform::state_dir().join(HISTORY);
    // Another registry's history is no measure of this one's.
    if before.is_none() {
        let _ = std::fs::remove_dir_all(&history);
    }
    if !history.join("HEAD").is_file() {
        platform::private_dir(&platform::state_dir())?;
        std::fs::create_dir_all(&history).map_err(|e| format!("{}: {e}", history.display()))?;
        crate::gitapps::run(&history, &["init", "-q", "--bare"])?;
    }
    crate::gitapps::run(&history, &["fetch", "-q", "--no-tags", "--", url, "HEAD"])
        .map_err(|why| format!("{url} could not be fetched: {why}"))?;
    let rev = crate::gitapps::run(&history, &["rev-parse", "FETCH_HEAD"])?;
    let old = before.map(|b| b.rev.as_str()).filter(|r| !r.is_empty());
    if let Some(old) = old
        && crate::gitapps::run(&history, &["merge-base", "--is-ancestor", old, &rev]).is_err()
    {
        return Err(format!(
            "the registry's history was rewritten: {} is not built on {}, which this machine read before. What was read then stays in force; `dream app repo registry {url}` again takes the registry as it is now, once you know why",
            crate::gitapps::short(&rev),
            crate::gitapps::short(old)
        ));
    }
    let text = crate::gitapps::run(&history, &["show", &format!("{rev}:{SERVED}")])
        .map_err(|_| format!("{url} has no {SERVED}: it is not an app registry"))?;
    let served: Served =
        serde_json::from_str(&text).map_err(|e| format!("{url}: {SERVED}: {e}"))?;
    if served.format != FORMAT {
        return Err(format!(
            "{url}: {SERVED} is format {}, and this Dreamer reads format {FORMAT}",
            served.format
        ));
    }
    if let Some(b) = before
        && let Some(why) = shrank(&b.served, &served)
    {
        return Err(format!(
            "the registry lost what it listed: {why}. What was read before stays in force"
        ));
    }
    // Keep the commit reachable for the next comparison.
    let _ = crate::gitapps::run(&history, &["update-ref", "refs/heads/read", &rev]);
    Ok((rev, served))
}

/// Forget what was read of any registry: the next fetch starts anew.
pub(crate) fn forget() {
    let _ = std::fs::remove_file(state_path());
    let _ = std::fs::remove_dir_all(platform::state_dir().join(HISTORY));
}

/// The revocation that covers this package, a malicious one first.
pub(crate) fn revoked<'a>(
    served: &'a Served,
    id: &str,
    version: &str,
    sha256: &str,
) -> Option<&'a Revoked> {
    let mut all: Vec<&Revoked> = served
        .revoked
        .iter()
        .filter(|r| r.covers(id, version, sha256))
        .collect();
    all.sort_by_key(|r| !r.malicious());
    all.first().copied()
}

/// Act on the revocations of the registry at `url` for what is installed
/// here: an app marked malicious is held until the user releases it by
/// name, and any other is named with the reason. Each is acted on once.
/// The lines to show.
pub(crate) fn apply_revocations(url: &str, config: &Path) -> Vec<String> {
    let Some(mut h) = held(url) else {
        return Vec::new();
    };
    let reg = crate::installed::registry();
    let state = platform::state_dir();
    let mut lines = Vec::new();
    for (name, _) in crate::installed::installed(config) {
        let Some(now) = reg.installed(&name).last().cloned() else {
            continue;
        };
        let Some(r) = revoked(&h.served, &now.id, &now.version, &now.sha256) else {
            continue;
        };
        let key = format!("{name} {} {} {}", now.id, now.version, r.reason);
        if h.applied.contains(&key) {
            continue;
        }
        if r.malicious() {
            // Held as what arrives with an environment is: the daemon
            // stops it, and it does not start until it is approved. One
            // that could not be held is tried again at the next fetch.
            let waits = environment::arrival::held(
                &environment::arrival::waiting(config, &state),
                environment::arrival::Kind::App,
                &name,
            );
            if !waits && let Err(why) = environment::arrival::revoke(config, &state, &name) {
                lines.push(format!(
                    "warning: the registry took back {} {}, installed as {name} ({}), and it could not be held: {why}",
                    now.id,
                    now.version,
                    r.says()
                ));
                continue;
            }
            h.applied.insert(key);
            lines.push(format!(
                "held {name}: the registry took back {} {} ({}). It does not run until you release it: `dream env approve {name}`",
                now.id,
                now.version,
                r.says()
            ));
        } else {
            h.applied.insert(key);
            lines.push(format!(
                "warning: the registry took back {} {}, installed as {name} ({})",
                now.id,
                now.version,
                r.says()
            ));
        }
    }
    let _ = save(&h);
    lines
}

/// Install `release` of `entry` from the registry at `url`: the commit is
/// fetched from its source, and a package that is not the one listed is
/// refused before anything is asked.
pub(crate) fn install(
    url: &str,
    entry: &Entry,
    release: &Release,
    name: Option<String>,
    yes: bool,
) -> Result<(), String> {
    let served = held(url).map(|h| h.served).unwrap_or_default();
    let taken_back = revoked(&served, &entry.id, &release.version, &release.sha256);
    if let Some(r) = taken_back.filter(|r| r.malicious()) {
        return Err(format!(
            "{} {} was taken back by the registry ({}): nothing was installed",
            entry.id,
            release.version,
            r.says()
        ));
    }
    let checkout = crate::gitapps::fetch(&release.source, Some(&release.commit))?;
    let dir = if release.path.is_empty() {
        checkout.dir.clone()
    } else {
        checkout.dir.join(&release.path)
    };
    let manifest = crate::gitapps::manifest_in(&dir)?;
    let packed = app_package::pack(&dir)?;
    if checkout.rev != release.commit || packed.sha256 != release.sha256 {
        return Err(format!(
            "{} {}: the package at {} of {} has sha256 {}, and the registry lists {}. It is not the package that was listed: nothing was installed",
            entry.id,
            release.version,
            crate::gitapps::short(&checkout.rev),
            release.source,
            packed.sha256,
            release.sha256
        ));
    }
    crate::gitapps::own_name(&entry.id, &release.source)?;
    println!(
        "{} {}  {}  by its entry in the registry at {url}\n  {} at {}\n{}\n{}",
        entry.id,
        release.version,
        tier_name(&entry.tier),
        release.source,
        crate::gitapps::short(&release.commit),
        crate::gitapps::asks(&manifest),
        crate::verify::summary(&dir)
    );
    if let Some(r) = taken_back {
        println!(
            "      warning   the registry took this version back ({})",
            r.says()
        );
    }
    crate::gitapps::agree("Install it?", yes)?;
    let origin = app_registry::Origin {
        url: release.source.clone(),
        rev: release.commit.clone(),
        path: release.path.clone(),
        follows: Some(release.commit.clone()),
        registry: Some(url.to_owned()),
    };
    let ready = crate::build::prepare(&dir.display().to_string())
        .map_err(|e| format!("it does not pass the check:\n{e}"))?;
    crate::gitapps::take(&ready, name, origin)?;
    crate::build::say(
        "`dream app update` takes a newer version when the registry lists one".to_owned(),
    );
    Ok(())
}

/// A tier as a row shows it; one this Dreamer does not know is `listed`.
pub(crate) fn tier_name(tier: &str) -> &'static str {
    match tier {
        "official" => "official",
        "reviewed" => "reviewed",
        _ => "listed",
    }
}

/// The version of `id` the registry at `url` lists that is newer than
/// `version`, when there is one.
pub(crate) fn newer(url: &str, id: &str, version: &str) -> Option<Release> {
    let h = held(url)?;
    let e = h.served.apps.iter().find(|a| a.id == id)?;
    let latest = e.latest()?;
    (order(&latest.version, version) == std::cmp::Ordering::Greater
        && revoked(&h.served, id, &latest.version, &latest.sha256).is_none())
    .then(|| latest.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(version: &str, source: &str) -> Release {
        Release {
            version: version.into(),
            source: source.into(),
            path: "fx".into(),
            commit: "a".repeat(40),
            sha256: "b".repeat(64),
        }
    }

    fn app(id: &str, account: &str, number: u64, source: &str) -> Entry {
        Entry {
            id: id.into(),
            tier: listed(),
            title: "FX".into(),
            description: "Rates".into(),
            kind: "script".into(),
            capabilities: vec!["net.fetch".into()],
            owner: Owner {
                host: "github.com".into(),
                account: account.into(),
                account_id: number,
            },
            versions: vec![release("0.1.0", source)],
        }
    }

    #[test]
    fn an_index_file_reads_back_as_it_was_written() {
        let e = app("ada.fx", "Ada", 7, "https://github.com/ada/apps");
        let back: Entry = toml::from_str(&index_text(&e)).expect("toml");
        assert_eq!(back, e);
        assert_eq!(index_rel("ada.fx").as_deref(), Ok("apps/ada/fx.toml"));
        assert!(index_rel("fx").is_err() && index_rel("a/b.c").is_err());
    }

    #[test]
    fn a_submission_is_bound_to_its_account_and_never_rewrites_what_was_listed() {
        let good = app("ada.fx", "Ada", 7, "https://github.com/ada/apps");
        let all: BTreeMap<String, Entry> = [
            ("apps/ada/fx.toml".to_owned(), good.clone()),
            (
                "apps/bob/weather.toml".to_owned(),
                app("bob.weather", "bob", 9, "https://github.com/bob/w"),
            ),
        ]
        .into();
        let of = |e: &Entry, before: Option<&Entry>, who: Option<(&str, u64)>| {
            problems(&index_rel(&e.id).unwrap_or_default(), e, &all, before, who).join("\n")
        };
        assert_eq!(of(&good, None, Some(("ada", 7))), "");
        // Someone else's namespace, someone else's repository, another submitter.
        let mut e = app("bob.fx", "Ada", 7, "https://github.com/ada/apps");
        assert!(of(&e, None, None).contains("namespace `bob` is not the owner's account"));
        e = app("ada.fx", "Ada", 7, "https://github.com/mallory/apps");
        assert!(of(&e, None, None).contains("mallory's repository, not Ada's"));
        assert!(of(&good, None, Some(("mallory", 3))).contains("submitted by mallory (3)"));
        // The same name on another account number is another owner.
        assert!(of(&good, None, Some(("ada", 8))).contains("its owner is Ada (7)"));
        let mut taken = good.clone();
        taken.owner.account_id = 8;
        assert!(of(&taken, Some(&good), None).contains("its owner was account 7"));
        // A name close to one that is listed, and Dreamer's own names.
        e = app("bob.weathr", "bob", 9, "https://github.com/bob/w");
        assert!(of(&e, None, None).contains("close to bob.weather"));
        e = app("dreamer.usage", "ada", 7, "https://github.com/ada/apps");
        assert!(
            of(&e, None, None).contains("Dreamer's own"),
            "{}",
            of(&e, None, None)
        );
        e = good.clone();
        e.tier = "official".into();
        assert!(of(&e, None, None).contains("only Dreamer's own apps are official"));
        // What was listed stays as it was.
        let mut changed = good.clone();
        changed.versions[0].sha256 = "c".repeat(64);
        assert!(
            of(&changed, Some(&good), None).contains("0.1.0 was listed and is gone or changed")
        );
        let mut grown = good.clone();
        grown
            .versions
            .push(release("0.2.0", "https://github.com/ada/apps"));
        assert_eq!(of(&grown, Some(&good), Some(("ada", 7))), "");
    }

    #[test]
    fn a_catalog_may_grow_and_a_revocation_covers_what_it_names() {
        let one = app("ada.fx", "ada", 7, "https://github.com/ada/apps");
        let mut two = one.clone();
        two.versions
            .push(release("0.10.0", "https://github.com/ada/apps"));
        two.versions
            .push(release("0.9.0", "https://github.com/ada/apps"));
        assert_eq!(two.latest().map(|r| r.version.as_str()), Some("0.10.0"));
        assert_eq!(order("1.0.0-rc.1", "1.0.0"), std::cmp::Ordering::Less);
        let served = |apps: Vec<Entry>, revoked: Vec<Revoked>| Served {
            format: FORMAT,
            apps,
            revoked,
        };
        let old = served(vec![one.clone()], vec![]);
        assert_eq!(shrank(&old, &served(vec![two.clone()], vec![])), None);
        assert!(shrank(&served(vec![two], vec![]), &old).is_some());
        assert!(shrank(&old, &served(vec![], vec![])).is_some());
        let r = |version: Option<&str>, reason: &str| Revoked {
            id: "ada.fx".into(),
            version: version.map(str::to_owned),
            sha256: None,
            reason: reason.into(),
            note: "sends tokens away\u{1b}[2J".into(),
        };
        let s = served(
            vec![one],
            vec![r(Some("0.2.0"), "broken"), r(None, MALICIOUS)],
        );
        let hit = revoked(&s, "ada.fx", "0.2.0", "x").expect("covered");
        assert!(hit.malicious(), "the malicious one is the one that counts");
        assert!(!hit.says().contains('\u{1b}'));
        assert!(revoked(&s, "ada.other", "0.2.0", "x").is_none());
    }
}
