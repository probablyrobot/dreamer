//! App instances against a real daemon and an isolated tmux: an app's
//! logic run by the daemon with no pane publishes a tree per view, is
//! started again when its program dies (its trees kept, not live, in
//! between), stays inside its grant, and is gone once stopped.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use api::{Request, Response};
use tmux_backend::TmuxServer;
use tmux_backend::server::tmux_program;

const APP: &str = env!("CARGO_BIN_EXE_dreamer-termapp");

const MANIFEST: &str = r#"
schema_version = 2
id = "test.instance"
version = "0.1.0"
title = "Instance"
capabilities = ["tmux.topology", "terminal.read"]
all_panes = true

[script]
source = "app.ts"
"#;

/// Counts the panes; a named view says so too, and tries a method its
/// grant lacks.
const APP_TS: &str = r#"import { app, ui, dreamer } from "dreamer";

app({
  state: { refused: "" },
  async load(ctx) {
    const t = await dreamer.tmux.topology();
    try {
      await dreamer.terminal.read({ pane: t.panes[0].id });
    } catch (e) {
      ctx.set({ refused: String(e) });
    }
    return { panes: t.panes.length };
  },
  view: (s: { refused: string }, d: { panes: number }) =>
    ui.text({ key: "panes", text: "panes " + d.panes }),
  views: {
    side: (s: { refused: string }, d: { panes: number }) =>
      ui.column({ key: "side", children: [
        ui.text({ key: "count", text: "side sees " + d.panes }),
        ui.text({ key: "refused", text: s.refused }),
      ]}),
  },
});
"#;

struct Setup {
    root: PathBuf,
    _tmux: TmuxServer,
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

fn setup() -> Setup {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let root = PathBuf::from(format!(
        "/tmp/drm-instances-{}-{}",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("root");
    let tmux = TmuxServer::start(120, 30, "/bin/sh").expect("tmux");
    let daemon = Command::new(beside("dreamerd", "dreamer-server"))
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
        .expect("dreamerd");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !root.join("rt/dreamerd.sock").exists() {
        assert!(Instant::now() < deadline, "daemon never started");
        std::thread::sleep(Duration::from_millis(50));
    }
    Setup {
        root,
        _tmux: tmux,
        daemon,
    }
}

fn package(dir: &Path) {
    package_of(dir, MANIFEST, APP_TS);
}

fn package_of(dir: &Path, manifest: &str, ts: &str) {
    std::fs::create_dir_all(dir).expect("dir");
    std::fs::write(dir.join("app.toml"), manifest).expect("manifest");
    std::fs::write(dir.join("app.ts"), ts).expect("app.ts");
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

async fn instances(c: &client::Client) -> Vec<api::AppInstance> {
    match c.call(Request::AppsInstances(api::Empty {})).await {
        Ok(Response::AppsInstances(l)) => l.instances,
        other => panic!("instances: {other:?}"),
    }
}

/// View `view` of instance `instance` (with whether its host is live),
/// read until `ok` holds.
async fn view_until(
    c: &client::Client,
    instance: &str,
    view: &str,
    what: &str,
    ok: impl Fn(&view_tree::Frame, bool) -> bool,
) -> view_tree::Frame {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut last = None;
    loop {
        let answer = c
            .call(Request::AppsTree(api::AppTreeQuery {
                instance: instance.into(),
                view: view.into(),
                wait_ms: Some(0),
                ..api::AppTreeQuery::default()
            }))
            .await;
        if let Ok(Response::AppsTree(t)) = answer {
            let mut m = view_tree::Mirror::default();
            m.take(t.seq, &t.tree, &t.patches).expect("a tree");
            if let Some(f) = m.frame {
                if ok(&f, t.live) {
                    return f;
                }
                last = Some((f.outline(), t.live));
            }
        }
        assert!(
            Instant::now() < deadline,
            "the view `{view}` never {what}: {last:?}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn text(f: &view_tree::Frame, key: &str) -> String {
    f.root
        .find(key)
        .and_then(|n| n.kind.text())
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn an_instance_runs_with_no_pane_comes_back_when_killed_and_ends_when_stopped() {
    let s = setup();
    let dir = s.root.join("pkg");
    package(&dir);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let c = client::Client::connect(&s.root.join("rt/dreamerd.sock"), "test")
            .await
            .expect("connect");
        let Response::TmuxTopology(before) = c
            .call(Request::TmuxTopology(api::TopologyParams::default()))
            .await
            .expect("topology")
        else {
            panic!("not a topology");
        };
        let Response::AppsStart(started) = c
            .call(Request::AppsStart(api::StartApp {
                app_id: "test.instance".into(),
                grant: Some(api::Grant {
                    methods: vec!["tmux.topology".into()],
                    all_panes: true,
                    ..api::Grant::default()
                }),
                argv: vec![
                    APP.into(),
                    "--instance".into(),
                    dir.join("app.toml").display().to_string(),
                ],
                cwd: None,
            }))
            .await
            .expect("start")
        else {
            panic!("not started");
        };
        let id = started.instance.clone();
        assert!(id.starts_with("test.instance-"), "{id}");

        // Both views, from one state; no pane was made for it.
        let main = view_until(&c, &id, "", "drew", |f, live| {
            live && text(f, "panes").starts_with("panes ")
        })
        .await;
        let side = view_until(&c, &id, "side", "drew", |f, _| {
            !text(f, "refused").is_empty()
        })
        .await;
        assert_eq!(
            text(&side, "count").trim_start_matches("side sees "),
            text(&main, "panes").trim_start_matches("panes ")
        );
        assert!(
            text(&side, "refused").contains("terminal.read"),
            "a method outside its grant is refused: {}",
            text(&side, "refused")
        );
        let Response::TmuxTopology(after) = c
            .call(Request::TmuxTopology(api::TopologyParams::default()))
            .await
            .expect("topology")
        else {
            panic!("not a topology");
        };
        assert_eq!(after.panes.len(), before.panes.len(), "no pane for it");
        let listed = instances(&c).await;
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].state, "live");
        assert_eq!(listed[0].views, vec!["side".to_owned()]);
        let pid = listed[0].pid.expect("its process");

        // Killed: started again, its tree kept in between.
        let _ = Command::new("kill").args(["-9", &pid.to_string()]).status();
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let i = instances(&c).await;
            if i[0].restarts >= 1 && i[0].state == "live" && i[0].pid != Some(pid) {
                break;
            }
            assert!(Instant::now() < deadline, "never started again: {i:?}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        view_until(&c, &id, "side", "came back", |f, live| {
            live && text(f, "count").starts_with("side sees ")
        })
        .await;

        // Stopped: its process ends and its trees are gone.
        let pid = instances(&c).await[0].pid.expect("its process");
        c.call(Request::AppsStop(api::AppInstanceRef {
            instance: id.clone(),
        }))
        .await
        .expect("stop");
        assert!(instances(&c).await.is_empty());
        let deadline = Instant::now() + Duration::from_secs(10);
        let alive = |pid: u32| {
            Command::new("kill")
                .args(["-0", &pid.to_string()])
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        };
        while alive(pid) {
            assert!(Instant::now() < deadline, "its process kept running");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let err = c
            .call(Request::AppsTree(api::AppTreeQuery {
                instance: id.clone(),
                wait_ms: Some(0),
                ..api::AppTreeQuery::default()
            }))
            .await
            .expect_err("gone");
        assert!(err.to_string().contains(&id), "{err}");
    });
}

/// A counter in two views: the main one, and `pad`, whose button counts.
const COUNTER_TS: &str = r#"import { app, ui } from "dreamer";

app({
  state: { n: 0 },
  view: (s: { n: number }) => ui.text({ key: "main", text: "main sees " + s.n }),
  views: {
    pad: (s: { n: number }) =>
      ui.button({ key: "add", label: "count " + s.n, onPress: (ctx) => ({ n: ctx.state.n + 1 }) }),
  },
});
"#;

fn screen(s: &Setup, pane: u32) -> String {
    let out = Command::new(tmux_program())
        .args([
            "-L",
            s._tmux.socket(),
            "capture-pane",
            "-p",
            "-t",
            &format!("%{pane}"),
        ])
        .output()
        .expect("capture");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn until_screen(s: &Setup, pane: u32, needle: &str) -> Duration {
    let started = Instant::now();
    let deadline = started + Duration::from_secs(15);
    loop {
        let text = screen(s, pane);
        if text.contains(needle) {
            return started.elapsed();
        }
        assert!(
            Instant::now() < deadline,
            "%{pane} never showed {needle:?}:\n{text}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn two_view_panes_show_one_view_and_a_key_in_either_reaches_the_app() {
    let s = setup();
    let dir = s.root.join("counter");
    package_of(
        &dir,
        &MANIFEST.replace("test.instance", "test.counter"),
        COUNTER_TS,
    );
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let (id, a, b) = rt.block_on(async {
        let c = client::Client::connect(&s.root.join("rt/dreamerd.sock"), "test")
            .await
            .expect("connect");
        let Response::AppsStart(started) = c
            .call(Request::AppsStart(api::StartApp {
                app_id: "test.counter".into(),
                grant: Some(api::Grant::default()),
                argv: vec![
                    APP.into(),
                    "--instance".into(),
                    dir.join("app.toml").display().to_string(),
                ],
                cwd: None,
            }))
            .await
            .expect("start")
        else {
            panic!("not started");
        };
        let id = started.instance;
        view_until(&c, &id, "pad", "drew", |f, live| {
            live && f.root.find("add").is_some()
        })
        .await;
        let open = |beside: Option<u32>| api::AppViewOpen {
            instance: id.clone(),
            view: "pad".into(),
            beside,
            session: None,
        };
        let Response::AppsOpenView(a) = c
            .call(Request::AppsOpenView(open(None)))
            .await
            .expect("open")
        else {
            panic!("not opened");
        };
        let Response::AppsOpenView(b) = c
            .call(Request::AppsOpenView(open(Some(a.pane))))
            .await
            .expect("open beside")
        else {
            panic!("not opened");
        };
        // The topology marks both as view panes of the instance.
        let Response::TmuxTopology(t) = c
            .call(Request::TmuxTopology(api::TopologyParams::default()))
            .await
            .expect("topology")
        else {
            panic!("not a topology");
        };
        for pane in [a.pane, b.pane] {
            let p = t.panes.iter().find(|p| p.id == pane).expect("the pane");
            assert_eq!(p.shows_view.as_deref(), Some(format!("{id}/pad").as_str()));
            let app = p.app.as_ref().expect("marked");
            assert!(
                app.view_pane && app.view == "pad" && app.instance == id,
                "{app:?}"
            );
        }
        // A view that is not a view name, and an instance that does not
        // run, are refused.
        let bad = c
            .call(Request::AppsOpenView(api::AppViewOpen {
                view: "two words".into(),
                ..open(None)
            }))
            .await;
        assert!(bad.is_err());
        let gone = c
            .call(Request::AppsOpenView(api::AppViewOpen {
                instance: "nope".into(),
                ..open(None)
            }))
            .await
            .expect_err("no such instance");
        assert!(gone.to_string().contains("nope"), "{gone}");
        (id, a.pane, b.pane)
    });
    // Both draw the view.
    until_screen(&s, a, "count 0");
    until_screen(&s, b, "count 0");
    // Enter in one pane presses the button; both panes follow, each at
    // its own size.
    let pressed = Instant::now();
    Command::new(tmux_program())
        .args([
            "-L",
            s._tmux.socket(),
            "send-keys",
            "-t",
            &format!("%{b}"),
            "Enter",
        ])
        .status()
        .expect("send-keys");
    until_screen(&s, b, "count 1");
    let echo = pressed.elapsed();
    until_screen(&s, a, "count 1");
    eprintln!("view pane: Enter to redraw in {echo:?}");
    // Closing one leaves the other and the instance.
    Command::new(tmux_program())
        .args(["-L", s._tmux.socket(), "kill-pane", "-t", &format!("%{a}")])
        .status()
        .expect("kill-pane");
    Command::new(tmux_program())
        .args([
            "-L",
            s._tmux.socket(),
            "send-keys",
            "-t",
            &format!("%{b}"),
            "Enter",
        ])
        .status()
        .expect("send-keys");
    until_screen(&s, b, "count 2");
    rt.block_on(async {
        let c = client::Client::connect(&s.root.join("rt/dreamerd.sock"), "test")
            .await
            .expect("connect");
        let i = instances(&c).await;
        assert_eq!(i.len(), 1);
        assert_eq!(i[0].instance, id);
        assert_eq!(i[0].state, "live");
        // Stopping the instance closes the pane that still showed it: it
        // would draw nothing.
        c.call(Request::AppsStop(api::AppInstanceRef {
            instance: id.clone(),
        }))
        .await
        .expect("stop");
        let Response::TmuxTopology(t) = c
            .call(Request::TmuxTopology(api::TopologyParams::default()))
            .await
            .expect("topology")
        else {
            panic!("not a topology");
        };
        assert!(
            !t.panes.iter().any(|p| p.id == b || p.shows_view.is_some()),
            "{:?}",
            t.panes
        );
        assert!(instances(&c).await.is_empty());
    });
}

/// `apps.restart` (what `dream app install` asks for): an app's running
/// instance is started again from the package as it is now, under the
/// same name, so what shows it shows the new version.
#[test]
fn a_running_instance_is_started_again_from_the_package_as_installed_now() {
    let s = setup();
    let dir = s.root.join("pkg");
    package(&dir);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let c = client::Client::connect(&s.root.join("rt/dreamerd.sock"), "test")
            .await
            .expect("connect");
        let Response::AppsStart(started) = c
            .call(Request::AppsStart(api::StartApp {
                app_id: "test.instance".into(),
                grant: Some(api::Grant {
                    methods: vec!["tmux.topology".into()],
                    all_panes: true,
                    ..api::Grant::default()
                }),
                argv: vec![
                    APP.into(),
                    "--instance".into(),
                    dir.join("app.toml").display().to_string(),
                ],
                cwd: None,
            }))
            .await
            .expect("start")
        else {
            panic!("not started");
        };
        let id = started.instance.clone();
        view_until(&c, &id, "", "drew", |f, live| {
            live && text(f, "panes").starts_with("panes ")
        })
        .await;
        let old = instances(&c).await[0].pid.expect("its process");

        // A new version of the package is put in its place.
        package_of(
            &dir,
            MANIFEST,
            &APP_TS.replace("\"panes \"", "\"v2 panes \""),
        );
        // Another app's instances are not this one's.
        let Ok(Response::AppsRestart(none)) = c
            .call(Request::AppsRestart(api::AppRestart {
                app_id: "test.other".into(),
            }))
            .await
        else {
            panic!("restart of another app");
        };
        assert!(none.instances.is_empty(), "{none:?}");
        let Ok(Response::AppsRestart(again)) = c
            .call(Request::AppsRestart(api::AppRestart {
                app_id: "test.instance".into(),
            }))
            .await
        else {
            panic!("restart");
        };
        assert_eq!(again.instances, vec![id.clone()]);
        view_until(&c, &id, "", "drew the new version", |f, live| {
            live && text(f, "panes").starts_with("v2 panes ")
        })
        .await;
        let now = instances(&c).await;
        assert_eq!(now.len(), 1, "the same instance, not another");
        assert_ne!(now[0].pid, Some(old), "its program was started again");
        // Started again on purpose, not after a failure.
        assert_eq!(now[0].restarts, 0, "{now:?}");
    });
}

/// A process app with a page as a named view. The desktop draws a `web`
/// node from the page the host resolved for it, in a named view as in the
/// main one: without that it has only the address to show.
#[test]
fn a_process_apps_named_view_has_its_page_resolved_like_the_main_one() {
    let s = setup();
    let dir = s.root.join("paged");
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::write(
        dir.join("app.toml"),
        "schema_version = 2\nid = \"test.paged\"\nversion = \"0.1.0\"\ntitle = \"Paged\"\ncapabilities = [\"process\"]\n\n[process]\ncommand = [\"sh\", \"run.sh\"]\n\n[web]\nurl = \"http://127.0.0.1:47999\"\n",
    )
    .expect("manifest");
    let page = |key: &str, path: &str| {
        format!(
            "{{\"title\":\"\",\"status\":\"\",\"root\":{{\"key\":\"{key}\",\"type\":\"web\",\"src\":\"http://127.0.0.1:47999/{path}\"}}}}"
        )
    };
    std::fs::write(
        dir.join("run.sh"),
        format!(
            "read hello\necho '{{\"type\":\"hello\",\"protocol\":1,\"name\":\"paged\"}}'\necho '{{\"type\":\"view\",\"tree\":{}}}'\necho '{{\"type\":\"view\",\"view\":\"news\",\"tree\":{}}}'\nwhile read line; do :; done\n",
            page("rates", ""),
            page("news", "news")
        ),
    )
    .expect("program");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let c = client::Client::connect(&s.root.join("rt/dreamerd.sock"), "test")
            .await
            .expect("connect");
        let Response::AppsStart(started) = c
            .call(Request::AppsStart(api::StartApp {
                app_id: "test.paged".into(),
                grant: Some(api::Grant::default()),
                argv: vec![
                    APP.into(),
                    "--instance".into(),
                    dir.join("app.toml").display().to_string(),
                ],
                cwd: None,
            }))
            .await
            .expect("start")
        else {
            panic!("not started");
        };
        let resolved = |f: &view_tree::Frame| match &f.root.kind {
            view_tree::Kind::Web { page, refused, .. } => {
                refused.is_empty().then(|| page.url.clone())
            }
            _ => None,
        };
        for (view, url) in [
            ("", "http://127.0.0.1:47999/"),
            ("news", "http://127.0.0.1:47999/news"),
        ] {
            let f = view_until(&c, &started.instance, view, "had its page", |f, _| {
                resolved(f).is_some_and(|u| !u.is_empty())
            })
            .await;
            assert_eq!(resolved(&f).as_deref(), Some(url), "view `{view}`");
        }
        let _ = c
            .call(Request::AppsStop(api::AppInstanceRef {
                instance: started.instance.clone(),
            }))
            .await;
    });
}
