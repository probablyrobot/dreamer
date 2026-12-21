//! Window apps against a real daemon and an isolated tmux: a package's
//! `window.yaml` opens as one window whose view panes show the instance's
//! views and whose terminals the app reads by role, within a grant of only
//! those terminals. After that the window is tmux's: closing a view pane
//! leaves the rest, and closing the last one stops the instance and leaves
//! its terminals.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use api::{Request, Response};
use tmux_backend::TmuxServer;
use tmux_backend::server::tmux_program;

const APP: &str = env!("CARGO_BIN_EXE_dreamer-termapp");

const MANIFEST: &str = r#"
schema_version = 2
id = "test.window"
version = "0.1.0"
title = "Window"
capabilities = ["terminal.read"]

[script]
source = "app.ts"
"#;

/// The main view shows the `train` terminal and reads any pane typed into
/// its field; `log` is a second view.
const APP_TS: &str = r#"import { app, ui, dreamer } from "dreamer";

const roles = app.panes();

app({
  state: { said: "" },
  view: (s: { said: string }) =>
    ui.column({ key: "main", children: [
      ui.input({ key: "probe", onSubmit: async (v, ctx) => {
        try {
          await dreamer.terminal.read({ pane: Number(v) });
          ctx.set({ said: "read " + v });
        } catch (e) {
          ctx.set({ said: "refused " + v + ": " + String(e) });
        }
      }}),
      ui.terminal({ key: "out", pane: roles.train }),
      ui.text({ key: "said", text: s.said }),
    ]}),
  views: {
    log: () => ui.text({ key: "log", text: "the log view" }),
  },
});
"#;

const WINDOW: &str = r#"name: tuning
layout:
  split: horizontal
  panes:
    - view: main
      size: 40%
    - split: vertical
      panes:
        - role: train
          title: training
          run: "echo TRAIN-READY"
        - view: log
"#;

struct Setup {
    root: PathBuf,
    tmux: TmuxServer,
    daemon: Child,
}

impl Drop for Setup {
    fn drop(&mut self) {
        let _ = Command::new("kill")
            .arg(self.daemon.id().to_string())
            .status();
        let _ = self.daemon.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn beside(name: &str, package: &str) -> PathBuf {
    let p = PathBuf::from(APP).parent().expect("target dir").join(name);
    assert!(p.exists(), "{} is missing; build {package}", p.display());
    p
}

fn private(dir: &Path) {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::create_dir_all(dir).expect("dir");
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).expect("mode");
}

/// A daemon on `root`'s private directories and `tmux`'s server.
fn spawn_daemon(root: &Path, tmux: &TmuxServer) -> Child {
    Command::new(beside("dreamerd", "dreamer-server"))
        .args(["--background", "--tmux-socket", tmux.socket(), "--tmux"])
        .arg(tmux_program())
        .env("DREAMER_RUNTIME_DIR", root.join("rt"))
        .env("DREAMER_STATE_DIR", root.join("st"))
        .env("DREAMER_CONFIG_DIR", root.join("config"))
        .env("DREAMER_DATA_DIR", root.join("data"))
        .env("DREAMER_FORBID_DEFAULT_TMUX", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("dreamerd")
}

fn setup() -> Setup {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let root = PathBuf::from(format!(
        "/tmp/drm-windows-{}-{}",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&root);
    private(&root);
    for d in ["rt", "st", "config", "data", "home"] {
        private(&root.join(d));
    }
    let tmux = TmuxServer::start(160, 40, "/bin/sh").expect("tmux");
    let daemon = spawn_daemon(&root, &tmux);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !root.join("rt/dreamerd.sock").exists() {
        assert!(Instant::now() < deadline, "daemon never started");
        std::thread::sleep(Duration::from_millis(50));
    }
    Setup { root, tmux, daemon }
}

fn package(dir: &Path, manifest: &str, ts: Option<&str>, window: &str) {
    std::fs::create_dir_all(dir).expect("dir");
    std::fs::write(dir.join("app.toml"), manifest).expect("manifest");
    std::fs::write(dir.join("window.yaml"), window).expect("window.yaml");
    if let Some(ts) = ts {
        std::fs::write(dir.join("app.ts"), ts).expect("app.ts");
        // Builds `build/app.js` from it.
        let out = Command::new(beside("dream", "dreamer-cli"))
            .args(["app", "check"])
            .arg(dir)
            .env("DREAMER_CONFIG_DIR", dir.join("config"))
            .env("DREAMER_FORBID_DEFAULT_TMUX", "1")
            .output()
            .expect("dream app check");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

fn tmux(s: &Setup, args: &[&str]) -> String {
    let out = Command::new(tmux_program())
        .args(["-L", s.tmux.socket()])
        .args(args)
        .output()
        .expect("tmux");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn open(dir: &Path, window: &str) -> Request {
    Request::AppsOpenWindow(api::OpenWindowApp {
        app_id: "test.window".into(),
        grant: Some(api::Grant {
            methods: vec!["terminal.read".into()],
            ..api::Grant::default()
        }),
        argv: vec![
            APP.into(),
            "--instance".into(),
            dir.join("app.toml").display().to_string(),
        ],
        cwd: Some(dir.display().to_string()),
        layout: window.into(),
        ..api::OpenWindowApp::default()
    })
}

async fn tree(c: &client::Client, instance: &str, view: &str) -> Option<(view_tree::Frame, bool)> {
    let answer = c
        .call(Request::AppsTree(api::AppTreeQuery {
            instance: instance.into(),
            view: view.into(),
            wait_ms: Some(0),
            ..api::AppTreeQuery::default()
        }))
        .await;
    let Ok(Response::AppsTree(t)) = answer else {
        return None;
    };
    let mut m = view_tree::Mirror::default();
    m.take(t.seq, &t.tree, &t.patches).ok()?;
    m.frame.map(|f| (f, t.live))
}

async fn until<T>(what: &str, f: impl AsyncFnMut() -> Option<T>) -> T {
    within(20, what, f).await
}

async fn within<T>(seconds: u64, what: &str, mut f: impl AsyncFnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        if let Some(v) = f().await {
            return v;
        }
        assert!(Instant::now() < deadline, "never: {what}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn said(f: &view_tree::Frame) -> String {
    match f.root.find("said").map(|n| &n.kind) {
        Some(view_tree::Kind::Text { text }) => text.clone(),
        _ => String::new(),
    }
}

async fn instances(c: &client::Client) -> Vec<api::AppInstance> {
    match c.call(Request::AppsInstances(api::Empty {})).await {
        Ok(Response::AppsInstances(l)) => l.instances,
        other => panic!("instances: {other:?}"),
    }
}

#[test]
fn a_window_app_opens_its_layout_reads_its_terminal_by_role_and_ends_with_its_last_view() {
    let s = setup();
    let dir = s.root.join("tuning");
    package(&dir, MANIFEST, Some(APP_TS), WINDOW);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let c = client::Client::connect(&s.root.join("rt/dreamerd.sock"), "test")
            .await
            .expect("connect");
        let Response::AppsOpenWindow(w) = c.call(open(&dir, WINDOW)).await.expect("open") else {
            panic!("not opened");
        };
        assert!(!w.existing);
        let [main, train, log] = w.panes[..] else {
            panic!("three panes: {:?}", w.panes);
        };
        // One window of three panes, laid out as declared: the main view
        // on the left, the terminal over the log view on the right.
        let listed = tmux(
            &s,
            &[
                "list-panes",
                "-t",
                &format!("@{}", w.window),
                "-F",
                "#{pane_id} #{pane_left} #{pane_top} #{@dreamer_view} #{pane_title}",
            ],
        );
        let rows: Vec<Vec<&str>> = listed.lines().map(|l| l.split(' ').collect()).collect();
        assert_eq!(rows.len(), 3, "{listed}");
        let row = |p: u32| {
            rows.iter()
                .find(|r| r[0] == format!("%{p}"))
                .unwrap_or_else(|| panic!("%{p} in {listed}"))
                .clone()
        };
        assert_eq!(row(main)[1], "0", "{listed}");
        assert_eq!(row(main)[3], format!("{}/", w.instance), "{listed}");
        assert_eq!(row(log)[3], format!("{}/log", w.instance), "{listed}");
        assert!(
            row(train)[3].is_empty() && row(train)[4] == "training",
            "{listed}"
        );
        assert!(
            row(train)[1] == row(log)[1] && row(train)[2] < row(log)[2],
            "{listed}"
        );
        let target = format!("@{}", w.window);
        assert_eq!(
            tmux(
                &s,
                &["display-message", "-p", "-t", &target, "#{window_name}"]
            )
            .trim(),
            "tuning"
        );

        // The app knows its terminal by role and shows it, within its grant.
        let (f, _) = until("the main view shows the train terminal", async || {
            let (f, live) = tree(&c, &w.instance, "").await?;
            match &f.root.find("out")?.kind {
                view_tree::Kind::Terminal { pane, refused } if live && *pane == train => {
                    assert!(refused.is_empty(), "{refused}");
                    Some((f, live))
                }
                _ => None,
            }
        })
        .await;
        assert_eq!(said(&f), "");
        let described = instances(&c).await;
        let me = described
            .iter()
            .find(|i| i.instance == w.instance)
            .expect("listed");
        assert_eq!(me.window, Some(w.window));
        assert_eq!(
            me.roles,
            vec![api::AppRole {
                role: "train".into(),
                pane: train
            }]
        );

        // A pane the user splits in afterwards is outside its grant; its
        // own terminal is not.
        let added = tmux(
            &s,
            &[
                "split-window",
                "-d",
                "-P",
                "-F",
                "#{pane_id}",
                "-t",
                &format!("%{train}"),
            ],
        );
        let added: u32 = added
            .trim()
            .trim_start_matches('%')
            .parse()
            .expect("pane id");
        let probe = |pane: u32| {
            let c = &c;
            let instance = w.instance.clone();
            async move {
                for input in [
                    api::AppInput {
                        text: Some(pane.to_string()),
                        ..api::AppInput::default()
                    },
                    api::AppInput {
                        key: "Enter".into(),
                        ..api::AppInput::default()
                    },
                ] {
                    c.call(Request::AppsInput(api::AppInput {
                        instance: instance.clone(),
                        ..input
                    }))
                    .await
                    .expect("input");
                }
            }
        };
        // The field, first in the view, has the focus.
        assert_eq!(f.focus.as_deref(), Some("probe"));
        probe(added).await;
        let refused = until("the added pane refused", async || {
            let (f, _) = tree(&c, &w.instance, "").await?;
            let s = said(&f);
            s.starts_with(&format!("refused {added}")).then_some(s)
        })
        .await;
        assert!(
            refused.contains(&format!("%{added}")) || refused.contains("grant"),
            "{refused}"
        );

        // Closing one view pane leaves the rest running.
        tmux(&s, &["kill-pane", "-t", &format!("%{log}")]);
        tokio::time::sleep(Duration::from_millis(800)).await;
        assert!(
            instances(&c).await.iter().any(|i| i.instance == w.instance),
            "the instance stopped with one of its views"
        );
        // Closing the last stops the instance; its terminal stays.
        tmux(&s, &["kill-pane", "-t", &format!("%{main}")]);
        until("the instance stopped with its last view", async || {
            (!instances(&c).await.iter().any(|i| i.instance == w.instance)).then_some(())
        })
        .await;
        let left = tmux(&s, &["list-panes", "-a", "-F", "#{pane_id}"]);
        assert!(left.lines().any(|l| l == format!("%{train}")), "{left}");

        // Opening it again selects the window that is open; another is
        // opened only when asked for.
        let again = |layout: String, another: bool| {
            let Request::AppsOpenWindow(mut r) = open(&dir, &layout) else {
                unreachable!()
            };
            r.another = another;
            let c = &c;
            async move {
                match c.call(Request::AppsOpenWindow(r)).await.expect("open") {
                    Response::AppsOpenWindow(w) => w,
                    other => panic!("not opened: {other:?}"),
                }
            }
        };
        let a = again(WINDOW.into(), false).await;
        let b = again(WINDOW.into(), false).await;
        assert!(!a.existing && b.existing, "{a:?} {b:?}");
        assert!(a.window == b.window && a.instance == b.instance && !b.restarted);
        let other = again(WINDOW.into(), true).await;
        assert!(
            other.window != a.window && other.instance != a.instance && !other.existing,
            "{other:?}"
        );
        // With `single: true` there is one, even when another is asked
        // for. (The layout differs from the open windows', so the first
        // of them is replaced by it.)
        let single = format!("single: true\n{WINDOW}");
        let c1 = again(single.clone(), false).await;
        assert!(c1.replaced.is_some() && !c1.existing, "{c1:?}");
        let c2 = again(single, true).await;
        assert!(
            c2.existing && c2.instance == c1.instance && c2.window == c1.window,
            "{c2:?}"
        );
        let active = tmux(&s, &["display-message", "-p", "#{window_id}"]);
        assert_eq!(active.trim(), format!("@{}", c2.window));
    });
}

#[test]
fn check_refuses_a_window_whose_view_the_app_does_not_have_with_the_line() {
    let s = setup();
    let dir = s.root.join("tree");
    let manifest = "schema_version = 2\nid = \"test.tree\"\nversion = \"0.1.0\"\ntitle = \"Tree\"\n\
         root = \"main\"\n\n[views]\ncharts = \"big\"\n\n\
         [nodes.main]\ntype = \"button\"\nlabel = \"MAIN\"\n\n\
         [nodes.big]\ntype = \"button\"\nlabel = \"CHARTS\"\n";
    let check = |window: &str| {
        package(&dir, manifest, None, window);
        Command::new(beside("dream", "dreamer-cli"))
            .args(["app", "check"])
            .arg(&dir)
            .env("DREAMER_CONFIG_DIR", s.root.join("config"))
            .env("DREAMER_FORBID_DEFAULT_TMUX", "1")
            .output()
            .expect("dream app check")
    };
    let out = check("panes:\n  - view: main\n  - view: charts\n  - role: shell\n");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    for (window, said) in [
        (
            "panes:\n  - view: main\n  - view: nope\n",
            "window.yaml:3: the app has no view `nope`",
        ),
        ("panes:\n  - view: main\n  - roll: x\n", "window.yaml:3"),
        (
            "panes:\n  - view: main\n  - role: a\n  - role: a\n",
            "two terminals have the role `a`",
        ),
        ("panes:\n  - role: a\n", "at least one of its views"),
    ] {
        let out = check(window);
        let text = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{window}");
        assert!(text.contains(said), "{window}: {text}");
    }
}

/// `dream` on the test's daemon and private directories.
fn dream(s: &Setup, args: &[&str]) -> std::process::Output {
    Command::new(beside("dream", "dreamer-cli"))
        .args(args)
        .env("HOME", s.root.join("home"))
        .env("DREAMER_RUNTIME_DIR", s.root.join("rt"))
        .env("DREAMER_STATE_DIR", s.root.join("st"))
        .env("DREAMER_CONFIG_DIR", s.root.join("config"))
        .env("DREAMER_DATA_DIR", s.root.join("data"))
        .env("DREAMER_FORBID_DEFAULT_TMUX", "1")
        .env("EDITOR", "true")
        .env_remove("VISUAL")
        .output()
        .expect("dream")
}

fn said_by(out: &std::process::Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// The window `dream app launch` reported, and its panes as
/// `(left, title)`, sorted.
fn launched(s: &Setup, out: &std::process::Output) -> (String, Vec<(u32, String)>) {
    let text = said_by(out);
    assert!(out.status.success(), "{text}");
    let window = text
        .split_whitespace()
        .find(|w| w.starts_with('@'))
        .unwrap_or_else(|| panic!("no window in {text}"))
        .to_owned();
    (window.clone(), layout_of(s, &window))
}

fn layout_of(s: &Setup, window: &str) -> Vec<(u32, String)> {
    let listed = tmux(
        s,
        &[
            "list-panes",
            "-t",
            window,
            "-F",
            "#{pane_left} #{pane_title}",
        ],
    );
    let mut panes: Vec<(u32, String)> = listed
        .lines()
        .filter_map(|l| {
            let (left, title) = l.split_once(' ')?;
            Some((left.parse().ok()?, title.to_owned()))
        })
        .collect();
    panes.sort();
    panes
}

/// Where the `training` terminal is: at the left edge or not.
fn train_left(panes: &[(u32, String)]) -> bool {
    panes.iter().any(|(left, t)| *left == 0 && t == "training")
}

const MINE: &str = r#"name: tuning
layout:
  split: horizontal
  panes:
    - role: train
      title: training
      run: "echo TRAIN-READY"
      size: 40%
    - split: vertical
      panes:
        - view: main
        - view: log
"#;

#[test]
fn a_layout_changed_by_hand_opens_new_windows_and_a_bad_one_leaves_the_packages() {
    let s = setup();
    let dir = s.root.join("tuning");
    package(&dir, MANIFEST, Some(APP_TS), WINDOW);
    let out = dream(
        &s,
        &[
            "app",
            "install",
            &dir.display().to_string(),
            "--name",
            "tuning",
        ],
    );
    assert!(out.status.success(), "{}", said_by(&out));
    let mine = s.root.join("config/windows/test.window.yaml");

    // The package's layout: the terminal is on the right.
    let shown = said_by(&dream(&s, &["app", "window", "show", "tuning"]));
    assert!(shown.contains("the package's layout"), "{shown}");
    let (_, theirs) = launched(&s, &dream(&s, &["app", "launch", "tuning"]));
    assert!(!train_left(&theirs), "{theirs:?}");

    // `edit` starts from the package's layout (the editor here changes
    // nothing); the user's layout moves the terminal to the left.
    let out = dream(&s, &["app", "window", "edit", "tuning"]);
    assert!(out.status.success(), "{}", said_by(&out));
    assert_eq!(std::fs::read_to_string(&mine).expect("copied"), WINDOW);
    std::fs::write(&mine, MINE).expect("mine");
    let shown = said_by(&dream(&s, &["app", "window", "show", "tuning", "--json"]));
    assert!(shown.contains("\"source\":\"user\""), "{shown}");
    let (first, ours) = launched(&s, &dream(&s, &["app", "launch", "tuning", "--new"]));
    assert!(train_left(&ours), "{ours:?}");

    // A layout that does not validate is reported with its file and line,
    // by `config check` and at launch, and the package's opens.
    std::fs::write(&mine, "panes:\n  - view: main\n  - roll: x\n").expect("bad");
    let out = dream(&s, &["config", "check"]);
    let text = said_by(&out);
    assert!(!out.status.success(), "{text}");
    assert!(
        text.contains("test.window.yaml") && text.contains("line 3"),
        "{text}"
    );
    let out = dream(&s, &["app", "launch", "tuning", "--new"]);
    let text = said_by(&out);
    assert!(text.contains("test.window.yaml:3"), "{text}");
    let (_, fallback) = launched(&s, &out);
    assert!(!train_left(&fallback), "{fallback:?}");

    // An open window is tmux's: changing the layout left it as it was.
    assert_eq!(layout_of(&s, &first), ours);

    // `reset` brings the package's layout back.
    let out = dream(&s, &["app", "window", "reset", "tuning"]);
    assert!(out.status.success() && !mine.exists(), "{}", said_by(&out));
    let shown = said_by(&dream(&s, &["app", "window", "show", "tuning"]));
    assert!(shown.contains("the package's layout"), "{shown}");
    let out = dream(&s, &["config", "check"]);
    assert!(out.status.success(), "{}", said_by(&out));
}

fn windows(s: &Setup) -> Vec<String> {
    tmux(s, &["list-windows", "-a", "-F", "#{window_id}"])
        .lines()
        .map(str::to_owned)
        .collect()
}

fn window_instances(s: &Setup) -> Vec<api::AppInstance> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let c = client::Client::connect(&s.root.join("rt/dreamerd.sock"), "test")
            .await
            .expect("connect");
        instances(&c).await
    })
}

/// The text of the `log` view of `instance`, once it is live and says
/// something.
fn log_view(s: &Setup, instance: &str) -> String {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let c = client::Client::connect(&s.root.join("rt/dreamerd.sock"), "test")
            .await
            .expect("connect");
        until("the log view", async || {
            let (f, live) = tree(&c, instance, "log").await?;
            match f.root.find("log").map(|n| &n.kind) {
                Some(view_tree::Kind::Text { text }) if live => Some(text.clone()),
                _ => None,
            }
        })
        .await
    })
}

/// Launching a window app again does not pile up windows: the open one
/// is selected; a new install starts the app again in place, with its
/// window, panes and terminal as they were; a changed layout takes the
/// old window's place; and `--new` opens a second window.
#[test]
fn launching_a_window_app_again_keeps_to_one_window() {
    let s = setup();
    let dir = s.root.join("tuning");
    package(&dir, MANIFEST, Some(APP_TS), WINDOW);
    let install = |dev: bool| {
        let dir = dir.display().to_string();
        let mut args = vec!["app", "install", dir.as_str(), "--name", "tuning"];
        if dev {
            args.push("--dev");
        }
        let out = dream(&s, &args);
        assert!(out.status.success(), "{}", said_by(&out));
    };
    install(false);
    let before = windows(&s).len();

    let out = dream(&s, &["app", "launch", "tuning"]);
    let (window, panes) = launched(&s, &out);
    assert!(
        said_by(&out).contains("opened test.window"),
        "{}",
        said_by(&out)
    );
    assert_eq!(windows(&s).len(), before + 1);
    // The instance is listed before its program is started, with no
    // process yet (#797): the one to compare later launches with is the
    // listing that has it.
    let deadline = Instant::now() + Duration::from_secs(20);
    let one = loop {
        let mut now = window_instances(&s);
        assert_eq!(now.len(), 1, "one instance: {now:?}");
        if now[0].pid.is_some() {
            break now.remove(0);
        }
        assert!(
            Instant::now() < deadline,
            "the instance's program was never started: {now:?}"
        );
        std::thread::sleep(Duration::from_millis(100));
    };
    let instance = one.instance.clone();
    assert_eq!(log_view(&s, &instance), "the log view");
    let pane_ids = |w: &str| tmux(&s, &["list-panes", "-t", w, "-F", "#{pane_id}"]);
    let ids = pane_ids(&window);
    // The terminal ran its command once; a marker typed into it stays.
    let train = one
        .roles
        .iter()
        .find(|r| r.role == "train")
        .expect("role")
        .pane;
    // The role's pane runs tmux's default shell, which is whatever the
    // machine gives (zsh, say), so there is no known prompt to wait for.
    // The marker is only looked for on the screen, wherever on a line.
    tmux(
        &s,
        &[
            "send-keys",
            "-t",
            &format!("%{train}"),
            "echo KEPT-$((40+2))",
            "Enter",
        ],
    );

    // Again, nothing changed: the same window, and nothing started.
    let out = dream(&s, &["app", "launch", "tuning"]);
    let text = said_by(&out);
    assert!(
        text.contains("selected the window") && text.contains(&window),
        "{text}"
    );
    assert_eq!(windows(&s).len(), before + 1);
    let now = window_instances(&s);
    assert_eq!(now.len(), 1);
    assert_eq!(
        (now[0].instance.as_str(), now[0].pid),
        (instance.as_str(), one.pid)
    );

    // A new install: the app starts again in place and shows its new
    // code. The window, its panes and what its terminal ran are as before.
    package(
        &dir,
        MANIFEST,
        Some(&APP_TS.replace("the log view", "the log view, again")),
        WINDOW,
    );
    install(true);
    let out = dream(&s, &["app", "launch", "tuning"]);
    let text = said_by(&out);
    assert!(
        text.contains("started test.window again") && text.contains(&window),
        "{text}"
    );
    assert_eq!(log_view(&s, &instance), "the log view, again");
    assert_eq!(windows(&s).len(), before + 1);
    assert_eq!(pane_ids(&window), ids);
    assert_eq!(layout_of(&s, &window), panes);
    assert!(
        screen(&s, train).contains("KEPT-42"),
        "{}",
        screen(&s, train)
    );
    let now = window_instances(&s);
    assert_eq!(now.len(), 1);
    assert_eq!(now[0].instance, instance);
    assert_ne!(now[0].pid, one.pid);
    assert_eq!(
        now[0].restarts, one.restarts,
        "started again on purpose, not a failure"
    );
    // And once more with nothing new: selected.
    let text = said_by(&dream(&s, &["app", "launch", "tuning"]));
    assert!(text.contains("selected the window"), "{text}");

    // A changed layout: the new window takes the old one's place, and the
    // old one is closed with its instance.
    std::fs::write(s.root.join("config/windows/test.window.yaml"), MINE).unwrap_or_else(|_| {
        std::fs::create_dir_all(s.root.join("config/windows")).expect("dir");
        std::fs::write(s.root.join("config/windows/test.window.yaml"), MINE).expect("mine");
    });
    let out = dream(&s, &["app", "launch", "tuning"]);
    let text = said_by(&out);
    let (second, moved) = launched(&s, &out);
    assert!(
        text.contains(&format!("in place of window {window}")),
        "{text}"
    );
    assert!(train_left(&moved) && second != window, "{moved:?}");
    let open = windows(&s);
    assert_eq!(open.len(), before + 1, "{open:?}");
    assert!(
        !open.contains(&window) && open.contains(&second),
        "{open:?}"
    );
    let now = window_instances(&s);
    assert_eq!(now.len(), 1, "{now:?}");
    assert_ne!(now[0].instance, instance);

    // `--new` opens another, with another instance.
    let out = dream(&s, &["app", "launch", "tuning", "--new"]);
    let (third, _) = launched(&s, &out);
    assert!(third != second && windows(&s).len() == before + 2);
    assert_eq!(window_instances(&s).len(), 2);
    // A pane app has no window to keep to.
    let out = dream(&s, &["app", "launch", "nothing-here", "--new"]);
    assert!(!out.status.success());
}

/// A pane app with nothing to read: one button.
const PAD: &str = "schema_version = 2\nid = \"test.pad\"\nversion = \"0.1.0\"\ntitle = \"Pad\"\n\
     root = \"main\"\n\n[nodes.main]\ntype = \"button\"\nlabel = \"PAD\"\n";

#[test]
fn a_workspace_runs_a_pane_app_and_a_window_app_and_a_missing_one_stops_it_first() {
    let s = setup();
    let tuning = s.root.join("tuning");
    package(&tuning, MANIFEST, Some(APP_TS), WINDOW);
    let pad = s.root.join("pad");
    std::fs::create_dir_all(&pad).expect("pad");
    std::fs::write(pad.join("app.toml"), PAD).expect("pad manifest");
    for (dir, name) in [(&tuning, "tuning"), (&pad, "pad")] {
        let out = dream(
            &s,
            &["app", "install", &dir.display().to_string(), "--name", name],
        );
        assert!(out.status.success(), "{}", said_by(&out));
    }
    let file = s.root.join("ws.yaml");
    std::fs::write(
        &file,
        "version: 1\nname: ws\nwindows:\n  - name: shell\n    panes:\n      - run: \"\"\n      - app: pad\n        title: pad\n  - app: tuning\n    name: tune\n",
    )
    .expect("workspace");
    let file = file.display().to_string();

    // `check` lists each app's grant.
    let out = dream(&s, &["workspace", "check", &file]);
    let text = said_by(&out);
    assert!(out.status.success(), "{text}");
    assert!(text.contains("app pad (test.pad); grant:"), "{text}");
    assert!(
        text.contains("window app tuning (test.window); grant: terminal.read"),
        "{text}"
    );

    // `up` makes the session with the pane app in its pane and the window
    // app's window in its place.
    let up = |file: &str| {
        dream(
            &s,
            &[
                "workspace",
                "up",
                file,
                "-L",
                s.tmux.socket(),
                "--tmux",
                &tmux_program().display().to_string(),
            ],
        )
    };
    let out = up(&file);
    let text = said_by(&out);
    assert!(out.status.success(), "{text}");
    assert!(text.contains("launched pad in pane %"), "{text}");
    let windows = tmux(&s, &["list-windows", "-t", "=ws", "-F", "#{window_name}"]);
    assert_eq!(
        windows.lines().collect::<Vec<_>>(),
        ["shell", "tune"],
        "{windows}"
    );

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let c = client::Client::connect(&s.root.join("rt/dreamerd.sock"), "test")
            .await
            .expect("connect");
        // The pad registered in the pane titled `pad`, which kept its
        // place beside the shell.
        let pad_pane: u32 = tmux(
            &s,
            &[
                "list-panes",
                "-t",
                "=ws:shell",
                "-F",
                "#{pane_title} #{pane_id}",
            ],
        )
        .lines()
        .find_map(|l| l.strip_prefix("pad %")?.trim().parse().ok())
        .expect("the pad's pane");
        until("the pad registered in its pane", async || {
            let Ok(Response::TmuxTopology(t)) = c
                .call(Request::TmuxTopology(api::TopologyParams::default()))
                .await
            else {
                return None;
            };
            t.panes
                .iter()
                .find(|p| p.id == pad_pane)
                .and_then(|p| p.app.as_ref())
                .filter(|a| a.app_id == "test.pad")
                .map(drop)
        })
        .await;
        let listed = instances(&c).await;
        assert!(
            listed
                .iter()
                .any(|i| i.app_id == "test.window" && i.window.is_some()),
            "{listed:?}"
        );
    });

    // An app that is not installed stops `up` before anything is made.
    let missing = s.root.join("missing.yaml");
    std::fs::write(
        &missing,
        "version: 1\nname: ws2\nwindows:\n  - panes:\n      - run: \"\"\n      - app: nope\n",
    )
    .expect("workspace");
    let out = up(&missing.display().to_string());
    let text = said_by(&out);
    assert!(!out.status.success(), "{text}");
    assert!(
        text.contains("missing.yaml:6: app `nope` is not installed"),
        "{text}"
    );
    let sessions = tmux(&s, &["list-sessions", "-F", "#{session_name}"]);
    assert!(!sessions.lines().any(|l| l == "ws2"), "{sessions}");
}

/// A count, shown by every pane of a pinned app; Enter on its button
/// counts. Plain JavaScript, which runs as written.
const COUNTER: &str = "schema_version = 2\nid = \"test.counter\"\nversion = \"0.1.0\"\ntitle = \"Counter\"\n\n[script]\nsource = \"app.js\"\n";
const COUNTER_JS: &str = r#"import { app, ui } from "dreamer";

app({
  state: { n: 0 },
  view: (s) => ui.button({ key: "add", label: "count " + s.n, onPress: (ctx) => ({ n: ctx.state.n + 1 }) }),
});
"#;

/// Each pane of pin `name`, with its window and view tag.
fn pin_panes(s: &Setup, name: &str) -> Vec<(String, String, String)> {
    tmux(
        s,
        &[
            "list-panes",
            "-a",
            "-F",
            "#{window_id} #{pane_id} #{@dreamer_pin} #{@dreamer_view}",
        ],
    )
    .lines()
    .filter_map(|l| {
        let f: Vec<&str> = l.split(' ').collect();
        (f.len() == 4 && f[2] == name).then(|| (f[0].to_owned(), f[1].to_owned(), f[3].to_owned()))
    })
    .collect()
}

#[test]
fn a_pinned_app_runs_once_with_a_view_pane_in_each_new_window() {
    let s = setup();
    let dir = s.root.join("counter");
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::write(dir.join("app.toml"), COUNTER).expect("manifest");
    std::fs::write(dir.join("app.js"), COUNTER_JS).expect("app.js");
    let out = dream(
        &s,
        &[
            "app",
            "install",
            &dir.display().to_string(),
            "--name",
            "counter",
        ],
    );
    assert!(out.status.success(), "{}", said_by(&out));
    let settings = s.root.join("config/dreamer.yaml");
    std::fs::write(
        &settings,
        "pinned:\n  - app: counter\n    name: count\n    size: 30%\n  - app: nope\n    name: gone\n",
    )
    .expect("settings");
    // `config check` reports the app that is not installed.
    let out = dream(&s, &["config", "check"]);
    let text = said_by(&out);
    assert!(!out.status.success(), "{text}");
    assert!(
        text.contains("✓ pinned `count`") && text.contains("app `nope` is not installed"),
        "{text}"
    );

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let c = client::Client::connect(&s.root.join("rt/dreamerd.sock"), "test")
            .await
            .expect("connect");
        let pins = async || match c.call(Request::PinsList(api::PinsRequest::default())).await {
            Ok(Response::PinsList(l)) => l.pins,
            other => panic!("pins: {other:?}"),
        };
        until("the pins in force", async || {
            (pins().await.len() == 2).then_some(())
        })
        .await;

        // Two new windows: each gets a view pane of the one instance.
        for _ in 0..2 {
            tmux(&s, &["new-window", "-d"]);
        }
        // A pin's pane is tagged as the pin's first and as the view it
        // shows next: wait for both, not for the first alone.
        let panes = until("a view pane in each new window", async || {
            let p = pin_panes(&s, "count");
            (p.len() == 2 && p[0].0 != p[1].0 && p.iter().all(|(_, _, v)| v == "pin.count/"))
                .then_some(p)
        })
        .await;
        assert!(panes.iter().all(|(_, _, v)| v == "pin.count/"), "{panes:?}");
        let running: Vec<api::AppInstance> = instances(&c)
            .await
            .into_iter()
            .filter(|i| i.app_id == "test.counter")
            .collect();
        assert_eq!(running.len(), 1, "{running:?}");
        assert_eq!(running[0].instance, "pin.count");

        // A change made through one pane is the instance's, so every pane
        // shows it.
        until("the instance drawn", async || {
            tree(&c, "pin.count", "").await.map(drop)
        })
        .await;
        c.call(Request::AppsInput(api::AppInput {
            instance: "pin.count".into(),
            key: "Enter".into(),
            ..api::AppInput::default()
        }))
        .await
        .expect("input");
        until("the count in the view", async || {
            let (f, _) = tree(&c, "pin.count", "").await?;
            match &f.root.find("add")?.kind {
                view_tree::Kind::Button { label } if label == "count 1" => Some(()),
                _ => None,
            }
        })
        .await;

        // The app that is not installed has no panes, and says why.
        let listed = pins().await;
        let gone = listed.iter().find(|p| p.name == "gone").expect("gone");
        assert!(gone.panes.is_empty(), "{gone:?}");
        assert!(
            gone.problem
                .as_deref()
                .is_some_and(|p| p.contains("not installed")),
            "{gone:?}"
        );
        let count = listed.iter().find(|p| p.name == "count").expect("count");
        assert_eq!(count.instance.as_deref(), Some("pin.count"));

        // Closing one pane leaves the other, and the instance.
        tmux(&s, &["kill-pane", "-t", &panes[0].1]);
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(pin_panes(&s, "count").len(), 1);
        assert!(
            instances(&c)
                .await
                .iter()
                .any(|i| i.instance == "pin.count")
        );

        // Removing the pin closes its panes and stops the instance.
        std::fs::write(&settings, "font:\n  size: 13\n").expect("settings");
        until(
            "the pin's panes closed and its instance stopped",
            async || {
                let gone = pin_panes(&s, "count").is_empty()
                    && !instances(&c)
                        .await
                        .iter()
                        .any(|i| i.instance == "pin.count");
                gone.then_some(())
            },
        )
        .await;
    });
}

impl Setup {
    /// Stop the daemon and start another on the same directories and
    /// tmux server, as `dream restart` does; the panes stay.
    fn restart_daemon(&mut self) {
        let _ = Command::new("kill")
            .arg(self.daemon.id().to_string())
            .status();
        let _ = self.daemon.wait();
        let sock = self.root.join("rt/dreamerd.sock");
        let deadline = Instant::now() + Duration::from_secs(10);
        while sock.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = std::fs::remove_file(&sock);
        self.daemon = spawn_daemon(&self.root, &self.tmux);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !sock.exists() {
            assert!(Instant::now() < deadline, "daemon never started again");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// What pane `pane` shows, as text.
fn screen(s: &Setup, pane: u32) -> String {
    tmux(s, &["capture-pane", "-p", "-t", &format!("%{pane}")])
}

#[test]
fn instances_and_view_panes_come_back_after_a_restart() {
    let mut s = setup();
    let tuning = s.root.join("tuning");
    package(&tuning, MANIFEST, Some(APP_TS), WINDOW);
    let counter = s.root.join("counter");
    std::fs::create_dir_all(&counter).expect("dir");
    std::fs::write(counter.join("app.toml"), COUNTER).expect("manifest");
    std::fs::write(counter.join("app.js"), COUNTER_JS).expect("app.js");
    for (dir, name) in [(&tuning, "tuning"), (&counter, "counter")] {
        let out = dream(
            &s,
            &["app", "install", &dir.display().to_string(), "--name", name],
        );
        assert!(out.status.success(), "{}", said_by(&out));
    }
    std::fs::write(
        s.root.join("config/dreamer.yaml"),
        "pinned:\n  - app: counter\n    name: count\n",
    )
    .expect("settings");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let connect = |s: &Setup| {
        let sock = s.root.join("rt/dreamerd.sock");
        async move {
            client::Client::connect(&sock, "test")
                .await
                .expect("connect")
        }
    };
    // A window app, and a pinned app in a new window.
    let (window_instance, log_pane) = rt.block_on(async {
        let c = connect(&s).await;
        until("the pin in force", async || {
            match c.call(Request::PinsList(api::PinsRequest::default())).await {
                Ok(Response::PinsList(l)) if !l.pins.is_empty() => Some(()),
                _ => None,
            }
        })
        .await;
        let out = dream(&s, &["app", "launch", "tuning"]);
        assert!(out.status.success(), "{}", said_by(&out));
        tmux(&s, &["new-window", "-d"]);
        until("a pinned pane", async || {
            (!pin_panes(&s, "count").is_empty()).then_some(())
        })
        .await;
        let listed = instances(&c).await;
        let w = listed
            .iter()
            .find(|i| i.app_id == "test.window")
            .expect("the window app")
            .instance
            .clone();
        until("both live", async || {
            let a = tree(&c, &w, "log").await?.1;
            let b = tree(&c, "pin.count", "").await?.1;
            (a && b).then_some(())
        })
        .await;
        let log_pane = tmux(
            &s,
            &["list-panes", "-a", "-F", "#{pane_id} #{@dreamer_view}"],
        )
        .lines()
        .find_map(|l| {
            let (p, v) = l.split_once(' ')?;
            (v == format!("{w}/log")).then(|| p.trim_start_matches('%').parse::<u32>().ok())?
        })
        .expect("the log view pane");
        (w, log_pane)
    });
    let pin_pane: u32 = pin_panes(&s, "count")[0]
        .1
        .trim_start_matches('%')
        .parse()
        .expect("pane");
    // The pinned view has been through a few versions before the restart,
    // so the pane holds numbers the next daemon will not reach for a while.
    rt.block_on(async {
        let c = connect(&s).await;
        for n in 1..=3 {
            c.call(Request::AppsInput(api::AppInput {
                instance: "pin.count".into(),
                key: "Enter".into(),
                ..api::AppInput::default()
            }))
            .await
            .expect("input");
            until("a count before the restart", async || {
                screen(&s, pin_pane)
                    .contains(&format!("count {n}"))
                    .then_some(())
            })
            .await;
        }
    });

    s.restart_daemon();
    rt.block_on(async {
        let c = connect(&s).await;
        // Both instances run again, and every view pane took its pane
        // back: live trees, with no relaunch (the same panes).
        until("both instances again", async || {
            let names: Vec<String> = instances(&c)
                .await
                .into_iter()
                .map(|i| i.instance)
                .collect();
            (names.contains(&window_instance) && names.contains(&"pin.count".to_owned()))
                .then_some(())
        })
        .await;
        // The app starts over at 0, and the pane shows that at once: it
        // asks the new daemon for the whole view, and does not wait for a
        // version newer than the last daemon's.
        within(8, "the view panes live again", async || {
            let up = screen(&s, log_pane).contains("the log view")
                && !screen(&s, log_pane).contains("reconnecting")
                && screen(&s, pin_pane).contains("count 0")
                && tree(&c, "pin.count", "").await?.1;
            up.then_some(())
        })
        .await;
        // Input works: Enter on the pinned app's button counts.
        c.call(Request::AppsInput(api::AppInput {
            instance: "pin.count".into(),
            key: "Enter".into(),
            ..api::AppInput::default()
        }))
        .await
        .expect("input");
        until("the count in the pinned pane", async || {
            screen(&s, pin_pane).contains("count 1").then_some(())
        })
        .await;

        // A process that is not the pane's cannot resume it, launch id or
        // not: this one copies the pinned pane's.
        let record: serde_json::Value = serde_json::from_slice(
            &std::fs::read(s.root.join("st/instances.json")).expect("the record"),
        )
        .expect("json");
        let id = record["holders"]
            .as_object()
            .and_then(|h| {
                h.iter()
                    .find(|(_, v)| v["pane"] == serde_json::json!(pin_pane))
                    .map(|(k, _)| k.clone())
            })
            .expect("the pinned pane's launch id");
        let other = connect(&s).await;
        let refused = other
            .call(Request::AppsRegister(api::RegisterApp {
                launch_id: id,
                resume: true,
                ..api::RegisterApp::default()
            }))
            .await;
        assert!(refused.is_err(), "{refused:?}");
    });

    // An app removed while the daemon was down: its panes say so, and
    // nothing crashes.
    // Removed: its folder and its package (or the daemon unpacks it again).
    std::fs::remove_dir_all(s.root.join("config/apps/counter")).expect("remove");
    for e in std::fs::read_dir(s.root.join("config/packages"))
        .expect("packages")
        .flatten()
    {
        if e.file_name().to_string_lossy().contains("counter") {
            std::fs::remove_file(e.path()).expect("remove the package");
        }
    }
    s.restart_daemon();
    rt.block_on(async {
        let c = connect(&s).await;
        until("the window app again", async || {
            instances(&c)
                .await
                .iter()
                .any(|i| i.instance == window_instance)
                .then_some(())
        })
        .await;
        until("the pinned pane says the app was removed", async || {
            screen(&s, pin_pane).contains("removed").then_some(())
        })
        .await;
        assert!(
            !instances(&c)
                .await
                .iter()
                .any(|i| i.instance == "pin.count")
        );
    });
}

/// Run `dream hook claude` in pane `pane` with `report` on its standard
/// input, as a harness's hook does: a child of the pane's shell.
fn hook_in_pane(s: &Setup, pane: &str, report: &str) {
    let file = s.root.join(format!("hook-{}.json", report.len()));
    std::fs::write(&file, report).expect("report");
    let line = format!(
        "DREAMER_RUNTIME_DIR={} {} hook claude < {}",
        s.root.join("rt").display(),
        beside("dream", "dreamer-cli").display(),
        file.display()
    );
    s.tmux.type_line(pane, &line).expect("type");
}

#[test]
fn harness_notifications_reach_the_event_the_list_and_the_pinned_app() {
    let s = setup();
    std::fs::write(
        s.root.join("config/dreamer.yaml"),
        "pinned:\n  - app: dreamer.notifications\n    name: notes\n    size: 40%\n",
    )
    .expect("settings");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let mut c = client::Client::connect(&s.root.join("rt/dreamerd.sock"), "test")
            .await
            .expect("connect");
        until("the pin in force", async || match c
            .call(Request::PinsList(api::PinsRequest::default()))
            .await
        {
            Ok(Response::PinsList(l)) if !l.pins.is_empty() => Some(l),
            _ => None,
        })
        .await;
        // The app ships with Dreamer: nothing was installed.
        assert!(!s.root.join("config/apps/dreamer.notifications").exists());

        // The harness's pane, and two more windows, each with the pinned app.
        let harness_pane = tmux(&s, &["list-panes", "-a", "-F", "#{pane_id}"])
            .lines()
            .next()
            .expect("a pane")
            .to_owned();
        let harness: u32 = harness_pane.trim_start_matches('%').parse().expect("pane");
        for _ in 0..2 {
            tmux(&s, &["new-window", "-d"]);
        }
        let pins = until("the app pinned in two windows", async || {
            let p = pin_panes(&s, "notes");
            (p.len() == 2).then_some(p)
        })
        .await;
        let listed = pins_of(&c).await;
        assert!(listed[0].problem.is_none(), "{:?}", listed[0]);

        // Follow the event.
        let Ok(Response::EventsSubscribe(_)) = c
            .call(Request::EventsSubscribe(api::EventSubscribe {
                kinds: vec!["agents.notification".into()],
                ..api::EventSubscribe::default()
            }))
            .await
        else {
            panic!("subscribe");
        };
        let mut pushed = c.pushed().expect("pushed");

        // A scripted hook in the harness's pane: a notification, then a
        // request for permission.
        hook_in_pane(
            &s,
            &harness_pane,
            r#"{"session_id":"s1","hook_event_name":"Notification","notification_type":"other","message":"The build finished"}"#,
        );
        let c2 = client::Client::connect(&s.root.join("rt/dreamerd.sock"), "test")
            .await
            .expect("connect");
        let notes = async |after: Option<u64>| match c2
            .call(Request::AgentsNotifications(api::AgentNotificationQuery { after }))
            .await
        {
            Ok(Response::AgentsNotifications(l)) => l,
            other => panic!("notifications: {other:?}"),
        };
        until("the notification kept", async || {
            (notes(None).await.notifications.len() == 1).then_some(())
        })
        .await;
        hook_in_pane(
            &s,
            &harness_pane,
            r#"{"session_id":"s1","hook_event_name":"PermissionRequest","message":"May I run make?"}"#,
        );
        let both = until("both kept", async || {
            let l = notes(None).await;
            (l.notifications.len() == 2).then_some(l)
        })
        .await;
        // Newest first, each with the harness, its pane, and its words.
        let (ask, said) = (&both.notifications[0], &both.notifications[1]);
        assert_eq!((ask.kind.as_str(), ask.text.as_str()), ("permission", "May I run make?"));
        assert_eq!((said.kind.as_str(), said.text.as_str()), ("notification", "The build finished"));
        for n in [ask, said] {
            assert_eq!((n.harness.as_str(), n.session.as_str()), ("claude", "s1"));
            assert_eq!(n.pane, Some(harness), "{n:?}");
        }

        // The events were published, with the pane.
        let mut events = Vec::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while events.len() < 2 {
            match tokio::time::timeout_at(deadline, pushed.recv()).await {
                Ok(Some(client::Pushed::Event { topic, payload, .. })) if topic == "events.batch" => {
                    use prost::Message as _;
                    let b = api::EventBatch::decode(payload.as_slice()).expect("batch");
                    events.extend(b.events.into_iter().filter(|e| e.kind == "agents.notification"));
                }
                Ok(Some(_)) => {}
                _ => break,
            }
        }
        assert_eq!(events.len(), 2, "{events:?}");
        assert_eq!(events[0].pane, Some(harness));
        assert_eq!(events[1].state.as_deref(), Some("permission"));

        // A subscriber that joins late gets the kept ones, and only what
        // is new after that.
        let late = client::Client::connect(&s.root.join("rt/dreamerd.sock"), "late")
            .await
            .expect("connect");
        let Ok(Response::AgentsNotifications(kept)) = late
            .call(Request::AgentsNotifications(api::AgentNotificationQuery::default()))
            .await
        else {
            panic!("late");
        };
        assert_eq!(kept.notifications.len(), 2);
        assert!(notes(Some(kept.latest)).await.notifications.is_empty());

        // The pinned app lists both, in each window's pane.
        for (_, pane, _) in &pins {
            until("the app lists both", async || {
                let shown = tmux(&s, &["capture-pane", "-p", "-t", pane]);
                (shown.contains(&format!("claude %{harness}: May I run make?"))
                    && shown.contains("The build finished"))
                .then_some(())
            })
            .await;
        }

        // Enter in either pane goes to the harness's pane: the newest row
        // is selected, and it is the request for permission.
        let window_of = |pane: &str| tmux(&s, &["display-message", "-p", "-t", pane, "#{window_id}"]);
        let harness_window = window_of(&harness_pane);
        for (_, pane, _) in &pins {
            // Somewhere else first.
            tmux(&s, &["select-pane", "-t", pane]);
            c2.call(Request::AppsInput(api::AppInput {
                instance: "pin.notes".into(),
                key: "Enter".into(),
                ..api::AppInput::default()
            }))
            .await
            .expect("input");
            until("the harness's pane selected", async || {
                let active = tmux(
                    &s,
                    &["display-message", "-p", "-t", harness_window.trim(), "#{pane_id}"],
                );
                (active.trim() == harness_pane).then_some(())
            })
            .await;
        }

        // `c` clears the list.
        c2.call(Request::AppsInput(api::AppInput {
            instance: "pin.notes".into(),
            key: "c".into(),
            ..api::AppInput::default()
        }))
        .await
        .expect("input");
        until("cleared", async || {
            notes(None).await.notifications.is_empty().then_some(())
        })
        .await;
    });
}

async fn pins_of(c: &client::Client) -> Vec<api::PinInfo> {
    match c.call(Request::PinsList(api::PinsRequest::default())).await {
        Ok(Response::PinsList(l)) => l.pins,
        other => panic!("pins: {other:?}"),
    }
}

/// A copy of example `name` from the source tree, installed under its id.
fn install_example(s: &Setup, name: &str) {
    let from = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/apps")
        .join(name);
    let to = s.root.join(format!("example-{name}"));
    std::fs::create_dir_all(&to).expect("dir");
    for e in std::fs::read_dir(&from).expect("example").flatten() {
        if e.path().is_file() {
            std::fs::copy(e.path(), to.join(e.file_name())).expect("copy");
        }
    }
    let out = dream(s, &["app", "install", &to.display().to_string()]);
    assert!(out.status.success(), "{name}: {}", said_by(&out));
}

/// The points of each series of chart `key` in `view` of `instance`.
async fn chart_points(
    c: &client::Client,
    instance: &str,
    view: &str,
    key: &str,
) -> Option<Vec<usize>> {
    let (f, _) = tree(c, instance, view).await?;
    match &f.root.find(key)?.kind {
        view_tree::Kind::Chart { series, .. } => {
            Some(series.iter().map(|s| s.points.len()).collect())
        }
        _ => None,
    }
}

#[test]
fn the_train_monitor_example_charts_what_its_shell_prints() {
    let s = setup();
    install_example(&s, "train-monitor");
    let out = dream(&s, &["app", "launch", "dreamer.train-monitor"]);
    assert!(out.status.success(), "{}", said_by(&out));
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let c = client::Client::connect(&s.root.join("rt/dreamerd.sock"), "test")
            .await
            .expect("connect");
        let me = until("the instance, with its training shell", async || {
            instances(&c)
                .await
                .into_iter()
                .find(|i| i.app_id == "dreamer.train-monitor" && !i.roles.is_empty())
        })
        .await;
        assert_eq!(me.roles[0].role, "train");
        let shell = format!("%{}", me.roles[0].pane);
        // Nothing printed yet: no curve. The collector is in place once
        // the views are live.
        until("the views live", async || {
            let (_, live) = tree(&c, &me.instance, "charts").await?;
            live.then_some(())
        })
        .await;
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert_eq!(
            chart_points(&c, &me.instance, "charts", "loss").await,
            Some(Vec::new())
        );

        // What a training loop prints, in the window's shell.
        let print = |from: u32, to: u32| {
            let line = format!(
                "i={from}; while [ $i -lt {to} ]; do echo \"step $i loss 0.$((900 - i * 7))\"; i=$((i+1)); done"
            );
            // The window's shell is tmux's default shell, whatever the
            // machine gives, so there is no known prompt to wait for. The
            // app's pattern finds a step anywhere on a line.
            tmux(&s, &["send-keys", "-t", &shell, "-l", &line]);
            tmux(&s, &["send-keys", "-t", &shell, "Enter"]);
        };
        print(0, 20);
        until("the first steps on the curve", async || {
            (chart_points(&c, &me.instance, "charts", "loss").await? == [20]).then_some(())
        })
        .await;
        // More steps: the curve grows, in the same run.
        print(20, 50);
        until("the curve grown", async || {
            (chart_points(&c, &me.instance, "charts", "loss").await? == [50]).then_some(())
        })
        .await;
        // The run list and the log show it too, in their panes' views.
        let (runs, _) = tree(&c, &me.instance, "").await.expect("runs");
        let row = runs.root.find("runs").expect("the table").children[0].cells().to_vec();
        assert_eq!(row[..2], ["run 1".to_owned(), "49".to_owned()], "{row:?}");
        let (log, _) = tree(&c, &me.instance, "log").await.expect("log");
        let lines = &log.root.find("log").expect("the log").children;
        assert_eq!(lines.len(), 50);
        // A step that goes back starts another run, with its own line.
        print(0, 5);
        until("a second run", async || {
            (chart_points(&c, &me.instance, "charts", "loss").await? == [50, 5]).then_some(())
        })
        .await;
    });
}

#[test]
fn the_usage_example_pinned_shows_live_values_in_two_windows() {
    let s = setup();
    install_example(&s, "usage");
    std::fs::write(
        s.root.join("config/dreamer.yaml"),
        "pinned:\n  - app: dreamer.usage\n    name: usage\n    side: bottom\n    size: 50%\n",
    )
    .expect("settings");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let c = client::Client::connect(&s.root.join("rt/dreamerd.sock"), "test")
            .await
            .expect("connect");
        until("the pin in force", async || {
            (!pins_of(&c).await.is_empty()).then_some(())
        })
        .await;
        for _ in 0..2 {
            tmux(&s, &["new-window", "-d"]);
        }
        let pins = until("pinned in two windows", async || {
            let p = pin_panes(&s, "usage");
            (p.len() == 2).then_some(p)
        })
        .await;
        // Real values of this machine, in both panes.
        for (_, pane, _) in &pins {
            until("the gauges drawn", async || {
                let shown = tmux(&s, &["capture-pane", "-p", "-t", pane]);
                (shown.contains("cores") && shown.contains("GiB") && shown.contains("load "))
                    .then_some(())
            })
            .await;
        }
        let label = async |key: &str| {
            let (f, _) = tree(&c, "pin.usage", "").await?;
            match &f.root.find(key)?.kind {
                view_tree::Kind::Gauge { label, ratio } => Some((label.clone(), *ratio)),
                _ => None,
            }
        };
        let (memory, ratio) = label("memory").await.expect("the memory gauge");
        assert!(
            memory.starts_with("memory ") && ratio > 0.0 && ratio <= 1.0,
            "{memory} {ratio}"
        );
        // Live: a sample a second, so the chart gains points.
        let before = until("a few samples", async || {
            let n = chart_points(&c, "pin.usage", "", "trend").await?;
            (n.first().copied().unwrap_or(0) >= 2).then_some(n[0])
        })
        .await;
        until("more samples a moment later", async || {
            let n = chart_points(&c, "pin.usage", "", "trend").await?;
            (n.first().copied().unwrap_or(0) >= before + 2).then_some(())
        })
        .await;
    });
}

const TABLE: &str = r#"
schema_version = 2
id = "test.table"
version = "0.1.0"
title = "Table"
capabilities = ["tmux.topology"]
root = "panes"

[data.panes]
method = "tmux.topology"
path = "panes"
events = ["tmux.topology"]

[nodes.panes]
type = "table"
title = "Panes"
source = "panes"
row_key = "id"
columns = ["id", "current_command"]
"#;

/// The app in pane `pane`, as the topology marks it: its instance, and
/// whether its host is connected.
async fn pane_app(c: &client::Client, pane: u32) -> Option<(String, bool)> {
    let Ok(Response::TmuxTopology(t)) = c.call(Request::TmuxTopology(Default::default())).await
    else {
        return None;
    };
    t.panes
        .into_iter()
        .find(|p| p.id == pane)
        .and_then(|p| p.app)
        .map(|a| (a.instance, a.live))
}

/// Pane `pane`'s tree, and whether its host is connected.
async fn pane_tree(c: &client::Client, pane: u32) -> Option<(view_tree::Frame, bool)> {
    let answer = c
        .call(Request::AppsTree(api::AppTreeQuery {
            pane,
            wait_ms: Some(0),
            ..api::AppTreeQuery::default()
        }))
        .await;
    let Ok(Response::AppsTree(t)) = answer else {
        return None;
    };
    let mut m = view_tree::Mirror::default();
    m.take(t.seq, &t.tree, &t.patches).ok()?;
    m.frame.map(|f| (f, t.live))
}

/// The label of the counter's button in pane `pane`.
async fn counted(c: &client::Client, pane: u32) -> Option<String> {
    let (f, live) = pane_tree(c, pane).await?;
    match f.root.find("add").map(|n| &n.kind) {
        Some(view_tree::Kind::Button { label, .. }) if live => Some(label.clone()),
        _ => None,
    }
}

async fn connect(s: &Setup) -> client::Client {
    client::Client::connect(&s.root.join("rt/dreamerd.sock"), "test")
        .await
        .expect("connect")
}

async fn press_enter(c: &client::Client, pane: u32) {
    c.call(Request::AppsInput(api::AppInput {
        pane,
        key: "Enter".into(),
        ..api::AppInput::default()
    }))
    .await
    .expect("input");
}

#[test]
fn a_pane_app_takes_its_pane_back_after_a_restart_with_the_grant_it_had() {
    let mut s = setup();
    let counter = s.root.join("counter");
    std::fs::create_dir_all(&counter).expect("dir");
    std::fs::write(counter.join("app.toml"), COUNTER).expect("manifest");
    std::fs::write(counter.join("app.js"), COUNTER_JS).expect("app.js");
    let table = s.root.join("table");
    std::fs::create_dir_all(&table).expect("dir");
    std::fs::write(table.join("app.toml"), TABLE).expect("manifest");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");

    // Two pane apps, one of each kind: a script, and a manifest that reads
    // the topology under a grant of only that.
    let (count_pane, table_pane) = rt.block_on(async {
        let c = connect(&s).await;
        let Ok(Response::TmuxTopology(t)) = c.call(Request::TmuxTopology(Default::default())).await
        else {
            panic!("no topology");
        };
        let mut panes = Vec::new();
        for (id, dir, methods) in [
            ("test.counter", &counter, vec![]),
            (
                "test.table",
                &table,
                vec!["tmux.topology", "events.subscribe", "events.unsubscribe"],
            ),
        ] {
            let launched = c
                .call(Request::AppsLaunch(api::LaunchApp {
                    app_id: id.into(),
                    grant: Some(api::Grant {
                        methods: methods.into_iter().map(String::from).collect(),
                        all_panes: id == "test.table",
                        ..api::Grant::default()
                    }),
                    argv: vec![APP.into(), dir.join("app.toml").display().to_string()],
                    session: t.sessions[0].id,
                    ..api::LaunchApp::default()
                }))
                .await;
            let Ok(Response::AppsLaunch(l)) = launched else {
                panic!("not launched: {launched:?}");
            };
            panes.push(l.pane);
        }
        let (count_pane, table_pane) = (panes[0], panes[1]);
        until("the counter drawn", async || {
            (counted(&c, count_pane).await? == "count 0").then_some(())
        })
        .await;
        // It has counted before the restart: what it holds is its own.
        for n in 1..=2 {
            press_enter(&c, count_pane).await;
            until("a count before the restart", async || {
                (counted(&c, count_pane).await? == format!("count {n}")).then_some(())
            })
            .await;
        }
        until("the table's rows", async || {
            let (f, live) = pane_tree(&c, table_pane).await?;
            (live && !f.root.find("panes")?.children.is_empty()).then_some(())
        })
        .await;
        (count_pane, table_pane)
    });
    let before = rt.block_on(async {
        let c = connect(&s).await;
        (
            pane_app(&c, count_pane).await.expect("the counter's pane"),
            pane_app(&c, table_pane).await.expect("the table's pane"),
        )
    });

    s.restart_daemon();
    rt.block_on(async {
        let c = connect(&s).await;
        // Both are their panes' hosts again, as the same instances, with
        // no relaunch: the counter still holds its count.
        within(15, "both pane apps live again", async || {
            let now = (
                pane_app(&c, count_pane).await?,
                pane_app(&c, table_pane).await?,
            );
            (now.0 == (before.0.0.clone(), true) && now.1 == (before.1.0.clone(), true))
                .then_some(())
        })
        .await;
        until("the counter's view again", async || {
            (counted(&c, count_pane).await? == "count 2").then_some(())
        })
        .await;
        // Keys reach it through the new daemon.
        press_enter(&c, count_pane).await;
        until("a count after the restart", async || {
            (counted(&c, count_pane).await? == "count 3").then_some(())
        })
        .await;
        // The table reads the topology again, under its grant: a new
        // window shows up as a row.
        tmux(&s, &["new-window", "-d", "-n", "later", "sleep 600"]);
        until("the table follows the topology again", async || {
            let (f, live) = pane_tree(&c, table_pane).await?;
            let rows = serde_json::to_string(&f.root.find("panes")?).ok()?;
            (live && rows.contains("sleep") && !screen(&s, table_pane).contains("relaunch"))
                .then_some(())
        })
        .await;

        // The record holds each app's own grant, and it is what came back.
        let record: serde_json::Value = serde_json::from_slice(
            &std::fs::read(s.root.join("st/instances.json")).expect("the record"),
        )
        .expect("json");
        let apps = record["apps"].as_object().expect("the pane apps");
        let of = |pane: u32| {
            apps.iter()
                .find(|(_, a)| a["pane"] == serde_json::json!(pane))
                .map(|(id, a)| (id.clone(), a.clone()))
                .expect("the pane's record")
        };
        let (count_id, count) = of(count_pane);
        assert_eq!(count["grant"]["methods"], serde_json::json!([]), "{count}");
        assert_eq!(count["grant"]["panes"], serde_json::json!([count_pane]));
        assert_eq!(
            of(table_pane).1["grant"]["methods"],
            serde_json::json!(["tmux.topology", "events.subscribe", "events.unsubscribe"])
        );

        // Another process cannot take the pane, launch id or not; and the
        // app stays its host.
        let other = connect(&s).await;
        let refused = other
            .call(Request::AppsRegister(api::RegisterApp {
                launch_id: count_id,
                resume: true,
                ..api::RegisterApp::default()
            }))
            .await;
        assert!(refused.is_err(), "{refused:?}");
        assert_eq!(
            pane_app(&c, count_pane).await,
            Some((before.0.0.clone(), true))
        );
    });

    // Once more: an app resumes after every restart, not only the first.
    s.restart_daemon();
    rt.block_on(async {
        let c = connect(&s).await;
        within(15, "the counter live after a second restart", async || {
            (counted(&c, count_pane).await? == "count 3").then_some(())
        })
        .await;
    });
}
