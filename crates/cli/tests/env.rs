//! `dream env` on a private configuration directory. git runs with no
//! global or system configuration and an explicit identity, so nothing
//! here reads or changes the user's git setup.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

mod support;

const DREAM: &str = env!("CARGO_BIN_EXE_dream");

struct Env {
    root: PathBuf,
}

impl Env {
    fn new(name: &str) -> Env {
        let root = PathBuf::from(format!("/tmp/drm-env-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("config")).expect("root");
        std::fs::create_dir_all(root.join("home")).expect("home");
        Env { root }
    }

    fn config(&self) -> PathBuf {
        self.root.join("config")
    }

    fn isolate(&self, c: &mut Command) {
        c.env("HOME", self.root.join("home"))
            .env("XDG_CONFIG_HOME", self.root.join("home/.config"))
            .env("DREAMER_CONFIG_DIR", self.config())
            .env("DREAMER_STATE_DIR", self.root.join("state"))
            .env("DREAMER_DATA_DIR", self.root.join("data"))
            .env("DREAMER_RUNTIME_DIR", self.root.join("rt"))
            .env("DREAMER_FORBID_DEFAULT_TMUX", "1")
            // Dreamer's own app repository, for the catalog: a folder of
            // the test's, never the network.
            .env(
                "DREAMER_OFFICIAL_APPS",
                format!("file://{}", self.root.join("official").display()),
            )
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
            .env("USER", "tester");
    }

    fn dream(&self, args: &[&str]) -> Output {
        let mut c = Command::new(DREAM);
        c.args(args);
        self.isolate(&mut c);
        c.output().expect("dream")
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.dream(args);
        assert!(
            out.status.success(),
            "dream {args:?} failed:\n{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn fails(&self, args: &[&str]) -> String {
        let out = self.dream(args);
        assert!(
            !out.status.success(),
            "dream {args:?} should have failed:\n{}",
            String::from_utf8_lossy(&out.stdout)
        );
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    }

    /// git in `dir`, isolated like `dream`.
    fn git(&self, dir: &Path, args: &[&str]) -> String {
        let mut c = Command::new("git");
        c.arg("-C").arg(dir).args(args);
        self.isolate(&mut c);
        let out = c.output().expect("git");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn write(&self, rel: &str, text: &str) {
        let p = self.config().join(rel);
        std::fs::create_dir_all(p.parent().expect("parent")).expect("dir");
        std::fs::write(p, text).expect("write");
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        // A test that started a daemon stops it.
        if self.root.join("rt").exists() {
            let _ = self.dream(&["shutdown"]);
        }
        support::remove_root(&self.root);
    }
}

const WORKSPACE: &str = "version: 1\nwindows:\n  - name: main\n    layout:\n      shell: true\n";

#[test]
fn init_edit_status_save_log_diff() {
    let e = Env::new("cycle");
    e.write("dreamer.yaml", "font:\n  size: 14\n");
    e.write("hosts.yaml", "hosts: []\n");
    e.write("memory/note.md", "private\n");

    let out = e.ok(&["env", "init"]);
    assert!(out.contains("is now an environment"), "{out}");
    let env_toml = std::fs::read_to_string(e.config().join("env.toml")).expect("env.toml");
    assert!(env_toml.contains("name = \"tester\""), "{env_toml}");
    let tracked = e.git(&e.config(), &["ls-files"]);
    assert!(
        tracked.contains("dreamer.yaml") && tracked.contains("env.toml"),
        "{tracked}"
    );
    assert!(
        !tracked.contains("hosts.yaml") && !tracked.contains("memory/"),
        "private files are never saved:\n{tracked}"
    );
    // Again: nothing to do.
    assert!(e.ok(&["env", "init"]).contains("already an environment"));

    assert!(
        e.ok(&["env", "status"])
            .contains("no changes since the last save")
    );
    e.write("dreamer.yaml", "font:\n  size: 15\n");
    e.write("workspaces/dev.yaml", WORKSPACE);
    let status = e.ok(&["env", "status"]);
    assert!(
        status.contains("settings") && status.contains("~ dreamer.yaml"),
        "{status}"
    );
    assert!(
        status.contains("+ workspaces/dev.yaml") && status.contains("validates"),
        "{status}"
    );
    let json: serde_json::Value =
        serde_json::from_str(&e.ok(&["env", "status", "--json"])).expect("json");
    assert_eq!(json["valid"], true);
    assert_eq!(json["changes"].as_array().map(Vec::len), Some(2), "{json}");

    let diff = e.ok(&["env", "diff"]);
    assert!(
        diff.contains("~ dreamer.yaml") && diff.contains("+ workspaces/dev.yaml"),
        "{diff}"
    );
    let patch = e.ok(&["env", "diff", "--patch"]);
    assert!(
        patch.contains("+  size: 15") && patch.contains("+windows:"),
        "{patch}"
    );

    let saved = e.ok(&["env", "save"]);
    assert!(
        saved.contains("settings; workspace dev"),
        "generated message: {saved}"
    );
    assert!(e.ok(&["env", "save"]).contains("nothing changed"));

    e.write("themes/mine.toml", "x");
    e.fails(&["env", "save"]);
    std::fs::remove_file(e.config().join("themes/mine.toml")).expect("rm");
    e.write("workspaces/dev.yaml", "windows: [\n");
    let refused = e.fails(&["env", "save", "-m", "broken"]);
    assert!(
        refused.contains("does not validate") && refused.contains("dev.yaml"),
        "{refused}"
    );
    assert!(
        e.ok(&["env", "save", "-m", "broken on purpose", "--force"])
            .contains("saved")
    );

    let log = e.ok(&["env", "log"]);
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines.len(), 3, "{log}");
    assert!(lines[0].ends_with("broken on purpose"), "{log}");
    assert!(lines[2].ends_with("Start the environment"), "{log}");
    let first = lines[2].split_whitespace().next().expect("rev");
    let since = e.ok(&["env", "diff", first]);
    assert!(
        since.contains("dreamer.yaml") && since.contains("workspaces/dev.yaml"),
        "{since}"
    );
    let parsed: serde_json::Value =
        serde_json::from_str(&e.ok(&["env", "log", "-n", "1", "--json"])).expect("json");
    assert_eq!(parsed.as_array().map(Vec::len), Some(1));
    assert!(e.fails(&["env", "diff", "nope"]).contains("not a save"));
}

#[test]
fn an_existing_repository_is_adopted_with_its_history() {
    let e = Env::new("adopt");
    e.write("dreamer.yaml", "font:\n  size: 13\n");
    e.write(".gitignore", "secret.txt\n");
    e.git(&e.config(), &["init", "-q", "-b", "trunk"]);
    e.git(&e.config(), &["add", "-A"]);
    e.git(&e.config(), &["commit", "-q", "-m", "mine"]);
    e.write("themes/wip.toml", "unsaved work");

    let out = e.ok(&["env", "init", "--name", "laptop"]);
    assert!(out.contains("adopted"), "{out}");
    let log = e.git(&e.config(), &["log", "--format=%s"]);
    assert_eq!(
        log.lines().collect::<Vec<_>>(),
        ["Version this directory as a Dreamer environment", "mine"],
        "history kept, one commit added"
    );
    let ignore = std::fs::read_to_string(e.config().join(".gitignore")).expect("ignore");
    assert!(
        ignore.starts_with("secret.txt\n") && ignore.contains("/hosts.yaml"),
        "{ignore}"
    );
    let status = e.ok(&["env", "status"]);
    assert!(
        status.contains("on trunk") && status.contains("+ themes/wip.toml"),
        "the user's work is left alone: {status}"
    );
}

#[test]
fn a_directory_inside_another_repository_needs_nested() {
    let e = Env::new("nested");
    e.git(&e.root, &["init", "-q"]);
    let refused = e.fails(&["env", "init"]);
    assert!(refused.contains("--nested"), "{refused}");
    assert!(!e.config().join("env.toml").exists(), "nothing written");
    assert!(
        e.ok(&["env", "init", "--nested"])
            .contains("now an environment")
    );
    assert!(e.config().join(".git").exists());
}

#[test]
fn a_merge_in_progress_or_a_detached_head_stops_a_save() {
    let e = Env::new("blocked");
    e.ok(&["env", "init"]);
    let head = e.git(&e.config(), &["rev-parse", "HEAD"]);
    e.git(&e.config(), &["checkout", "-q", head.trim()]);
    e.write("dreamer.yaml", "font:\n  size: 15\n");
    let detached = e.fails(&["env", "save"]);
    assert!(detached.contains("detached"), "{detached}");
    e.git(&e.config(), &["checkout", "-q", "main"]);
    let git_dir = e.config().join(".git");
    std::fs::write(git_dir.join("MERGE_HEAD"), head).expect("merge head");
    let merging = e.fails(&["env", "save"]);
    assert!(merging.contains("merge is under way"), "{merging}");
    std::fs::remove_file(git_dir.join("MERGE_HEAD")).expect("rm");
    assert!(e.ok(&["env", "save"]).contains("saved"));
}

#[test]
fn commands_before_init_say_how_to_start() {
    let e = Env::new("fresh");
    let out = e.fails(&["env", "status"]);
    assert!(out.contains("dream env init"), "{out}");
}

#[test]
fn restore_brings_back_an_earlier_save_and_can_be_undone() {
    let e = Env::new("restore");
    e.write("dreamer.yaml", "font:\n  size: 14\n");
    e.write("workspaces/old.yaml", WORKSPACE);
    e.write("hosts.yaml", "hosts: []\n");
    e.ok(&["env", "init"]);
    let first = e.git(&e.config(), &["rev-parse", "--short", "HEAD"]);
    let first = first.trim();

    e.write("dreamer.yaml", "font:\n  size: 18\n");
    std::fs::remove_file(e.config().join("workspaces/old.yaml")).expect("rm");
    e.write("workspaces/new.yaml", WORKSPACE);
    e.ok(&["env", "save", "-m", "bigger font"]);
    e.write("dreamer.yaml", "font:\n  size: 20\n");
    let private = "hosts:\n  - name: secret-box\n";
    e.write("hosts.yaml", private);

    let dry = e.ok(&["env", "restore", first, "--dry-run"]);
    assert!(
        dry.contains("~ dreamer.yaml") && dry.contains("+ workspaces/old.yaml"),
        "{dry}"
    );
    assert!(
        std::fs::read_to_string(e.config().join("dreamer.yaml"))
            .expect("read")
            .contains("20"),
        "a dry run changes nothing"
    );

    let out = e.ok(&["env", "restore", first]);
    assert!(out.contains("saved what was there first"), "{out}");
    let settings = std::fs::read_to_string(e.config().join("dreamer.yaml")).expect("read");
    assert!(settings.contains("size: 14"), "{settings}");
    assert!(
        e.config().join("workspaces/old.yaml").exists(),
        "a removed file comes back"
    );
    assert!(
        !e.config().join("workspaces/new.yaml").exists(),
        "a file the save lacks goes"
    );
    assert_eq!(
        std::fs::read_to_string(e.config().join("hosts.yaml")).expect("hosts"),
        private,
        "ignored files are never touched"
    );
    let log = e.ok(&["env", "log"]);
    let lines: Vec<&str> = log.lines().collect();
    assert!(lines[0].contains(&format!("Restore {first}")), "{log}");
    assert!(
        lines[1].contains(&format!("Before restoring {first}")),
        "{log}"
    );
    assert_eq!(
        lines.len(),
        4,
        "history is added to, never rewritten:\n{log}"
    );

    // Undo: restore the save made before.
    let before = lines[1].split_whitespace().next().expect("rev");
    e.ok(&["env", "restore", before]);
    let settings = std::fs::read_to_string(e.config().join("dreamer.yaml")).expect("read");
    assert!(settings.contains("size: 20"), "undone: {settings}");
    assert!(e.config().join("workspaces/new.yaml").exists());
}

#[test]
fn restore_refuses_an_unknown_or_invalid_save_and_changes_nothing() {
    let e = Env::new("restore-bad");
    e.write("dreamer.yaml", "font:\n  size: 14\n");
    e.ok(&["env", "init"]);
    e.write("workspaces/dev.yaml", "windows: [\n");
    e.ok(&["env", "save", "-m", "broken", "--force"]);
    let broken = e.git(&e.config(), &["rev-parse", "--short", "HEAD"]);
    e.write("workspaces/dev.yaml", WORKSPACE);
    e.ok(&["env", "save", "-m", "fixed"]);
    e.write("dreamer.yaml", "font:\n  size: 16\n");

    let head = e.git(&e.config(), &["rev-parse", "HEAD"]);
    let refused = e.fails(&["env", "restore", broken.trim()]);
    assert!(
        refused.contains("does not validate") && refused.contains("workspaces/dev.yaml"),
        "{refused}"
    );
    assert!(e.fails(&["env", "restore", "nope"]).contains("not a save"));
    assert_eq!(
        e.git(&e.config(), &["rev-parse", "HEAD"]),
        head,
        "nothing saved"
    );
    assert!(
        std::fs::read_to_string(e.config().join("dreamer.yaml"))
            .expect("read")
            .contains("16"),
        "unsaved work untouched"
    );
    let siblings: Vec<String> = std::fs::read_dir(&e.root)
        .expect("root")
        .flatten()
        .map(|d| d.file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains("restore"))
        .collect();
    assert!(
        siblings.is_empty(),
        "the scratch copy is removed: {siblings:?}"
    );
}

const APP: &str = r#"schema_version = 1
id = "local.windows"
version = "0.1.0"
title = "Windows"
capabilities = ["tmux.topology"]

[data.windows]
method = "tmux.topology"
path = "windows"
events = ["tmux.topology"]

[view]
type = "table"
source = "windows"
row_key = "id"
columns = ["id", "name"]
"#;

/// An environment an earlier Dreamer saved with `apps/` in it: the first
/// run records each app, saves its package, and stops versioning the
/// unpacked folders, in one save that leaves the user's own changes alone.
#[test]
fn an_environment_that_versioned_apps_now_versions_their_packages() {
    let e = Env::new("apps-migrate");
    e.ok(&["env", "init"]);
    let ignore = std::fs::read_to_string(e.config().join(".gitignore")).expect("ignore");
    let earlier: String = ignore
        .lines()
        .filter(|l| *l != "/apps/")
        .map(|l| format!("{l}\n"))
        .collect();
    e.write(".gitignore", &earlier);
    e.write("apps/local.windows/app.toml", APP);
    e.git(&e.config(), &["add", "-A"]);
    e.git(
        &e.config(),
        &["commit", "-q", "-m", "Saved by an earlier Dreamer"],
    );
    e.write("dreamer.yaml", "font:\n  size: 15\n");

    let out = e.ok(&["app", "sync"]);
    assert!(out.contains("recorded local.windows"), "{out}");
    let saved = e.git(&e.config(), &["show", "--name-status", "--format=", "HEAD"]);
    for line in [
        "M\t.gitignore",
        "D\tapps/local.windows/app.toml",
        "A\tpackages/local.windows.dreamerapp",
    ] {
        assert!(saved.lines().any(|l| l == line), "{line} in {saved}");
    }
    assert!(!saved.contains("dreamer.yaml"), "{saved}");
    assert!(e.config().join("apps/local.windows/app.toml").is_file());
    assert!(e.git(&e.config(), &["ls-files", "apps"]).trim().is_empty());
    let status = e.ok(&["env", "status"]);
    assert!(
        status.contains("+ dreamer.yaml") && !status.contains("ignore list keeps them out"),
        "{status}"
    );

    // A hand edit to the unpacked app is reported, though not versioned.
    e.write(
        "apps/local.windows/app.toml",
        &APP.replace("0.1.0", "0.1.1"),
    );
    let status = e.ok(&["env", "status"]);
    assert!(
        status.contains("differ from their package") && status.contains("local.windows"),
        "{status}"
    );
    // A second run has nothing to record.
    let out = e.ok(&["app", "sync"]);
    assert!(!out.contains("recorded"), "{out}");
}

#[test]
fn an_app_install_saves_only_itself_and_never_fails_because_of_git() {
    let e = Env::new("autosave");
    e.ok(&["env", "init"]);
    let pkg = e.root.join("windows");
    std::fs::create_dir_all(&pkg).expect("pkg");
    std::fs::write(pkg.join("app.toml"), APP).expect("manifest");
    let pkg = pkg.display().to_string();

    // A hand edit in progress is never swept into an automatic save.
    e.write("dreamer.yaml", "font:\n  size: 15\n");
    let out = e.ok(&["app", "install", &pkg]);
    assert!(out.contains("environment saved"), "{out}");
    let log = e.ok(&["env", "log", "-n", "1"]);
    assert!(
        log.contains("Install app local.windows 0.1.0") && log.contains("(automatic)"),
        "{log}"
    );
    let saved = e.git(&e.config(), &["show", "--name-only", "--format=", "HEAD"]);
    assert_eq!(
        saved.trim(),
        "env.lock\npackages/local.windows.dreamerapp",
        "only the app's package, and the lock that names it: {saved}"
    );
    let status = e.ok(&["env", "status"]);
    assert!(
        status.contains("+ dreamer.yaml"),
        "hand edit left alone: {status}"
    );

    // Turned off: nothing is saved.
    e.write("dreamer.yaml", "env:\n  autosave: false\n");
    e.ok(&["env", "save", "-m", "no autosave"]);
    std::fs::write(
        e.root.join("windows/app.toml"),
        APP.replace("0.1.0", "0.2.0"),
    )
    .expect("update");
    let out = e.ok(&["app", "install", &pkg]);
    assert!(!out.contains("environment saved"), "{out}");
    assert!(e.ok(&["env", "log", "-n", "1"]).contains("no autosave"));

    // On again, but git cannot save (a merge under way): the install
    // still works and says why the environment was not saved.
    e.write("dreamer.yaml", "font:\n  size: 15\n");
    e.ok(&["env", "save", "-m", "autosave back on"]);
    let head = e.git(&e.config(), &["rev-parse", "HEAD"]);
    std::fs::write(e.config().join(".git/MERGE_HEAD"), head).expect("merge head");
    std::fs::write(
        e.root.join("windows/app.toml"),
        APP.replace("0.1.0", "0.3.0"),
    )
    .expect("update");
    let out = e.dream(&["app", "install", &pkg]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "the install does not fail: {err}");
    assert!(err.contains("the environment was not saved"), "{err}");
}

#[test]
fn apps_install_from_a_git_repository_and_update_from_it() {
    let e = Env::new("gitapps");
    e.ok(&["env", "init"]);
    // A repository of two apps, one of them two folders down.
    let repo = e.root.join("shared");
    let app = |id: &str, version: &str, title: &str| {
        APP.replace("local.windows", id)
            .replace("0.1.0", version)
            .replace("\"Windows\"", &format!("\"{title}\""))
    };
    let put = |rel: &str, text: &str| {
        let p = repo.join(rel);
        std::fs::create_dir_all(p.parent().expect("parent")).expect("dir");
        std::fs::write(p, text).expect("write");
    };
    put("windows/app.toml", &app("me.windows", "0.1.0", "Windows"));
    put("tools/panes/app.toml", &app("me.panes", "0.1.0", "Panes"));
    put("README.md", "Two apps.\n");
    e.git(&repo, &["init", "-q", "-b", "main"]);
    let commit = |message: &str| {
        e.git(&repo, &["add", "-A"]);
        e.git(&repo, &["commit", "-q", "-m", message]);
        e.git(&repo, &["rev-parse", "HEAD"]).trim().to_owned()
    };
    let first = commit("Two apps");
    let url = format!("file://{}", repo.display());

    // Several apps: none is guessed at.
    let why = e.fails(&["app", "install", &url]);
    assert!(
        why.contains("--app NAME") && why.contains("me.windows") && why.contains("tools/panes/"),
        "{why}"
    );
    // With no terminal to ask on, what it asks for is listed and nothing
    // is installed without --yes.
    let why = e.fails(&["app", "install", &url, "--app", "windows"]);
    assert!(
        why.contains("may call  tmux.topology") && why.contains("--yes"),
        "{why}"
    );
    assert!(!e.ok(&["app", "list"]).contains("me.windows"));

    let out = e.ok(&["app", "install", &url, "--app", "windows", "--yes"]);
    assert!(
        out.contains("installed me.windows 0.1.0 as me.windows")
            && out.contains("environment saved"),
        "{out}"
    );
    let source = format!("git+{url}#{first}");
    let versions = e.ok(&["app", "versions", "me.windows"]);
    assert!(
        versions.contains("installed") && versions.contains(&format!("from {source}")),
        "{versions}"
    );
    let lock = std::fs::read_to_string(e.config().join("env.lock")).expect("lock");
    assert!(lock.contains(&format!("\"source\":\"{source}\"")), "{lock}");
    assert!(
        e.ok(&["app", "update"])
            .contains("me.windows 0.1.0 is up to date")
    );

    // The repository moves on: update says what would change, then takes it.
    put("windows/app.toml", &app("me.windows", "0.2.0", "Windows"));
    let second = commit("Windows 0.2.0");
    let dry = e.ok(&["app", "update", "--dry-run"]);
    assert!(dry.contains("me.windows  0.1.0 to 0.2.0"), "{dry}");
    assert!(
        dry.contains("asks for the same as the version installed"),
        "{dry}"
    );
    assert!(e.fails(&["app", "update"]).contains("--yes"));
    assert!(
        e.ok(&["app", "info", "me.windows"])
            .contains("me.windows 0.1.0")
    );
    let out = e.ok(&["app", "update", "--yes"]);
    assert!(out.contains("installed me.windows 0.2.0"), "{out}");
    let versions = e.ok(&["app", "versions", "me.windows"]);
    assert!(
        versions.contains(&format!("from git+{url}#{second}")),
        "{versions}"
    );
    // What was installed before is still here to go back to.
    assert!(
        e.ok(&["app", "rollback", "me.windows"])
            .contains("back to 0.1.0")
    );
    assert!(
        e.ok(&["app", "update", "--yes"])
            .contains("installed me.windows 0.2.0")
    );

    // A version names one set of files, in a repository too.
    put("windows/app.toml", &app("me.windows", "0.2.0", "Other"));
    commit("Changed without a new version");
    let why = e.fails(&["app", "update", "--yes"]);
    assert!(why.contains("without raising `version`"), "{why}");

    // One commit, by its hash, and an app by its id: it stays there.
    let pinned = format!("{url}#{first}");
    let out = e.ok(&["app", "install", &pinned, "--app", "me.panes", "--yes"]);
    assert!(out.contains("installed me.panes 0.1.0"), "{out}");
    put("tools/panes/app.toml", &app("me.panes", "0.3.0", "Panes"));
    commit("Panes 0.3.0");
    assert!(
        e.ok(&["app", "update", "me.panes"])
            .contains("me.panes 0.1.0 is up to date")
    );

    // An app from a folder follows nothing.
    let pkg = e.root.join("mine");
    std::fs::create_dir_all(&pkg).expect("pkg");
    std::fs::write(pkg.join("app.toml"), APP).expect("manifest");
    e.ok(&["app", "install", &pkg.display().to_string()]);
    let why = e.fails(&["app", "update", "local.windows"]);
    assert!(why.contains("not installed from a repository"), "{why}");
    // The same files installed again from a repository follow it from
    // then on, though nothing about the app changed.
    put("mine/app.toml", APP);
    commit("The app that was a folder");
    e.ok(&["app", "install", &url, "--app", "mine", "--yes"]);
    assert!(
        e.ok(&["app", "update", "local.windows"])
            .contains("local.windows 0.1.0 is up to date")
    );
    // The flags of a repository mean nothing for a folder.
    let why = e.fails(&["app", "install", &pkg.display().to_string(), "--all"]);
    assert!(why.contains("git repository"), "{why}");

    // The lock says where each app is followed from, so another machine
    // that takes the environment can update from the repository too.
    let lock = std::fs::read_to_string(e.config().join("env.lock")).expect("lock");
    let panes = lock
        .lines()
        .find(|l| l.contains("\"name\":\"me.panes\""))
        .expect("panes in the lock");
    assert!(
        panes.contains("\"path\":\"tools/panes\"")
            && panes.contains(&format!("\"follows\":\"{first}\"")),
        "{panes}"
    );
    let windows = lock
        .lines()
        .find(|l| l.contains("\"name\":\"local.windows\""))
        .expect("windows in the lock");
    assert!(
        windows.contains(&format!("\"source\":\"git+{url}#"))
            && windows.contains("\"path\":\"mine\"")
            && !windows.contains("follows"),
        "the same files, now from the repository: {windows}"
    );
    let branch = e.git(&e.config(), &["branch", "--show-current"]);
    let bare = e.root.join("env.git").display().to_string();
    e.git(
        &e.root,
        &["init", "-q", "--bare", "-b", branch.trim(), &bare],
    );
    e.ok(&["env", "publish", &bare]);
    let other = Env::new("gitapps-other");
    other.ok(&["env", "clone", &bare]);
    other.ok(&["env", "approve", "--all", "--yes"]);
    let there = other.ok(&["app", "update", "local.windows"]);
    assert!(
        there.contains("local.windows 0.1.0 is up to date"),
        "{there}"
    );
    // Taking the environment did not rewrite what the lock says.
    assert!(
        other
            .ok(&["env", "status"])
            .contains("no changes since the last save"),
        "{}",
        other.ok(&["env", "status"])
    );
    put("mine/app.toml", &APP.replace("0.1.0", "0.4.0"));
    commit("The folder app 0.4.0");
    let out = other.ok(&["app", "update", "local.windows", "--yes"]);
    assert!(out.contains("installed local.windows 0.4.0"), "{out}");
}

#[test]
fn themes_and_workspaces_are_taken_from_another_repository_one_by_one() {
    let e = Env::new("take");
    e.ok(&["env", "init"]);
    e.write("dreamer.yaml", "font:\n  size: 15\n");
    e.ok(&["env", "save", "-m", "Mine"]);
    // Someone else's environment: two themes, a workspace, and settings.
    let theirs = e.root.join("theirs");
    let put = |rel: &str, text: &str| {
        let p = theirs.join(rel);
        std::fs::create_dir_all(p.parent().expect("parent")).expect("dir");
        std::fs::write(p, text).expect("write");
    };
    let theme = |background: &str| {
        let ansi: String = (0..16)
            .map(|n| format!("palette = {n}=#{n:02x}{n:02x}{n:02x}\n"))
            .collect();
        format!("background = {background}\nforeground = #eeeeee\n{ansi}")
    };
    put("themes/dusk", &theme("#101020"));
    put("themes/noon", &theme("#202020"));
    put("workspaces/review.yaml", WORKSPACE);
    put("dreamer.yaml", "font:\n  size: 40\n");
    e.git(&theirs, &["init", "-q", "-b", "main"]);
    e.git(&theirs, &["add", "-A"]);
    e.git(&theirs, &["commit", "-q", "-m", "Theirs"]);
    let url = format!("file://{}", theirs.display());

    // With no path, what it offers: never its settings.
    let listed = e.ok(&["env", "take", &url]);
    assert!(
        listed.contains("themes/dusk")
            && listed.contains("workspaces/review.yaml")
            && !listed.contains("dreamer.yaml"),
        "{listed}"
    );
    assert!(
        e.fails(&["env", "take", &url, "dreamer.yaml"])
            .contains("offers no")
    );
    // Asked first; with no terminal, only --yes goes on.
    let why = e.fails(&["env", "take", &url, "themes/dusk"]);
    assert!(
        why.contains("+ themes/dusk") && why.contains("--yes"),
        "{why}"
    );
    assert!(!e.config().join("themes/dusk").exists());

    let out = e.ok(&[
        "env",
        "take",
        &url,
        "themes/dusk",
        "workspaces/review",
        "--yes",
    ]);
    assert!(
        out.contains("took 2 file(s)")
            && out.contains("terminal.theme: dusk")
            && out.contains("dream workspace up review")
            && out.contains("environment saved"),
        "{out}"
    );
    assert!(e.config().join("themes/dusk").is_file());
    assert!(
        !e.config().join("themes/noon").exists(),
        "only what was named"
    );
    // The user's own settings are as they were.
    assert_eq!(
        std::fs::read_to_string(e.config().join("dreamer.yaml")).expect("settings"),
        "font:\n  size: 15\n"
    );
    assert!(e.ok(&["themes"]).contains("dusk"));

    // Again: nothing to do. A file of the user's own is not replaced
    // unless they say so.
    assert!(
        e.ok(&["env", "take", &url, "themes/dusk", "--yes"])
            .contains("here already")
    );
    e.write("themes/noon", &theme("#303030"));
    let why = e.fails(&["env", "take", &url, "themes", "--yes"]);
    assert!(
        why.contains("files of yours") && why.contains("themes/noon"),
        "{why}"
    );
    let out = e.ok(&["env", "take", &url, "themes", "--yes", "--replace"]);
    assert!(out.contains("~ themes/noon"), "{out}");

    // One that does not validate changes nothing.
    put("workspaces/broken.yaml", "version: 1\nwindows: nope\n");
    e.git(&theirs, &["add", "-A"]);
    e.git(&theirs, &["commit", "-q", "-m", "A broken workspace"]);
    let why = e.fails(&["env", "take", &url, "workspaces/broken", "--yes"]);
    assert!(why.contains("does not validate"), "{why}");
    assert!(!e.config().join("workspaces/broken.yaml").exists());
}

/// App repositories are added, searched and installed from by id; every
/// row says where an app is from, and nothing of a repository runs or is
/// installed by adding or searching it.
#[test]
fn app_repositories_are_searched_and_installed_from_by_id() {
    let e = Env::new("catalog");
    e.ok(&["env", "init"]);
    let make = |name: &str, apps: &[(&str, &str, &str, &str)]| {
        let repo = e.root.join(name);
        for (folder, id, title, about) in apps {
            let dir = repo.join(folder);
            std::fs::create_dir_all(&dir).expect("dir");
            let text = APP
                .replace("local.windows", id)
                .replace("\"Windows\"", &format!("\"{title}\""));
            std::fs::write(
                dir.join("app.toml"),
                format!("{text}\n[package]\ndescription = \"{about}\"\n"),
            )
            .expect("write");
        }
        e.git(&repo, &["init", "-q", "-b", "main"]);
        e.git(&repo, &["add", "-A"]);
        e.git(&repo, &["commit", "-q", "-m", "Apps"]);
        format!("file://{}", repo.display())
    };
    let official = make(
        "official",
        &[(
            "examples/apps/usage",
            "dreamer.usage",
            "Usage",
            "Memory and CPU",
        )],
    );
    let ada = make(
        "ada",
        &[
            ("fx", "ada.fx", "FX", "Currency rates"),
            ("tools/news", "ada.news", "News", "Headlines about rates"),
            ("usage", "ada.usage", "Usage", "Memory and CPU"),
        ],
    );

    // Dreamer's own repository is listed before anything was added, and
    // a search says it has not been fetched; searching fetches nothing.
    let list = e.ok(&["app", "repo", "list"]);
    assert!(
        list.contains("official") && list.contains("not fetched yet"),
        "{list}"
    );
    let none = e.ok(&["app", "search", "usage"]);
    assert!(
        none.contains("no app matches `usage`") && none.contains("not fetched yet: official"),
        "{none}"
    );
    assert!(e.ok(&["app", "repo", "update"]).contains("official: 1 app"));

    let added = e.ok(&["app", "repo", "add", &ada, "--name", "ada"]);
    assert!(
        added.contains("added ada:") && added.contains("3 apps (unlisted)"),
        "{added}"
    );
    assert!(added.contains("nothing of it was installed"), "{added}");
    assert!(!e.ok(&["app", "list"]).contains("ada."));
    let twice = e.fails(&["app", "repo", "add", &ada]);
    assert!(twice.contains("is already added, as ada"), "{twice}");
    let taken = e.fails(&["app", "repo", "add", &official, "--name", "official"]);
    assert!(taken.contains("already named official"), "{taken}");

    // Every word must match; each row has the id, version, tier, kind
    // and origin, and the same title from two places is told apart.
    let found = e.ok(&["app", "search", "usage"]);
    let rows: Vec<&str> = found.lines().filter(|l| l.contains(".usage")).collect();
    assert_eq!(rows.len(), 2, "{found}");
    assert!(
        rows[0].starts_with("dreamer.usage")
            && rows[0].contains(" official ")
            && rows[0].contains("/official"),
        "{found}"
    );
    assert!(
        rows[1].starts_with("ada.usage")
            && rows[1].contains(" unlisted ")
            && rows[1].ends_with("/ada"),
        "{found}"
    );
    assert!(
        found.contains("nobody has looked at these apps for you"),
        "{found}"
    );
    let rates = e.ok(&["app", "search", "rates", "headlines"]);
    assert!(
        rates.contains("ada.news") && !rates.contains("ada.fx"),
        "{rates}"
    );
    let json: serde_json::Value =
        serde_json::from_str(&e.ok(&["app", "search", "fx", "--json"])).expect("json");
    assert_eq!(json["apps"][0]["id"], "ada.fx");
    assert_eq!(json["apps"][0]["tier"], "unlisted");
    assert_eq!(json["apps"][0]["url"], ada.as_str());

    // By id: asked first, as from the address; then installed from it.
    let why = e.fails(&["app", "install", "ada.news"]);
    assert!(
        why.contains("may call  tmux.topology") && why.contains("--yes"),
        "{why}"
    );
    let out = e.ok(&["app", "install", "ada.news", "--yes"]);
    assert!(
        out.contains("installed ada.news 0.1.0 as ada.news"),
        "{out}"
    );
    assert!(
        e.ok(&["app", "versions", "ada.news"])
            .contains(&format!("from git+{ada}#")),
        "the source is the repository"
    );
    let unknown = e.fails(&["app", "install", "ada.nothing", "--yes"]);
    assert!(unknown.contains("no app repository has it"), "{unknown}");

    // Removing a repository keeps what was installed from it.
    assert!(
        e.ok(&["app", "repo", "remove", "ada"])
            .contains("the apps installed from it stay installed")
    );
    assert!(e.ok(&["app", "list"]).contains("ada.news"));
    assert!(!e.ok(&["app", "search"]).contains("ada.fx"));
    // Dreamer's own can be removed too, and stays removed.
    e.ok(&["app", "repo", "remove", "official"]);
    assert!(
        e.ok(&["app", "repo", "list"])
            .contains("no app repositories"),
        "official stays removed"
    );

    // The daily fetch: nothing when everything is fresh, nothing when
    // the setting is off, and what was never fetched otherwise.
    e.ok(&["app", "repo", "add", &ada, "--name", "ada"]);
    assert_eq!(e.ok(&["app", "repo", "update", "--daily"]), "");
    let catalog = e.root.join("state/app-catalog.json");
    std::fs::remove_file(&catalog).expect("catalog");
    std::fs::write(
        e.config().join("dreamer.yaml"),
        "catalog:\n  refresh: false\n",
    )
    .expect("settings");
    e.ok(&["app", "repo", "update", "--daily"]);
    assert!(!catalog.exists(), "off: nothing is fetched");
    std::fs::write(
        e.config().join("dreamer.yaml"),
        "catalog:\n  refresh: true\n",
    )
    .expect("settings");
    assert!(
        e.ok(&["app", "repo", "update", "--daily"])
            .contains("ada: 3 apps")
    );
}

/// An update says what the new version asks for that the installed one
/// did not, and Dreamer's own names come only from its own repositories.
#[test]
fn an_update_says_what_changed_and_dreamer_names_are_its_own() {
    let e = Env::new("gitasks");
    e.ok(&["env", "init"]);
    let repo = e.root.join("shared");
    let put = |rel: &str, text: &str| {
        let p = repo.join(rel);
        std::fs::create_dir_all(p.parent().expect("parent")).expect("dir");
        std::fs::write(p, text).expect("write");
    };
    put(
        "windows/app.toml",
        &APP.replace("local.windows", "me.windows"),
    );
    // One that takes a name of Dreamer's own.
    put(
        "posing/app.toml",
        &APP.replace("local.windows", "dreamer.windows"),
    );
    e.git(&repo, &["init", "-q", "-b", "main"]);
    let commit = |message: &str| {
        e.git(&repo, &["add", "-A"]);
        e.git(&repo, &["commit", "-q", "-m", message]);
    };
    commit("Two apps");
    let url = format!("file://{}", repo.display());

    let why = e.fails(&["app", "install", &url, "--app", "posing", "--yes"]);
    assert!(
        why.contains("ids starting with `dreamer.` are Dreamer's own")
            && why.contains("nothing of it was installed"),
        "{why}"
    );
    assert!(!e.ok(&["app", "list"]).contains("dreamer.windows"));

    e.ok(&["app", "install", &url, "--app", "windows", "--yes"]);
    // The next version asks for more: typing, on every pane.
    put(
        "windows/app.toml",
        &APP.replace("local.windows", "me.windows")
            .replace("0.1.0", "0.2.0")
            .replace(
                "capabilities = [\"tmux.topology\"]",
                "capabilities = [\"tmux.topology\", \"terminal.input\"]\nall_panes = true",
            ),
    );
    commit("Windows 0.2.0");
    let dry = e.ok(&["app", "update", "--dry-run"]);
    for line in [
        "new       may call terminal.input",
        "new       on every pane",
        "new       types into panes",
        "types     into any pane (terminal.input)",
    ] {
        assert!(dry.contains(line), "{line}: {dry}");
    }
    // And one that asks for less says so.
    e.ok(&["app", "update", "--yes"]);
    put(
        "windows/app.toml",
        &APP.replace("local.windows", "me.windows")
            .replace("0.1.0", "0.3.0"),
    );
    commit("Windows 0.3.0");
    let dry = e.ok(&["app", "update", "--dry-run"]);
    assert!(
        dry.contains("no longer may call terminal.input")
            && dry.contains("no longer on every pane"),
        "{dry}"
    );
}

#[test]
fn nothing_of_a_repository_runs_before_the_user_agrees() {
    let e = Env::new("consent");
    // A process app whose program leaves a mark each time it runs. With
    // fixtures, checking it draws it, which runs the program.
    let repo = e.root.join("shared");
    let mark = e.root.join("ran");
    let put = |rel: &str, text: &str| {
        let p = repo.join(rel);
        std::fs::create_dir_all(p.parent().expect("parent")).expect("dir");
        std::fs::write(p, text).expect("write");
    };
    let manifest = |version: &str| {
        format!(
            "schema_version = 2\nid = \"me.runs\"\nversion = \"{version}\"\ntitle = \"Runs\"\ncapabilities = [\"process\", \"tmux.topology\"]\n\n[process]\ncommand = [\"sh\", \"run.sh\"]\nenv = [\"SOME_KEY\"]\n"
        )
    };
    put("app.toml", &manifest("0.1.0"));
    put(
        "run.sh",
        &format!(
            ": >> '{}'\nread hello\necho '{{\"type\":\"hello\",\"protocol\":1,\"name\":\"runs\"}}'\necho '{{\"type\":\"view\",\"tree\":{{\"title\":\"\",\"status\":\"\",\"root\":{{\"key\":\"t\",\"type\":\"text\",\"text\":\"ran\"}}}}}}'\nwhile read line; do :; done\n",
            mark.display()
        ),
    );
    put("fixtures/events.jsonl", "");
    e.git(&repo, &["init", "-q", "-b", "main"]);
    let commit = |message: &str| {
        e.git(&repo, &["add", "-A"]);
        e.git(&repo, &["commit", "-q", "-m", message]);
    };
    commit("An app that runs a program");
    let url = format!("file://{}", repo.display());

    // Asked: what it may call, reads and runs is listed from its
    // manifest, and its program has not run.
    let why = e.fails(&["app", "install", &url]);
    assert!(
        why.contains("may call  tmux.topology")
            && why.contains("reads     SOME_KEY")
            && why.contains("runs      sh run.sh")
            && why.contains("--yes"),
        "{why}"
    );
    assert!(!mark.exists(), "the program ran before the user agreed");

    // Agreed: now it is checked, which draws it.
    let out = e.ok(&["app", "install", &url, "--yes"]);
    assert!(out.contains("installed me.runs 0.1.0"), "{out}");
    assert!(
        mark.exists(),
        "the check draws the app once it is agreed to"
    );

    // The same for an update: looking at what changed runs nothing.
    std::fs::remove_file(&mark).expect("mark");
    put("app.toml", &manifest("0.2.0"));
    commit("0.2.0");
    let dry = e.ok(&["app", "update", "--dry-run"]);
    assert!(
        dry.contains("me.runs  0.1.0 to 0.2.0") && dry.contains("runs      sh run.sh"),
        "{dry}"
    );
    assert!(e.fails(&["app", "update"]).contains("--yes"));
    assert!(!mark.exists(), "the program ran before the user agreed");
    let out = e.ok(&["app", "update", "--yes"]);
    assert!(out.contains("installed me.runs 0.2.0"), "{out}");
}

#[test]
fn a_window_layout_changed_by_hand_is_saved_with_the_environment() {
    let e = Env::new("windows");
    e.ok(&["env", "init"]);
    e.write(
        "windows/local.tune.yaml",
        "panes:\n  - view: main\n  - role: train\n",
    );
    let status = e.ok(&["env", "status"]);
    assert!(status.contains("windows/local.tune.yaml"), "{status}");
    let saved = e.ok(&["env", "save"]);
    assert!(saved.contains("app local.tune"), "{saved}");
    let files = e.git(&e.config(), &["show", "--name-only", "--format=", "HEAD"]);
    assert_eq!(files.trim(), "windows/local.tune.yaml");

    // One that does not validate is not saved.
    e.write(
        "windows/local.tune.yaml",
        "panes:\n  - view: main\n  - roll: x\n",
    );
    let refused = e.fails(&["env", "save"]);
    assert!(refused.contains("local.tune.yaml"), "{refused}");
}

/// Against a local bare repository: `publish` sends the saved files and
/// none of the private ones; a planted token, a home path, a host from
/// `hosts.yaml` and a committed `hosts.yaml` each stop the push with the
/// file and line; `--allow` lets one file through and records it; `pull`
/// takes a save made in another clone, keeps what was here, and refuses
/// a save that does not validate or that conflicts.
#[test]
fn publish_check_push_and_pull_against_a_bare_repository() {
    let e = Env::new("publish");
    let home = e.root.join("home").display().to_string();
    e.write("dreamer.yaml", "font:\n  size: 14\n");
    e.write("workspaces/dev.yaml", WORKSPACE);
    e.write(
        "hosts.yaml",
        "hosts:\n  - name: build\n    destination: sam@build.internal.example\n",
    );
    e.write("memory/note.md", "private\n");
    e.write("local/extensions.yaml", "extensions: []\n");
    e.ok(&["env", "init"]);
    let branch = e
        .git(&e.config(), &["symbolic-ref", "--short", "HEAD"])
        .trim()
        .to_owned();
    let bare = e.root.join("remote.git");
    let url = bare.display().to_string();
    e.git(&e.root, &["init", "-q", "--bare", "-b", &branch, &url]);
    let at_remote = |e: &Env| e.git(&bare, &["rev-parse", &branch]).trim().to_owned();

    // No remote yet.
    assert!(e.fails(&["env", "push"]).contains("dream env publish URL"));
    let out = e.ok(&["env", "publish", &url]);
    assert!(out.contains("sent") && out.contains(&url), "{out}");
    assert!(e.ok(&["env", "push"]).contains("already has every save"));
    // Another address is not taken without being asked for.
    let out = e.fails(&["env", "publish", "/tmp/elsewhere.git"]);
    assert!(
        out.contains("already publishes to") && out.contains("--replace"),
        "{out}"
    );

    // Another machine: a clone has the saved files and no private one.
    let other = Env::new("publish-other");
    std::fs::remove_dir_all(other.config()).expect("empty");
    other.git(&other.root, &["clone", "-q", &url, "config"]);
    for there in [
        "dreamer.yaml",
        "workspaces/dev.yaml",
        "env.toml",
        ".gitignore",
    ] {
        assert!(other.config().join(there).is_file(), "{there}");
    }
    for private in ["hosts.yaml", "memory", "local"] {
        assert!(!other.config().join(private).exists(), "{private}");
    }

    // What must not leave: a token, a home path, a host, and hosts.yaml
    // committed by hand. Each stops the push, with its file and line.
    let sent = at_remote(&e);
    let token = format!("ghp_{}", "a1B2".repeat(9));
    e.write("dreamer.yaml", &format!("font:\n  size: 14\n# {token}\n"));
    e.write(
        "workspaces/dev.yaml",
        &format!("{WORKSPACE}# starts in {home}/code\n# on build.internal.example\n"),
    );
    e.ok(&["env", "save", "-m", "Planted"]);
    e.git(&e.config(), &["add", "-f", "hosts.yaml"]);
    e.git(&e.config(), &["commit", "-q", "-m", "By hand"]);
    for command in [&["env", "push"][..], &["env", "check", "--publish"][..]] {
        let out = e.fails(command);
        assert!(
            out.contains("dreamer.yaml:3: looks like a GitHub token"),
            "{out}"
        );
        assert!(
            out.contains("workspaces/dev.yaml:6: a path under your home directory"),
            "{out}"
        );
        assert!(
            out.contains("workspaces/dev.yaml:7: the host `build.internal.example`"),
            "{out}"
        );
        assert!(out.contains("hosts.yaml: a private file"), "{out}");
        assert!(out.contains("in save"), "an older save is named: {out}");
        // The way back is a command that can be run as printed: to the
        // save before the oldest one that holds a finding.
        let back = out
            .split("reset --soft ")
            .nth(1)
            .and_then(|r| r.split('`').next())
            .unwrap_or_else(|| panic!("no way back: {out}"));
        e.git(&e.config(), &["rev-parse", "--verify", "-q", back]);
    }
    assert_eq!(at_remote(&e), sent, "nothing was sent");

    // Fixed in the saves themselves; the home path is let through.
    e.git(
        &e.config(),
        &["reset", "-q", "--soft", &format!("origin/{branch}")],
    );
    e.git(&e.config(), &["rm", "-q", "--cached", "hosts.yaml"]);
    e.write("dreamer.yaml", "font:\n  size: 14\n");
    e.write(
        "workspaces/dev.yaml",
        &format!("{WORKSPACE}# starts in {home}/code\n"),
    );
    e.ok(&["env", "save", "-m", "Without the secrets"]);
    let out = e.fails(&["env", "push"]);
    assert!(
        out.contains("workspaces/dev.yaml:6") && !out.contains("dreamer.yaml"),
        "{out}"
    );
    assert!(
        e.fails(&["env", "push", "--allow", "nothing.yaml"])
            .contains("no such file")
    );
    let out = e.ok(&["env", "push", "--allow", "workspaces/dev.yaml"]);
    assert!(
        out.contains("Allow workspaces/dev.yaml to be published"),
        "{out}"
    );
    assert!(out.contains("sent 2 save(s)"), "{out}");
    let env_toml = std::fs::read_to_string(e.config().join("env.toml")).expect("env.toml");
    assert!(
        env_toml.ends_with("[publish]\nallow = [\"workspaces/dev.yaml\"]\n"),
        "{env_toml}"
    );
    assert!(
        e.ok(&["env", "check", "--publish"])
            .contains("nothing in the saves")
    );

    // The other machine takes them, changes a setting, and sends it.
    let out = other.ok(&["env", "pull"]);
    assert!(out.contains("took 2 save(s)"), "{out}");
    assert!(
        std::fs::read_to_string(other.config().join("env.toml"))
            .expect("env.toml")
            .contains("[publish]")
    );
    other.write("dreamer.yaml", "font:\n  size: 16\n");
    other.ok(&["env", "save", "-m", "Larger"]);
    other.ok(&["env", "push"]);

    // Here, with a change not saved yet: it is saved first, then the
    // remote's save is merged with it.
    e.write("workspaces/second.yaml", WORKSPACE);
    let out = e.ok(&["env", "pull", "--dry-run"]);
    assert!(
        out.contains("would take 1 save(s)") && out.contains("dreamer.yaml"),
        "{out}"
    );
    let out = e.ok(&["env", "pull"]);
    assert!(out.contains("saved what was there first"), "{out}");
    assert!(
        out.contains("took 1 save(s)") && out.contains("to undo: dream env restore"),
        "{out}"
    );
    assert_eq!(
        std::fs::read_to_string(e.config().join("dreamer.yaml")).expect("settings"),
        "font:\n  size: 16\n"
    );
    assert!(e.config().join("workspaces/second.yaml").is_file());
    assert!(
        e.config().join("hosts.yaml").is_file(),
        "private files stay"
    );
    assert!(e.ok(&["env", "pull"]).contains("already has every save"));
    e.ok(&["env", "push"]);

    // A save that does not validate is not taken.
    other.ok(&["env", "pull"]);
    other.write("dreamer.yaml", "font:\n  size: [\n");
    other.ok(&["env", "save", "--force", "-m", "Broken"]);
    other.ok(&["env", "push"]);
    let out = e.fails(&["env", "pull"]);
    assert!(
        out.contains("does not validate") && out.contains("dreamer.yaml"),
        "{out}"
    );
    assert_eq!(
        std::fs::read_to_string(e.config().join("dreamer.yaml")).expect("settings"),
        "font:\n  size: 16\n"
    );
    // And a push from behind says to pull first.
    e.write("workspaces/third.yaml", WORKSPACE);
    e.ok(&["env", "save", "-m", "Third"]);
    let out = e.fails(&["env", "push"]);
    assert!(out.contains("dream env pull"), "{out}");

    // Both sides changed the same line: the files are listed, and
    // nothing changes.
    other.write("dreamer.yaml", "font:\n  size: 18\n");
    other.ok(&["env", "save", "-m", "Eighteen"]);
    other.ok(&["env", "push"]);
    e.write("dreamer.yaml", "font:\n  size: 20\n");
    e.ok(&["env", "save", "-m", "Twenty"]);
    let out = e.fails(&["env", "pull"]);
    assert!(
        out.contains("both changed") && out.contains("dreamer.yaml"),
        "{out}"
    );
    assert_eq!(
        std::fs::read_to_string(e.config().join("dreamer.yaml")).expect("settings"),
        "font:\n  size: 20\n"
    );
    assert!(
        e.ok(&["env", "status"])
            .contains("no changes since the last save")
    );
}

impl Env {
    /// `dream <args>` as JSON, once `want` holds for it.
    fn json_until(
        &self,
        args: &[&str],
        what: &str,
        mut want: impl FnMut(&serde_json::Value) -> bool,
    ) -> serde_json::Value {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            let out = self.ok(args);
            let v: serde_json::Value =
                serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out}"));
            if want(&v) {
                return v;
            }
            assert!(std::time::Instant::now() < deadline, "never: {what}: {v}");
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
}

/// The entry named `name` under `key`.
fn named<'a>(all: &'a serde_json::Value, key: &str, name: &str) -> Option<&'a serde_json::Value> {
    all[key].as_array()?.iter().find(|s| s["name"] == name)
}

/// The pid in `dream status`'s first line (`dreamerd pid N up ...`).
fn daemon_pid(status: &str) -> Option<String> {
    status
        .split_whitespace()
        .skip_while(|w| *w != "pid")
        .nth(1)
        .map(str::to_owned)
}

/// What a pull brings that this machine has not run is off until it is
/// approved: a script with a wider grant, an extension with another
/// command, and an app's new package. Approving starts them with no
/// restart; the same content is not asked about again; a hand edit is not
/// an arrival; and an extension cannot approve anything.
#[test]
fn what_arrives_with_a_pull_is_off_until_approved() {
    const SCRIPTS: &[&str] = &["scripts", "--json"];
    const EXTENSIONS: &[&str] = &["extensions", "--json"];
    let e = Env::new("arrive");
    let startup = |methods: &str| {
        format!(
            "scripts:\n  - name: hello\n    file: scripts/hello.luau\n    methods: [{methods}]\n"
        )
    };
    let extensions = |more: &str| {
        format!(
            "extensions:\n  - name: probe\n    argv: [{DREAM}, extension-probe{more}]\n    grant:\n      methods: [env.approve]\n"
        )
    };
    let manifest = |version: &str| {
        format!(
            "schema_version = 1\nid = \"me.demo\"\nversion = \"{version}\"\ntitle = \"Demo\"\ncapabilities = [\"tmux.topology\"]\n\n[data.p]\nmethod = \"tmux.topology\"\npath = \"panes\"\n\n[view]\ntype = \"list\"\nsource = \"p\"\nfield = \"id\"\n"
        )
    };
    e.write("dreamer.yaml", "font:\n  size: 14\n");
    e.write("startup.yaml", &startup("daemon.version"));
    e.write("scripts/hello.luau", "local a = 1\n");
    e.write("extensions.yaml", &extensions(""));
    e.ok(&["env", "init"]);
    let src = e.root.join("src/demo");
    std::fs::create_dir_all(&src).expect("src");
    std::fs::write(src.join("app.toml"), manifest("0.1.0")).expect("manifest");
    e.ok(&["app", "install", &src.display().to_string()]);
    let branch = e
        .git(&e.config(), &["symbolic-ref", "--short", "HEAD"])
        .trim()
        .to_owned();
    let url = e.root.join("remote.git").display().to_string();
    e.git(&e.root, &["init", "-q", "--bare", "-b", &branch, &url]);
    e.ok(&["env", "publish", &url, "--allow", "extensions.yaml"]);

    // Here, everything runs: it was made on this machine.
    e.ok(&["ensure-running"]);
    let running = |all: &serde_json::Value, key: &str, name: &str| {
        named(all, key, name).is_some_and(|s| s["state"] == "running")
    };
    e.json_until(SCRIPTS, "the script", |all| {
        running(all, "scripts", "hello")
    });
    e.json_until(EXTENSIONS, "the extension", |all| {
        running(all, "extensions", "probe")
    });
    // A hand edit is not an arrival: it applies as before.
    e.write("scripts/hello.luau", "local a = 22\n");
    e.json_until(SCRIPTS, "the edit, live", |all| {
        named(all, "scripts", "hello").is_some_and(|s| s["revision"] == 2)
    });
    assert!(e.ok(&["env", "approve"]).contains("nothing waits"));
    e.ok(&["env", "save", "-m", "Edited here"]);
    e.ok(&["env", "push"]);

    // Another machine changes all three and sends them.
    let other = Env::new("arrive-other");
    std::fs::remove_dir_all(other.config()).expect("empty");
    other.git(&other.root, &["clone", "-q", &url, "config"]);
    other.write("startup.yaml", &startup("daemon.version, terminal.read"));
    other.write("extensions.yaml", &extensions(", --try, env.approve"));
    let src2 = other.root.join("src/demo");
    std::fs::create_dir_all(&src2).expect("src");
    std::fs::write(src2.join("app.toml"), manifest("0.2.0")).expect("manifest");
    other.ok(&["app", "install", &src2.display().to_string()]);
    other.ok(&["env", "save", "-m", "From elsewhere"]);
    other.ok(&["env", "push"]);

    // Pulled here: listed with what each asks for, and off.
    let out = e.ok(&["env", "pull"]);
    assert!(out.contains("3 thing(s) arrived"), "{out}");
    assert!(
        out.contains("script hello") && out.contains("terminal.read"),
        "{out}"
    );
    assert!(
        out.contains("extension probe") && out.contains("--try env.approve"),
        "{out}"
    );
    assert!(out.contains("app me.demo"), "{out}");
    assert!(
        out.contains("methods: daemon.version\n"),
        "what ran before: {out}"
    );
    let all = e.json_until(SCRIPTS, "the script off", |all| {
        named(all, "scripts", "hello").is_none()
            && all["problems"].as_array().is_some_and(|p| !p.is_empty())
    });
    assert!(
        all["problems"][0]
            .as_str()
            .unwrap_or_default()
            .contains("waits for approval"),
        "{all}"
    );
    e.json_until(EXTENSIONS, "the extension held", |all| {
        named(all, "extensions", "probe").is_some_and(|x| x["state"] == "held")
    });
    assert!(
        e.fails(&["app", "launch", "me.demo"])
            .contains("waits for approval")
    );
    assert!(e.ok(&["app", "list"]).contains("waiting for approval"));
    let status: serde_json::Value =
        serde_json::from_str(&e.ok(&["env", "status", "--json"])).expect("json");
    assert_eq!(status["held"].as_array().map(Vec::len), Some(3), "{status}");
    assert!(
        e.fails(&["env", "approve", "nothing"])
            .contains("nothing named")
    );
    assert!(e.fails(&["env", "approve", "--all"]).contains("--yes"));

    // Approved by name: it starts, with the grant it asked for, and the
    // daemon was not restarted.
    let pid = e.ok(&["status"]);
    assert!(
        e.ok(&["env", "approve", "hello"])
            .contains("approved script hello")
    );
    let all = e.json_until(SCRIPTS, "the script on", |all| {
        running(all, "scripts", "hello")
    });
    assert!(
        named(&all, "scripts", "hello").expect("there")["grant"]["methods"]
            .to_string()
            .contains("terminal.read"),
        "{all}"
    );
    // The rest in one step. The extension runs its new command, and is
    // refused when it tries to approve something itself.
    assert!(
        e.ok(&["env", "approve", "--all", "--yes"])
            .contains("approved extension probe")
    );
    let all = e.json_until(EXTENSIONS, "the extension on", |all| {
        running(all, "extensions", "probe")
    });
    let log = named(&all, "extensions", "probe").expect("there")["log"]
        .as_str()
        .expect("log")
        .to_owned();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let said = loop {
        let text = std::fs::read_to_string(&log).unwrap_or_default();
        if text.contains("env.approve") {
            break text;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the probe never tried: {text}"
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    assert!(
        said.lines().any(|l| l.contains("env.approve")
            && (l.contains("refused") || l.contains("error") || l.contains("owner"))),
        "{said}"
    );
    assert!(
        !e.fails(&["app", "launch", "me.demo"])
            .contains("waits for approval")
    );
    assert_eq!(
        daemon_pid(&e.ok(&["status"])),
        daemon_pid(&pid),
        "the same daemon"
    );

    // Content this machine has run is not asked about again.
    let log_out = e.ok(&["env", "log", "--json"]);
    let saves: serde_json::Value = serde_json::from_str(&log_out).expect("json");
    let before_pull = saves
        .as_array()
        .expect("saves")
        .iter()
        .find(|s| s["message"] == "Edited here")
        .expect("the save")["short"]
        .as_str()
        .expect("short")
        .to_owned();
    let head = saves[0]["short"].as_str().expect("short").to_owned();
    assert!(!e.ok(&["env", "restore", &before_pull]).contains("arrived"));
    assert!(!e.ok(&["env", "restore", &head]).contains("arrived"));
    assert!(e.ok(&["env", "approve"]).contains("nothing waits"));

    // Revoked: held again and stopped; approved again, it runs.
    assert!(e.ok(&["env", "revoke", "hello"]).contains("held again"));
    e.json_until(SCRIPTS, "the script off again", |all| {
        named(all, "scripts", "hello").is_none()
    });
    e.ok(&["env", "approve", "hello"]);
    e.json_until(SCRIPTS, "the script on again", |all| {
        running(all, "scripts", "hello")
    });
    e.dream(&["shutdown"]);
}

/// Three versions installed over time: `versions` lists them, `rollback`
/// returns to the one installed before or to any version, `info` shows
/// one, `remove` uninstalls and keeps the versions, and `prune` drops
/// only what is neither installed nor in a recent save. What an earlier
/// Dreamer kept in `apps/.last-good/` becomes a version in the registry.
#[test]
fn app_versions_rollback_remove_and_prune() {
    let e = Env::new("versions");
    e.write("dreamer.yaml", "font:\n  size: 14\n");
    e.ok(&["env", "init"]);
    let src = e.root.join("src/demo");
    std::fs::create_dir_all(&src).expect("src");
    let manifest = |version: &str| {
        format!(
            "schema_version = 1\nid = \"me.demo\"\nversion = \"{version}\"\ntitle = \"Demo {version}\"\ncapabilities = [\"tmux.topology\"]\n\n[data.p]\nmethod = \"tmux.topology\"\npath = \"panes\"\n\n[view]\ntype = \"list\"\nsource = \"p\"\nfield = \"id\"\n"
        )
    };
    let path = src.display().to_string();
    for v in ["0.1.0", "0.2.0", "0.3.0"] {
        std::fs::write(src.join("app.toml"), manifest(v)).expect("manifest");
        let out = e.ok(&["app", "install", &path]);
        assert!(
            out.contains(&format!("installed me.demo {v} as me.demo")),
            "{out}"
        );
    }
    let versions = |e: &Env| -> Vec<(String, bool)> {
        let v: serde_json::Value =
            serde_json::from_str(&e.ok(&["app", "versions", "me.demo", "--json"])).expect("json");
        v["versions"]
            .as_array()
            .expect("versions")
            .iter()
            .map(|x| {
                (
                    x["version"].as_str().expect("version").to_owned(),
                    x["installed"] == true,
                )
            })
            .collect()
    };
    let installed = |e: &Env| -> String {
        versions(e)
            .into_iter()
            .find(|(_, here)| *here)
            .map(|(v, _)| v)
            .unwrap_or_default()
    };
    assert_eq!(
        versions(&e),
        [
            ("0.1.0".to_owned(), false),
            ("0.2.0".to_owned(), false),
            ("0.3.0".to_owned(), true)
        ]
    );
    let listed = e.ok(&["app", "versions", "me.demo"]);
    assert!(
        listed
            .lines()
            .nth(2)
            .is_some_and(|l| l.contains("installed")),
        "{listed}"
    );

    // Back to the one installed before; again returns; then any version.
    let out = e.ok(&["app", "rollback", "me.demo"]);
    assert!(out.contains("rolled me.demo back to 0.2.0"), "{out}");
    assert_eq!(installed(&e), "0.2.0");
    assert!(
        std::fs::read_to_string(e.config().join("apps/me.demo/app.toml"))
            .expect("installed")
            .contains("Demo 0.2.0")
    );
    e.ok(&["app", "rollback", "me.demo"]);
    assert_eq!(installed(&e), "0.3.0");
    let out: serde_json::Value =
        serde_json::from_str(&e.ok(&["app", "rollback", "me.demo", "0.1.0", "--json"]))
            .expect("json");
    assert_eq!(
        (&out["version"], &out["from"]),
        (&"0.1.0".into(), &"0.3.0".into())
    );
    assert_eq!(installed(&e), "0.1.0");
    assert!(
        e.fails(&["app", "rollback", "me.demo", "9.9.9"])
            .contains("not in the registry")
    );
    assert!(
        e.fails(&["app", "rollback", "me.demo", "0.1.0"])
            .contains("already")
    );

    // One version, whether installed or not.
    let info: serde_json::Value =
        serde_json::from_str(&e.ok(&["app", "info", "me.demo@0.2.0", "--json"])).expect("json");
    assert_eq!(info["title"], "Demo 0.2.0");
    assert_eq!(info["installed"], false);
    assert_eq!(info["source"], "local");
    assert!(
        info["sha256"].as_str().is_some_and(|s| s.len() == 64),
        "{info}"
    );
    assert!(info["size"].as_u64().is_some_and(|n| n > 0), "{info}");
    let shown = e.ok(&["app", "info", "me.demo"]);
    assert!(
        shown.contains("me.demo 0.1.0") && shown.contains("installed  as me.demo"),
        "{shown}"
    );

    // Only what is neither installed nor in a recent save goes. The last
    // two saves hold 0.1.0 (installed now) and 0.3.0.
    let out = e.ok(&["app", "prune", "--keep", "2"]);
    assert!(
        out.contains("removed me.demo 0.2.0") && !out.contains("0.3.0"),
        "{out}"
    );
    assert_eq!(versions(&e).len(), 2);
    assert!(
        e.ok(&["app", "prune", "--keep", "2"])
            .contains("nothing to remove")
    );

    // Removed: not installed, its versions still there to install again.
    let out = e.ok(&["app", "remove", "me.demo"]);
    assert!(
        out.contains("removed me.demo") && out.contains("2 version(s) stay"),
        "{out}"
    );
    assert!(!e.config().join("apps/me.demo").exists());
    assert!(!e.config().join("packages/me.demo.dreamerapp").exists());
    assert!(!e.ok(&["app", "list"]).contains("me.demo"));
    assert!(
        e.ok(&["env", "status"])
            .contains("no changes since the last save")
    );
    assert!(
        e.fails(&["app", "remove", "me.demo"])
            .contains("not installed")
    );
    assert!(
        e.fails(&["app", "rollback", "me.demo"])
            .contains("not installed")
    );
    let out = e.ok(&["app", "install", "me.demo"]);
    assert!(out.contains("installed me.demo 0.3.0"), "{out}");

    // What an earlier Dreamer kept for rollback is a version now.
    let kept = e.config().join("apps/.last-good/me.demo");
    std::fs::create_dir_all(&kept).expect("kept");
    std::fs::write(kept.join("app.toml"), manifest("0.0.9")).expect("manifest");
    let out = e.ok(&["app", "sync"]);
    assert!(out.contains("moved the kept version of me.demo"), "{out}");
    assert!(!e.config().join("apps/.last-good").exists());
    assert!(versions(&e).iter().any(|(v, _)| v == "0.0.9"));
}

/// `dream env clone` on a machine with no environment: the settings, the
/// workspace and the theme are there, the app is installed, and the
/// script and the extension wait for approval, which starts them. A
/// directory that holds something is refused, or with `--replace` kept
/// aside; an environment for a newer Dreamer, and a repository that is
/// not an environment, change nothing.
#[test]
fn clone_brings_an_environment_to_a_machine_with_none() {
    const SCRIPTS: &[&str] = &["scripts", "--json"];
    const EXTENSIONS: &[&str] = &["extensions", "--json"];
    let src = Env::new("clone-src");
    src.write(
        "dreamer.yaml",
        "font:\n  size: 19\nterminal:\n  theme: ayu-dark\n",
    );
    src.write(
        "workspaces/dev.yaml",
        "version: 1\nname: dev\nwindows:\n  - name: code\n    layout:\n      split: horizontal\n      panes:\n        - title: shell\n        - title: logs\n",
    );
    src.write(
        "startup.yaml",
        "scripts:\n  - name: hello\n    file: scripts/hello.luau\n    methods: [daemon.version]\n",
    );
    src.write("scripts/hello.luau", "local a = 1\n");
    src.write(
        "extensions.yaml",
        &format!(
            "extensions:\n  - name: probe\n    argv: [{DREAM}, extension-probe]\n    grant:\n      methods: [env.approve]\n  - name: absent\n    argv: [no-such-program-here]\n    enabled: true\n"
        ),
    );
    assert!(src.ok(&["workspace", "list"]).contains("dev"));
    src.ok(&["env", "init"]);
    let app = src.root.join("src/demo");
    std::fs::create_dir_all(&app).expect("src");
    std::fs::write(
        app.join("app.toml"),
        "schema_version = 1\nid = \"me.demo\"\nversion = \"0.1.0\"\ntitle = \"Demo\"\ncapabilities = [\"tmux.topology\"]\n\n[data.p]\nmethod = \"tmux.topology\"\npath = \"panes\"\n\n[view]\ntype = \"list\"\nsource = \"p\"\nfield = \"id\"\n",
    )
    .expect("manifest");
    src.ok(&["app", "install", &app.display().to_string()]);
    let branch = src
        .git(&src.config(), &["symbolic-ref", "--short", "HEAD"])
        .trim()
        .to_owned();
    let url = src.root.join("remote.git").display().to_string();
    src.git(&src.root, &["init", "-q", "--bare", "-b", &branch, &url]);
    src.ok(&["env", "publish", &url, "--allow", "extensions.yaml"]);

    // A machine with nothing: its configuration directory does not exist.
    let e = Env::new("clone-here");
    std::fs::remove_dir_all(e.config()).expect("none");
    let out = e.ok(&["env", "clone", &url]);
    assert!(out.contains("is now the environment from"), "{out}");
    assert!(
        out.contains("script hello")
            && out.contains("extension probe")
            && out.contains("app me.demo"),
        "{out}"
    );
    assert!(
        out.contains("extension `absent`: `no-such-program-here` is not on this machine"),
        "{out}"
    );
    assert_eq!(
        std::fs::read_to_string(e.config().join("dreamer.yaml")).expect("settings"),
        "font:\n  size: 19\nterminal:\n  theme: ayu-dark\n"
    );
    assert!(e.ok(&["themes"]).contains("* ayu-dark"));
    let listed = e.ok(&["workspace", "list"]);
    assert!(
        listed.contains("dev") && !listed.contains("invalid"),
        "{listed}"
    );
    assert!(e.config().join("apps/me.demo/app.toml").is_file());
    assert!(e.ok(&["app", "list"]).contains("me.demo"));
    // The package that came with it is a version in this machine's
    // registry too.
    let versions = e.ok(&["app", "versions", "me.demo"]);
    assert!(
        versions.contains("0.1.0") && versions.contains("installed"),
        "{versions}"
    );
    let status = e.ok(&["env", "status"]);
    assert!(
        status.contains("no changes since the last save")
            && status.contains("validates")
            && status.contains("extension `absent`")
            && status.contains("script hello"),
        "{status}"
    );
    assert!(
        e.fails(&["app", "launch", "me.demo"])
            .contains("waits for approval")
    );

    // Its daemon starts with the script and the extension held.
    e.ok(&["ensure-running"]);
    let all = e.json_until(SCRIPTS, "the script held", |all| {
        named(all, "scripts", "hello").is_none()
            && all["problems"].as_array().is_some_and(|p| !p.is_empty())
    });
    assert!(
        all["problems"][0]
            .as_str()
            .unwrap_or_default()
            .contains("waits for approval"),
        "{all}"
    );
    e.json_until(EXTENSIONS, "the extension held", |all| {
        named(all, "extensions", "probe").is_some_and(|x| x["state"] == "held")
    });
    // Giving the absent extension a command here does not let it run: the
    // overlay is this machine's, and what arrived still waits.
    e.write(
        "local/extensions.yaml",
        &format!("extensions:\n  - name: absent\n    argv: [{DREAM}, extension-probe]\n"),
    );
    e.json_until(EXTENSIONS, "the absent extension, still held", |all| {
        named(all, "extensions", "absent").is_some_and(|x| x["state"] == "held")
    });
    assert!(!e.ok(&["env", "status"]).contains("is not on this machine"));
    let out = e.ok(&["env", "approve", "--all", "--yes"]);
    assert!(out.contains("hello") && out.contains("probe"), "{out}");
    e.json_until(SCRIPTS, "the script running", |all| {
        named(all, "scripts", "hello").is_some_and(|s| s["state"] == "running")
    });
    e.json_until(EXTENSIONS, "the extensions running", |all| {
        ["probe", "absent"]
            .iter()
            .all(|n| named(all, "extensions", n).is_some_and(|x| x["state"] == "running"))
    });
    e.dream(&["shutdown"]);

    // A directory that holds something is refused, and kept with --replace.
    let full = Env::new("clone-full");
    full.write("dreamer.yaml", "font:\n  size: 11\n");
    let refused = full.fails(&["env", "clone", &url]);
    assert!(
        refused.contains("already holds a configuration") && refused.contains("--replace"),
        "{refused}"
    );
    assert_eq!(
        std::fs::read_to_string(full.config().join("dreamer.yaml")).expect("kept"),
        "font:\n  size: 11\n"
    );
    let out = full.ok(&["env", "clone", &url, "--replace"]);
    let aside = out
        .lines()
        .find_map(|l| l.strip_prefix("moved what was there to "))
        .unwrap_or_else(|| panic!("no word of where it went: {out}"));
    assert!(aside.contains("config.before-clone-"), "{aside}");
    assert_eq!(
        std::fs::read_to_string(Path::new(aside).join("dreamer.yaml")).expect("aside"),
        "font:\n  size: 11\n"
    );
    assert!(
        std::fs::read_to_string(full.config().join("dreamer.yaml"))
            .expect("new")
            .contains("ayu-dark")
    );

    // An environment for a newer Dreamer, and a repository that is no
    // environment: nothing changes.
    let work = src.root.join("newer");
    src.git(&src.root, &["clone", "-q", &url, "newer"]);
    let toml = std::fs::read_to_string(work.join("env.toml")).expect("env.toml");
    let later: String = toml
        .lines()
        .map(|l| {
            if l.starts_with("dreamer = ") {
                "dreamer = \">=99.0\"\n".to_owned()
            } else {
                format!("{l}\n")
            }
        })
        .collect();
    assert_ne!(later, toml, "env.toml says which Dreamer it needs");
    std::fs::write(work.join("env.toml"), later).expect("write");
    src.git(&work, &["commit", "-q", "-am", "For a later Dreamer"]);
    let newer = src.root.join("newer.git").display().to_string();
    src.git(&src.root, &["init", "-q", "--bare", "-b", &branch, &newer]);
    src.git(&work, &["push", "-q", &newer, &branch]);
    let fresh = Env::new("clone-newer");
    std::fs::remove_dir_all(fresh.config()).expect("none");
    let refused = fresh.fails(&["env", "clone", &newer]);
    assert!(
        refused.contains("needs Dreamer >=99.0") && refused.contains("nothing was changed"),
        "{refused}"
    );
    assert!(!fresh.config().exists());
    let plain = src.root.join("plain");
    src.git(&src.root, &["init", "-q", "-b", &branch, "plain"]);
    std::fs::write(plain.join("README"), "hello\n").expect("file");
    src.git(&plain, &["add", "README"]);
    src.git(&plain, &["commit", "-q", "-m", "A file"]);
    let refused = fresh.fails(&["env", "clone", &plain.display().to_string()]);
    assert!(
        refused.contains("is not a Dreamer environment"),
        "{refused}"
    );
    assert!(!fresh.config().exists());
    let leftovers: Vec<_> = std::fs::read_dir(&fresh.root)
        .expect("root")
        .flatten()
        .map(|d| d.file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(".clone-"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

/// `env.lock`: a save writes what is installed and declared, by content;
/// a second save changes nothing; status says when the lock is behind the
/// files; `diff` puts an app upgrade in words; a save whose package is
/// not the one its lock names is refused by `restore`, with both hashes;
/// and two machines' locks merge on a pull.
#[test]
fn the_lock_follows_the_files_and_guards_what_a_restore_installs() {
    let e = Env::new("lock");
    let manifest = |version: &str| {
        format!(
            "schema_version = 1\nid = \"me.demo\"\nversion = \"{version}\"\ntitle = \"Demo\"\ncapabilities = [\"tmux.topology\"]\n\n[data.p]\nmethod = \"tmux.topology\"\npath = \"panes\"\n\n[view]\ntype = \"list\"\nsource = \"p\"\nfield = \"id\"\n"
        )
    };
    let extensions = |more: &str| {
        format!(
            "extensions:\n  - name: probe\n    argv: [{DREAM}, extension-probe{more}]\n    grant:\n      methods: [daemon.version]\n"
        )
    };
    let install = |env: &Env, version: &str| {
        let src = env.root.join(format!("src/demo-{version}"));
        std::fs::create_dir_all(&src).expect("src");
        std::fs::write(src.join("app.toml"), manifest(version)).expect("manifest");
        env.ok(&["app", "install", &src.display().to_string()]);
    };
    let lock = |env: &Env| std::fs::read_to_string(env.config().join("env.lock")).expect("lock");
    let entries = |env: &Env| -> Vec<serde_json::Value> {
        lock(env)
            .lines()
            .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {l}")))
            .collect()
    };
    let head = |env: &Env| {
        env.git(&env.config(), &["rev-parse", "--short", "HEAD"])
            .trim()
            .to_owned()
    };

    e.write("dreamer.yaml", "font:\n  size: 14\n");
    e.write(
        "startup.yaml",
        "scripts:\n  - name: hello\n    file: scripts/hello.luau\n    methods: [daemon.version]\n",
    );
    e.write("scripts/hello.luau", "local a = 1\n");
    e.write("extensions.yaml", &extensions(""));
    e.ok(&["env", "init"]);
    install(&e, "0.1.0");

    // The lock: a header, then a line each, sorted.
    let all = entries(&e);
    assert_eq!(all[0]["schema_version"], 1, "{all:?}");
    assert_eq!(all[0]["dreamer"], env!("CARGO_PKG_VERSION"));
    let kinds: Vec<&str> = all[1..].iter().filter_map(|x| x["kind"].as_str()).collect();
    assert_eq!(kinds, ["app", "extension", "script"], "{all:?}");
    let package = std::fs::read(e.config().join("packages/me.demo.dreamerapp")).expect("package");
    let sha = app_package::sha256_hex(&package);
    assert_eq!(all[1]["id"], "me.demo");
    assert_eq!(all[1]["version"], "0.1.0");
    assert_eq!(all[1]["sha256"], sha.as_str());
    assert_eq!(all[1]["source"], "local");
    assert_eq!(all[3]["name"], "hello");
    let status = e.ok(&["env", "status"]);
    assert!(
        status.contains("no changes since the last save") && !status.contains("env.lock"),
        "{status}"
    );

    // Saving with nothing changed writes nothing.
    let before = (lock(&e), head(&e));
    assert!(e.ok(&["env", "save"]).contains("nothing changed"));
    assert_eq!((lock(&e), head(&e)), before);

    // An edit puts the lock behind, in words, until the next save.
    e.write("scripts/hello.luau", "local a = 2\n");
    let status = e.ok(&["env", "status"]);
    assert!(
        status.contains("env.lock is behind the files") && status.contains("script hello changed"),
        "{status}"
    );
    e.ok(&["env", "save", "-m", "Edit the script"]);
    assert_ne!(lock(&e), before.0);
    assert!(!e.ok(&["env", "status"]).contains("env.lock"));
    let first = head(&e);
    let again = (lock(&e), head(&e));
    assert!(e.ok(&["env", "save"]).contains("nothing changed"));
    assert_eq!((lock(&e), head(&e)), again);

    // An upgrade, in words.
    install(&e, "0.2.0");
    let diff = e.ok(&["env", "diff", &first]);
    assert!(diff.contains("app me.demo 0.1.0 → 0.2.0"), "{diff}");
    let second = head(&e);

    // A save whose package is not the one its lock names: the old
    // package's bytes under the new lock, committed by hand.
    std::fs::write(e.config().join("packages/me.demo.dreamerapp"), &package).expect("swap");
    e.git(&e.config(), &["commit", "-q", "-am", "Another package"]);
    let altered = head(&e);
    // One of this machine's own saves comes back without asking.
    let back = e.ok(&["env", "restore", &second]);
    assert!(!back.contains("arrived"), "{back}");
    let refused = e.fails(&["env", "restore", &altered]);
    let named = app_package::sha256_hex(
        &std::fs::read(e.config().join("packages/me.demo.dreamerapp")).expect("now"),
    );
    assert!(
        refused.contains("the package of me.demo is not the one env.lock names")
            && refused.contains(&sha)
            && refused.contains(&named),
        "{refused}"
    );
    assert_ne!(sha, named);
    assert!(e.ok(&["app", "list"]).contains("0.2.0"));

    // Two machines change neighbouring lines of the lock; a pull merges
    // them, and the lock says what the files do.
    let branch = e
        .git(&e.config(), &["symbolic-ref", "--short", "HEAD"])
        .trim()
        .to_owned();
    let url = e.root.join("remote.git").display().to_string();
    e.git(&e.root, &["init", "-q", "--bare", "-b", &branch, &url]);
    e.ok(&["env", "publish", &url, "--allow", "extensions.yaml"]);
    let other = Env::new("lock-other");
    std::fs::remove_dir_all(other.config()).expect("none");
    other.ok(&["env", "clone", &url]);
    other.write("scripts/hello.luau", "local a = 3\n");
    other.ok(&["env", "save", "-m", "The script, elsewhere"]);
    other.ok(&["env", "push"]);
    e.write("extensions.yaml", &extensions(", --quiet"));
    e.ok(&["env", "save", "-m", "The extension, here"]);
    let out = e.ok(&["env", "pull"]);
    assert!(out.contains("took 1 save(s)"), "{out}");
    assert_eq!(
        std::fs::read_to_string(e.config().join("scripts/hello.luau")).expect("script"),
        "local a = 3\n"
    );
    let merged = entries(&e);
    assert_eq!(merged.len(), 4, "one line each after the merge: {merged:?}");
    let status = e.ok(&["env", "status"]);
    assert!(
        status.contains("no changes since the last save") && !status.contains("env.lock is behind"),
        "{status}"
    );
}

/// Prepared for publishing, with nothing sent anywhere: `dream app
/// publish` fails with the reason on a `local.` app, on one with no
/// license, and on a package holding a planted token; a complete app
/// passes every check and is told publishing is not available yet. A
/// version from a registry is listed with its source, shown as yanked,
/// and not installed.
#[test]
fn app_publish_runs_its_checks_and_sends_nothing() {
    let e = Env::new("app-publish");
    e.write("dreamer.yaml", "font:\n  size: 14\n");
    let install = |id: &str, package: &str, extra: Option<(&str, &str)>| {
        let name = id.replace('.', "-");
        let src = e.root.join("src").join(name);
        std::fs::create_dir_all(&src).expect("src");
        std::fs::write(
            src.join("app.toml"),
            format!(
                "schema_version = 1\nid = \"{id}\"\nversion = \"1.0.0\"\ntitle = \"Demo\"\ncapabilities = [\"tmux.topology\"]\n{package}\n[data.p]\nmethod = \"tmux.topology\"\npath = \"panes\"\n\n[view]\ntype = \"list\"\nsource = \"p\"\nfield = \"id\"\n"
            ),
        )
        .expect("manifest");
        if let Some((file, text)) = extra {
            std::fs::write(src.join(file), text).expect("extra");
        }
        e.ok(&["app", "install", &src.display().to_string()]);
    };
    const PACKAGE: &str = "\n[package]\ndescription = \"A demo\"\nlicense = \"MIT\"\n";

    install("local.mine", PACKAGE, None);
    let out = e.fails(&["app", "publish", "local.mine"]);
    assert!(
        out.contains("failed  the id has a namespace of its own")
            && out.contains("is in `local`")
            && out.contains("1 check(s) failed"),
        "{out}"
    );

    install("me.bare", "\n[package]\ndescription = \"A demo\"\n", None);
    let out = e.fails(&["app", "publish", "me.bare"]);
    assert!(
        out.contains("app.toml has no `license` under [package]")
            && out.contains("ok      the id has a namespace of its own"),
        "{out}"
    );

    let token = format!("ghp_{}", "a1B2".repeat(9));
    install(
        "me.leaky",
        PACKAGE,
        Some(("notes.md", &format!("How to run it.\n\ntoken: {token}\n"))),
    );
    let out = e.fails(&["app", "publish", "me.leaky"]);
    assert!(
        out.contains("failed  nothing private is in the package")
            && out.contains("notes.md:3: looks like a GitHub token"),
        "{out}"
    );

    install("me.good", PACKAGE, None);
    let out = e.ok(&["app", "publish", "me.good@1.0.0"]);
    assert_eq!(out.matches("  ok      ").count(), 6, "{out}");
    assert!(
        out.contains("ok      what is built is its sources'"),
        "{out}"
    );
    assert!(
        out.contains("every check passed. Publishing is not available yet")
            && out.contains("nothing was sent"),
        "{out}"
    );
    let v: serde_json::Value =
        serde_json::from_str(&e.ok(&["app", "publish", "me.good", "--json"])).expect("json");
    assert_eq!(v["ready"], true, "{v}");
    assert_eq!(v["published"], false, "{v}");

    // Versions a registry would serve: kept, shown, and not installed.
    let index = e.root.join("data/registry/index/me/good.json");
    let mut lines = std::fs::read_to_string(&index).expect("index");
    let served = [
        r#"{"version":"2.0.0","sha256":"aa","dreamer":null,"capabilities":[],"yanked":false,"source":"registry+https://apps.example/index","added":"2026-12-01T10:00:00Z","signature":"ed25519:c2ln"}"#,
        r#"{"version":"3.0.0","sha256":"bb","dreamer":null,"capabilities":[],"yanked":true,"source":"git+https://git.example/me/good.git#3f2a91c","added":"2026-12-02T10:00:00Z"}"#,
    ];
    for line in served {
        lines.push_str(line);
        lines.push('\n');
    }
    std::fs::write(&index, &lines).expect("write");
    let listed = e.ok(&["app", "versions", "me.good"]);
    assert!(
        listed.contains("from registry+https://apps.example/index")
            && listed.contains("yanked")
            && listed.contains("from git+https://git.example/me/good.git#3f2a91c"),
        "{listed}"
    );
    let v: serde_json::Value =
        serde_json::from_str(&e.ok(&["app", "versions", "me.good", "--json"])).expect("json");
    assert_eq!(v["versions"][1]["signature"], "ed25519:c2ln", "{v}");
    // The newest that is not yanked is a registry's this machine does not
    // read: it says so.
    for spec in ["me.good", "me.good@2.0.0"] {
        let refused = e.fails(&["app", "install", spec]);
        assert!(
            refused.contains("comes from the registry at https://apps.example/index")
                && refused.contains("is not held on this machine"),
            "{spec}: {refused}"
        );
    }
    // One from git whose package was never fetched says how to fetch it.
    let refused = e.fails(&["app", "install", "me.good@3.0.0"]);
    assert!(
        refused.contains("`dream app install https://git.example/me/good.git#3f2a91c`"),
        "{refused}"
    );
    assert!(e.ok(&["app", "list"]).contains("1.0.0"));
    // Installing again from its folder leaves the registry's lines as read.
    install("me.good", PACKAGE, None);
    let after = std::fs::read_to_string(&index).expect("index");
    for line in served {
        assert!(after.contains(line), "{after}");
    }
}
