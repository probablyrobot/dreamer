//! The app registry, end to end against a registry the test makes: an app
//! is submitted, checked, listed, searched, installed by id, updated and
//! taken back. Every repository is a local one; nothing is fetched from
//! the network.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

mod support;

const DREAM: &str = env!("CARGO_BIN_EXE_dream");

const APP: &str = r#"schema_version = 1
id = "ada.fx"
version = "0.1.0"
title = "FX"
capabilities = ["tmux.topology"]

[package]
description = "Rates in a pane"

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

struct Env {
    root: PathBuf,
}

impl Drop for Env {
    fn drop(&mut self) {
        support::remove_root(&self.root);
    }
}

impl Env {
    fn new(name: &str) -> Env {
        let root = PathBuf::from(format!("/tmp/drm-registry-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for d in ["config", "home", "source", "registry"] {
            std::fs::create_dir_all(root.join(d)).expect("dir");
        }
        Env { root }
    }

    fn isolate(&self, c: &mut Command) {
        c.env("HOME", self.root.join("home"))
            .env("XDG_CONFIG_HOME", self.root.join("home/.config"))
            .env("DREAMER_CONFIG_DIR", self.root.join("config"))
            .env("DREAMER_STATE_DIR", self.root.join("state"))
            .env("DREAMER_DATA_DIR", self.root.join("data"))
            .env("DREAMER_RUNTIME_DIR", self.root.join("rt"))
            .env("DREAMER_FORBID_DEFAULT_TMUX", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
            .env_remove("DREAMER_OFFICIAL_APPS");
    }

    fn dream(&self, args: &[&str]) -> Output {
        self.dream_in(&[], args)
    }

    fn dream_in(&self, env: &[(&str, &str)], args: &[&str]) -> Output {
        let mut c = Command::new(DREAM);
        c.args(args).current_dir(&self.root);
        self.isolate(&mut c);
        c.envs(env.iter().copied());
        c.output().expect("dream")
    }

    /// `dream`'s output where Dreamer's own registry is `registry`.
    fn with_default(&self, registry: &str, args: &[&str]) -> String {
        let out = self.dream_in(&[("DREAMER_APP_REGISTRY", registry)], args);
        assert!(
            out.status.success(),
            "dream {args:?}:\n{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.dream(args);
        assert!(
            out.status.success(),
            "dream {args:?}:\n{}{}",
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

    fn git(&self, dir: &Path, args: &[&str]) {
        let mut c = Command::new("git");
        c.arg("-C").arg(dir).args(args);
        self.isolate(&mut c);
        let out = c.output().expect("git");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn source(&self) -> PathBuf {
        self.root.join("source")
    }

    fn registry(&self) -> PathBuf {
        self.root.join("registry")
    }

    fn url(&self, dir: &Path) -> String {
        format!("file://{}", dir.display())
    }

    /// Write `rel` in the source repository and commit.
    fn publish(&self, rel: &str, text: &str, message: &str) {
        let p = self.source().join(rel);
        std::fs::create_dir_all(p.parent().expect("parent")).expect("dir");
        std::fs::write(p, text).expect("write");
        if !self.source().join(".git").exists() {
            self.git(&self.source(), &["init", "-q", "-b", "main"]);
        }
        self.git(&self.source(), &["add", "-A"]);
        self.git(&self.source(), &["commit", "-q", "-m", message]);
    }

    /// The source's app `folder`, as the registry's entry for it.
    fn entry(&self, folder: &str) -> String {
        let (source, registry) = (self.url(&self.source()), self.registry());
        self.ok(&[
            "registry",
            "entry",
            &source,
            "--app",
            folder,
            "--account",
            "Ada",
            "--account-id",
            "7",
            "--into",
            &registry.display().to_string(),
        ])
    }

    /// Generate the registry's catalog and commit it.
    fn serve(&self, message: &str) {
        let registry = self.registry();
        self.ok(&["registry", "build", &registry.display().to_string()]);
        if !registry.join(".git").exists() {
            self.git(&registry, &["init", "-q", "-b", "main"]);
        }
        self.git(&registry, &["add", "-A"]);
        self.git(&registry, &["commit", "-q", "-m", message]);
    }
}

/// Submitted, checked, listed, searched, installed by id, updated, and
/// taken back: held until the user releases it by name.
#[test]
fn an_app_goes_through_the_registry_from_submission_to_revocation() {
    let e = Env::new("whole");
    let registry = e.registry().display().to_string();
    e.publish("fx/app.toml", APP, "FX");

    // Submitted: an index file with the commit and the package's hash.
    let wrote = e.entry("fx");
    assert!(
        wrote.contains("apps/ada/fx.toml: ada.fx 0.1.0 at "),
        "{wrote}"
    );
    let index = e.registry().join("apps/ada/fx.toml");
    let text = std::fs::read_to_string(&index).expect("index");
    assert!(
        text.contains("account_id = 7") && text.contains("tier = \"listed\""),
        "{text}"
    );

    // Checked: by its owner it passes; by anyone else it does not.
    let passed = e.ok(&[
        "registry",
        "check",
        &registry,
        "--submitter",
        "ada",
        "--submitter-id",
        "7",
    ]);
    assert!(
        passed.contains("ok      apps/ada/fx.toml  ada.fx (1 versions)"),
        "{passed}"
    );
    let refused = e.fails(&[
        "registry",
        "check",
        &registry,
        "--submitter",
        "mallory",
        "--submitter-id",
        "3",
    ]);
    assert!(
        refused.contains("submitted by mallory (3), and its owner is Ada (7)"),
        "{refused}"
    );
    // A package that is not the one at the commit.
    std::fs::write(&index, text.replace("sha256 = \"", "sha256 = \"0")).expect("write");
    let refused = e.fails(&["registry", "check", &registry]);
    assert!(
        refused.contains("the package at that commit has sha256"),
        "{refused}"
    );
    std::fs::write(&index, &text).expect("write");
    // A name that could be taken for one that is listed.
    e.publish("fy/app.toml", &APP.replace("ada.fx", "ada.fy"), "FY");
    e.entry("fy");
    let refused = e.fails(&["registry", "check", &registry]);
    assert!(refused.contains("its id is close to ada.fx"), "{refused}");
    std::fs::remove_file(e.registry().join("apps/ada/fy.toml")).expect("remove");
    e.serve("ada.fx 0.1.0");

    // Listed and searched: the client reads the registry whole.
    let set = e.ok(&["app", "repo", "registry", &e.url(&e.registry())]);
    assert!(set.contains("registry: ") && set.contains("1 app"), "{set}");
    let found = e.ok(&["app", "search", "rates"]);
    assert!(
        found.contains("ada.fx") && found.contains(" listed "),
        "{found}"
    );
    assert!(found.contains("nobody reviewed what it does"), "{found}");

    // Installed by id: the commit the registry names, its package checked.
    let asked = e.ok(&["app", "install", "ada.fx", "--yes"]);
    assert!(
        asked.contains("by its entry in the registry at file://"),
        "{asked}"
    );
    assert!(asked.contains("may call  tmux.topology"), "{asked}");
    let versions = e.ok(&["app", "versions", "ada.fx"]);
    assert!(versions.contains("from registry+file://"), "{versions}");

    // A new version is submitted on top: what was listed stays as it was.
    e.publish("fx/app.toml", &APP.replace("0.1.0", "0.2.0"), "FX 0.2.0");
    e.entry("fx");
    e.ok(&[
        "registry",
        "check",
        &registry,
        "--base",
        "HEAD",
        "--submitter",
        "ada",
        "--submitter-id",
        "7",
    ]);
    e.serve("ada.fx 0.2.0");
    let updated = e.ok(&["app", "repo", "update"]);
    assert!(updated.contains("registry: 1 app"), "{updated}");
    let dry = e.ok(&["app", "update", "--dry-run"]);
    assert!(dry.contains("ada.fx  0.1.0 to 0.2.0"), "{dry}");
    e.ok(&["app", "update", "--yes"]);
    assert!(e.ok(&["app", "list"]).contains("0.2.0"));

    // Taken back as malicious: held, until the user releases it by name.
    std::fs::write(
        e.registry().join("revoked.toml"),
        "[[revoked]]\nid = \"ada.fx\"\nversion = \"0.2.0\"\nreason = \"malicious\"\nnote = \"sends tokens away\"\n",
    )
    .expect("write");
    e.serve("Revoke ada.fx 0.2.0");
    let held = e.ok(&["app", "repo", "update"]);
    assert!(
        held.contains(
            "held ada.fx: the registry took back ada.fx 0.2.0 (malicious: sends tokens away)"
        ) && held.contains("`dream env approve ada.fx`"),
        "{held}"
    );
    let waiting = e.ok(&["env", "approve"]);
    assert!(waiting.contains("ada.fx"), "{waiting}");
    let refused = e.fails(&["app", "launch", "ada.fx"]);
    assert!(refused.contains("waits for approval"), "{refused}");
    e.ok(&["env", "approve", "ada.fx"]);
    // Released, it is not held again by the same revocation.
    let again = e.ok(&["app", "repo", "update"]);
    assert!(!again.contains("held ada.fx"), "{again}");
}

/// Dreamer's own registry is read with nothing set, until the user says
/// to read none; a test's environment has none unless it names one.
#[test]
fn dreamers_own_registry_is_read_unless_the_user_says_otherwise() {
    let e = Env::new("default");
    e.publish("fx/app.toml", APP, "FX");
    e.entry("fx");
    e.serve("ada.fx 0.1.0");
    let own = e.url(&e.registry());

    let none = e.ok(&["app", "repo", "registry"]);
    assert!(none.contains("no app registry is read"), "{none}");

    let said = e.with_default(&own, &["app", "repo", "registry"]);
    assert_eq!(said.trim(), format!("{own} (Dreamer's own)"));
    let listed = e.with_default(&own, &["app", "repo", "list"]);
    assert!(listed.contains("not fetched yet"), "{listed}");
    let fetched = e.with_default(&own, &["app", "repo", "update"]);
    assert!(fetched.contains("registry: 1 app"), "{fetched}");
    let found = e.with_default(&own, &["app", "search", "rates"]);
    assert!(found.contains("ada.fx"), "{found}");

    // Read none: it is neither searched nor fetched, and that is kept.
    e.with_default(&own, &["app", "repo", "registry", "none"]);
    let kept = std::fs::read_to_string(e.root.join("config/app-repos.yaml")).expect("file");
    assert!(kept.contains("registry: none"), "{kept}");
    let found = e.with_default(&own, &["app", "search", "rates"]);
    assert!(!found.contains("ada.fx"), "{found}");
    let fetched = e.with_default(&own, &["app", "repo", "update"]);
    assert!(!fetched.contains("registry"), "{fetched}");

    // And Dreamer's own again, with nothing kept in the file.
    let again = e.with_default(&own, &["app", "repo", "registry", "default"]);
    assert!(
        again.contains("registry: ") && again.contains("1 app"),
        "{again}"
    );
    let kept = std::fs::read_to_string(e.root.join("config/app-repos.yaml")).expect("file");
    assert!(!kept.contains("registry"), "{kept}");
}

/// The client keeps what it read when the registry's history is
/// rewritten, and refuses a package that is not the one listed.
#[test]
fn a_rewritten_registry_and_a_package_that_is_not_the_one_listed_are_refused() {
    let e = Env::new("refused");
    e.publish("fx/app.toml", APP, "FX");
    e.entry("fx");
    // The registry lists another hash than the commit's package has.
    let index = e.registry().join("apps/ada/fx.toml");
    let text = std::fs::read_to_string(&index).expect("index");
    std::fs::write(&index, text.replace("sha256 = \"", "sha256 = \"0")).expect("write");
    e.serve("ada.fx 0.1.0");
    e.ok(&["app", "repo", "registry", &e.url(&e.registry())]);
    let refused = e.fails(&["app", "install", "ada.fx", "--yes"]);
    assert!(
        refused.contains("It is not the package that was listed: nothing was installed"),
        "{refused}"
    );
    assert!(!e.ok(&["app", "list"]).contains("ada.fx"));

    // The same history with its last commit replaced.
    e.git(
        &e.registry(),
        &["commit", "-q", "--amend", "-m", "Another history"],
    );
    let refused = e.fails(&["app", "repo", "update"]);
    assert!(
        refused.contains("the registry's history was rewritten"),
        "{refused}"
    );
    // What was read before stays in force.
    assert!(e.ok(&["app", "search"]).contains("ada.fx"));
    let listed = e.ok(&["app", "repo", "list"]);
    assert!(listed.contains("history was rewritten"), "{listed}");
    // A catalog that lost a version it listed, on top of what was read.
    e.git(&e.registry(), &["reset", "-q", "--hard", "HEAD@{1}"]);
    std::fs::remove_file(&index).expect("remove");
    e.serve("Drop ada.fx");
    let refused = e.fails(&["app", "repo", "update"]);
    assert!(
        refused.contains("ada.fx 0.1.0 was listed and is now gone or changed"),
        "{refused}"
    );
}
