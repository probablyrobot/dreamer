//! A TypeScript app in a real pane, against a real daemon and an isolated
//! tmux: `dream app check` strips its types, the host runs it in QuickJS,
//! it lists the panes and acts on one under its grant, a call outside the
//! grant is refused, and an endless loop is stopped while the pane keeps
//! the last view, marked stale.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use api::{Request, Response};
use tmux_backend::TmuxServer;
use tmux_backend::server::tmux_program;

const APP: &str = env!("CARGO_BIN_EXE_dreamer-termapp");

const MANIFEST: &str = r#"
schema_version = 2
id = "test.script"
version = "0.1.0"
title = "Script"
capabilities = ["tmux.topology", "actions.submit"]
all_panes = true

[script]
source = "app.ts"
"#;

/// Lists the panes; Enter on a row types `echo ts-acted` into that pane.
const APP_TS: &str = r#"import { app, ui, dreamer } from "dreamer";

interface Pane {
  id: number;
  current_command: string;
}
type State = { said: string };

app({
  state: { said: "ready" } as State,
  async load(): Promise<{ panes: Pane[] }> {
    const t = await dreamer.tmux.topology();
    return { panes: t.panes as Pane[] };
  },
  view(s: State, d: { panes: Pane[] }) {
    return ui.screen(
      ui.column({
        key: "main",
        children: [
          ui.table({
            key: "panes",
            columns: ["id", "current_command"],
            rows: d.panes,
            onEnter: async (p: Pane): Promise<Partial<State>> => {
              await dreamer.actions.submit({
                action: { kind: { send_input: { pane: p.id, data: "ZWNobyB0cy1hY3RlZA0=" } } },
              });
              return { said: "sent to %" + p.id };
            },
          }),
          ui.button({
            key: "forbidden",
            label: "Shut the daemon down",
            onPress: async () => {
              try {
                // Named at run time: `dream app install` refuses a
                // literal call outside the capabilities, and this one is
                // here to be refused by the host.
                await dreamer.call(["daemon", "shutdown"].join("."));
                return { said: "it shut down" };
              } catch (e) {
                return { said: "refused: " + (e as Error).message };
              }
            },
          }),
          ui.button({ key: "spin", label: "Spin", onPress: (): void => { for (;;) {} } }),
          ui.text({ key: "said", text: s.said }),
        ],
      }),
      { status: s.said },
    );
  },
});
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

/// A program built beside `dreamer-termapp`.
fn beside(name: &str, package: &str) -> PathBuf {
    let p = PathBuf::from(APP).parent().expect("target dir").join(name);
    assert!(p.exists(), "{} is missing; build {package}", p.display());
    p
}

fn setup(name: &str) -> Setup {
    let root = PathBuf::from(format!("/tmp/drm-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("root");
    let tmux = TmuxServer::start(120, 30, "/bin/sh").expect("tmux");
    let daemon = Command::new(beside("dreamerd", "dreamer-server"))
        .args(["--background", "--tmux-socket", tmux.socket(), "--tmux"])
        .arg(tmux_program())
        .env("DREAMER_RUNTIME_DIR", root.join("rt"))
        .env("DREAMER_STATE_DIR", root.join("st"))
        // Its own configuration too: never the user's pins, settings or apps.
        .env("DREAMER_CONFIG_DIR", root.join("cfg"))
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
    Setup { root, tmux, daemon }
}

/// `dream app check DIR`, with a private configuration directory.
fn check(dir: &Path) -> std::process::Output {
    Command::new(beside("dream", "dreamer-cli"))
        .args(["app", "check"])
        .arg(dir)
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .env("DREAMER_FORBID_DEFAULT_TMUX", "1")
        .output()
        .expect("dream app check")
}

fn package(dir: &Path, ts: &str) {
    std::fs::create_dir_all(dir).expect("dir");
    std::fs::write(dir.join("app.toml"), MANIFEST).expect("manifest");
    std::fs::write(dir.join("app.ts"), ts).expect("app.ts");
}

async fn call(c: &client::Client, r: Request) -> Response {
    c.call(r).await.expect("call")
}

/// A desktop's copy of the pane's tree, read until `ok` holds for it.
async fn tree_until(
    c: &client::Client,
    pane: u32,
    mirror: &mut view_tree::Mirror,
    after: &mut u64,
    what: &str,
    ok: impl Fn(&view_tree::Frame) -> bool,
) -> view_tree::Frame {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let answer = c
            .call(Request::AppsTree(api::AppTreeQuery {
                pane,
                after: *after,
                seq: mirror.seq,
                wait_ms: Some(500),
                view: String::new(),
                instance: String::new(),
            }))
            .await;
        // The pane is known once its host registered.
        if let Ok(Response::AppsTree(t)) = answer {
            *after = t.revision;
            mirror.take(t.seq, &t.tree, &t.patches).expect("a tree");
            if let Some(f) = mirror.frame.as_ref().filter(|f| ok(f)) {
                return f.clone();
            }
        } else {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(
            Instant::now() < deadline,
            "the tree never {what}: {:?}",
            mirror.frame.as_ref().map(|f| (&f.status, f.outline()))
        );
    }
}

fn said(f: &view_tree::Frame) -> Option<&str> {
    f.root.find("said").and_then(|n| n.kind.text())
}

async fn input(c: &client::Client, i: api::AppInput) {
    call(c, Request::AppsInput(i)).await;
}

#[test]
fn a_typescript_app_works_under_its_grant_and_survives_a_runaway_handler() {
    let s = setup("script");
    let dir = s.root.join("pkg");
    package(&dir, APP_TS);
    let out = check(&dir);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        dir.join("build/app.js").is_file(),
        "check builds the JavaScript"
    );
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let socket = s.root.join("rt/dreamerd.sock");
        let c = client::Client::connect(&socket, "test")
            .await
            .expect("connect");
        let Response::TmuxTopology(t) = call(&c, Request::TmuxTopology(Default::default())).await
        else {
            panic!("not a topology");
        };
        let shell = t.panes[0].id;
        let Response::AppsLaunch(launched) = call(
            &c,
            Request::AppsLaunch(api::LaunchApp {
                app_id: "test.script".into(),
                grant: Some(api::Grant {
                    methods: ["tmux.topology", "actions.submit"]
                        .map(String::from)
                        .to_vec(),
                    all_panes: true,
                    ..api::Grant::default()
                }),
                argv: vec![APP.into(), dir.join("app.toml").display().to_string()],
                session: t.sessions[0].id,
                ..api::LaunchApp::default()
            }),
        )
        .await
        else {
            panic!("not launched");
        };
        let pane = launched.pane;
        let mut mirror = view_tree::Mirror::default();
        let mut after = 0;

        // It lists the panes: the shell's and its own.
        let f = tree_until(&c, pane, &mut mirror, &mut after, "listed the panes", |f| {
            f.root.find("panes").is_some_and(|n| n.children.len() >= 2)
        })
        .await;
        let row = f
            .root
            .find("panes")
            .and_then(|n| n.children.iter().position(|r| r.key == shell.to_string()))
            .expect("the shell's row");

        // It acts on the shell's pane: a click selects the row, Enter
        // sends the input under the app's grant.
        input(
            &c,
            api::AppInput {
                pane,
                select: Some(u32::try_from(row).expect("row")),
                node: Some("panes".into()),
                ..api::AppInput::default()
            },
        )
        .await;
        // The app types a command line into the shell: the shell has to
        // be at its prompt for the output to have a line to itself.
        s.tmux.wait_prompt(&format!("%{shell}")).expect("prompt");
        input(
            &c,
            api::AppInput {
                pane,
                key: "Enter".into(),
                ..api::AppInput::default()
            },
        )
        .await;
        let sent = format!("sent to %{shell}");
        tree_until(&c, pane, &mut mirror, &mut after, "acted", |f| {
            said(f) == Some(sent.as_str())
        })
        .await;
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let screen = s
                .tmux
                .run_checked(&["capture-pane", "-p", "-t", &format!("%{shell}")])
                .unwrap_or_default();
            if screen.lines().any(|l| l.trim() == "ts-acted") {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the input never arrived:\n{screen}"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }

        // A call outside its capabilities is refused, and it hears why.
        input(
            &c,
            api::AppInput {
                pane,
                select: Some(0),
                node: Some("forbidden".into()),
                ..api::AppInput::default()
            },
        )
        .await;
        let refused = tree_until(&c, pane, &mut mirror, &mut after, "was refused", |f| {
            said(f).is_some_and(|t| t.starts_with("refused: "))
        })
        .await;
        assert_eq!(
            said(&refused),
            Some("refused: `daemon.shutdown` is not in this app's capabilities")
        );
        assert!(
            matches!(
                call(&c, Request::DaemonStatus(api::Empty {})).await,
                Response::DaemonStatus(_)
            ),
            "the daemon is still up"
        );

        // An endless handler is stopped; the last view stays, marked stale.
        input(
            &c,
            api::AppInput {
                pane,
                select: Some(0),
                node: Some("spin".into()),
                ..api::AppInput::default()
            },
        )
        .await;
        let stale = tree_until(&c, pane, &mut mirror, &mut after, "went stale", |f| {
            f.status.starts_with("stale: ")
        })
        .await;
        assert!(
            stale.status.contains("a handler ran longer than 250 ms"),
            "{}",
            stale.status
        );
        assert_eq!(said(&stale), said(&refused), "the last view stays");
        // The pane's terminal is not held up: it draws the stale line.
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let screen = s
                .tmux
                .run_checked(&["capture-pane", "-p", "-t", &format!("%{pane}")])
                .unwrap_or_default();
            if screen.contains("stale: ") && screen.contains("refused: ") {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the TUI never went stale:\n{screen}"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        // `r` starts it again, with a fresh state.
        input(
            &c,
            api::AppInput {
                pane,
                key: "r".into(),
                ..api::AppInput::default()
            },
        )
        .await;
        tree_until(&c, pane, &mut mirror, &mut after, "restarted", |f| {
            !f.status.starts_with("stale: ") && said(f) == Some("ready")
        })
        .await;
        input(
            &c,
            api::AppInput {
                pane,
                key: "q".into(),
                ..api::AppInput::default()
            },
        )
        .await;
    });
}

#[test]
fn dream_app_check_reports_type_stripping_errors_with_positions() {
    let dir = PathBuf::from(format!("/tmp/drm-script-check-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    package(
        &dir,
        "import { app, ui } from \"dreamer\";\n\nenum Mode { A, B }\napp({ view: () => ui.text(\"x\") });\n",
    );
    let out = check(&dir);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    assert!(err.contains("app.ts:3:1"), "{err}");
    assert!(!dir.join("build/app.js").exists());

    // A syntax error, with where it is.
    std::fs::write(dir.join("app.ts"), "app({\n  view( => 1,\n});\n").expect("app.ts");
    let out = check(&dir);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    assert!(err.contains("app.ts:2:"), "{err}");

    let _ = std::fs::remove_dir_all(&dir);
}

/// A script app whose manifest declares `net.fetch` and lists a local
/// server; a button fetches from it.
fn fetch_package(dir: &Path, port: u16) {
    std::fs::create_dir_all(dir).expect("dir");
    let manifest = format!(
        "schema_version = 2\nid = \"test.fetch\"\nversion = \"0.1.0\"\ntitle = \"Fetch\"\n\
         capabilities = [\"net.fetch\"]\n\n[script]\nsource = \"app.ts\"\n\n\
         [net]\nhosts = [\"127.0.0.1:{port}\"]\n"
    );
    std::fs::write(dir.join("app.toml"), manifest).expect("manifest");
    let ts = format!(
        r#"import {{ app, ui }} from "dreamer";
type State = {{ said: string }};
app({{
  state: {{ said: "ready" }} as State,
  view(s: State) {{
    return ui.column({{ key: "main", children: [
      ui.button({{ key: "go", label: "Fetch", onPress: async (): Promise<Partial<State>> => {{
        try {{
          const r = await fetch("http://127.0.0.1:{port}/hi");
          return {{ said: "got " + r.status + " " + (await r.text()) }};
        }} catch (e) {{
          return {{ said: "refused: " + (e as Error).message }};
        }}
      }} }}),
      ui.text({{ key: "said", text: s.said }}),
    ] }});
  }},
}});
"#
    );
    std::fs::write(dir.join("app.ts"), ts).expect("app.ts");
}

/// A server on 127.0.0.1 that answers every request with `hello`.
fn serve_hello() -> u16 {
    use std::io::{BufRead, BufReader, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = l.local_addr().expect("addr").port();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let mut r = BufReader::new(s.try_clone().expect("clone"));
            let mut line = String::new();
            while r.read_line(&mut line).is_ok_and(|n| n > 0) && !line.trim().is_empty() {
                line.clear();
            }
            let mut w = s;
            let _ = w.write_all(
                b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\nconnection: close\r\n\r\nhello",
            );
        }
    });
    port
}

/// `fetch` follows the grant the daemon gave the launch, not what the
/// manifest declares: launched without `net.fetch` it is refused, and
/// launched with it the same package fetches.
#[test]
fn fetch_needs_net_fetch_in_the_launch_grant() {
    let s = setup("fetch");
    let port = serve_hello();
    let dir = s.root.join("pkg");
    fetch_package(&dir, port);
    let out = check(&dir);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let socket = s.root.join("rt/dreamerd.sock");
        let c = client::Client::connect(&socket, "test")
            .await
            .expect("connect");
        let Response::TmuxTopology(t) = call(&c, Request::TmuxTopology(Default::default())).await
        else {
            panic!("not a topology");
        };
        for (methods, expect) in [
            (
                vec!["tmux.topology"],
                "refused: fetch: this app's grant does not include `net.fetch`",
            ),
            (vec!["net.fetch"], "got 200 hello"),
        ] {
            let Response::AppsLaunch(launched) = call(
                &c,
                Request::AppsLaunch(api::LaunchApp {
                    app_id: "test.fetch".into(),
                    grant: Some(api::Grant {
                        methods: methods.into_iter().map(String::from).collect(),
                        ..api::Grant::default()
                    }),
                    argv: vec![APP.into(), dir.join("app.toml").display().to_string()],
                    session: t.sessions[0].id,
                    ..api::LaunchApp::default()
                }),
            )
            .await
            else {
                panic!("not launched");
            };
            let pane = launched.pane;
            let mut mirror = view_tree::Mirror::default();
            let mut after = 0;
            // The daemon has the tree once the host registered, and the
            // host asks for its grant as it connects.
            tree_until(&c, pane, &mut mirror, &mut after, "drew", |f| {
                said(f) == Some("ready")
            })
            .await;
            input(
                &c,
                api::AppInput {
                    pane,
                    select: Some(0),
                    node: Some("go".into()),
                    ..api::AppInput::default()
                },
            )
            .await;
            let f = tree_until(&c, pane, &mut mirror, &mut after, "fetched", |f| {
                said(f) != Some("ready")
            })
            .await;
            assert_eq!(said(&f), Some(expect));
            input(
                &c,
                api::AppInput {
                    pane,
                    key: "q".into(),
                    ..api::AppInput::default()
                },
            )
            .await;
        }
    });
}

/// Two views from one state: the main one in the pane, a named one kept
/// by the daemon apart from it.
const VIEWS_TS: &str = r#"import { app, ui, dreamer } from "dreamer";

app({
  state: { n: 0 },
  async load() {
    const t = await dreamer.tmux.topology();
    return { panes: t.panes.length };
  },
  view: (s: { n: number }, d: { panes: number }) =>
    ui.button({ key: "add", label: "main " + s.n, onPress: (ctx) => ({ n: ctx.state.n + 1 }) }),
  views: {
    count: (s: { n: number }, d: { panes: number }) =>
      ui.text({ key: "count", text: "count " + s.n + " of " + d.panes + " panes" }),
  },
});
"#;

/// The named view `view` of the app in `pane`, read until `ok` holds.
async fn view_until(
    c: &client::Client,
    pane: u32,
    view: &str,
    what: &str,
    ok: impl Fn(&view_tree::Frame) -> bool,
) -> (view_tree::Frame, Vec<String>) {
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut mirror = view_tree::Mirror::default();
    loop {
        let answer = c
            .call(Request::AppsTree(api::AppTreeQuery {
                pane,
                after: 0,
                seq: mirror.seq,
                wait_ms: Some(0),
                view: view.into(),
                instance: String::new(),
            }))
            .await;
        if let Ok(Response::AppsTree(t)) = answer {
            assert_eq!(t.view, view);
            mirror.take(t.seq, &t.tree, &t.patches).expect("a tree");
            if let Some(f) = mirror.frame.as_ref().filter(|f| ok(f)) {
                return (f.clone(), t.views);
            }
        }
        assert!(
            Instant::now() < deadline,
            "the view `{view}` never {what}: {:?}",
            mirror.frame.as_ref().map(view_tree::Frame::outline)
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[test]
fn a_named_view_is_kept_by_the_daemon_apart_from_the_main_one() {
    let s = setup("views");
    let dir = s.root.join("pkg");
    package(&dir, VIEWS_TS);
    let out = check(&dir);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let socket = s.root.join("rt/dreamerd.sock");
        let c = client::Client::connect(&socket, "test")
            .await
            .expect("connect");
        let Response::TmuxTopology(t) = call(&c, Request::TmuxTopology(Default::default())).await
        else {
            panic!("not a topology");
        };
        let Response::AppsLaunch(launched) = call(
            &c,
            Request::AppsLaunch(api::LaunchApp {
                app_id: "test.script".into(),
                grant: Some(api::Grant {
                    methods: ["tmux.topology"].map(String::from).to_vec(),
                    all_panes: true,
                    ..api::Grant::default()
                }),
                argv: vec![APP.into(), dir.join("app.toml").display().to_string()],
                session: t.sessions[0].id,
                ..api::LaunchApp::default()
            }),
        )
        .await
        else {
            panic!("not launched");
        };
        let pane = launched.pane;
        let text = |f: &view_tree::Frame, key: &str| {
            f.root
                .find(key)
                .and_then(|n| n.kind.text())
                .map(str::to_owned)
        };
        let (count, views) = view_until(&c, pane, "count", "drew", |f| {
            text(f, "count").is_some_and(|t| t.starts_with("count 0 of"))
        })
        .await;
        assert_eq!(views, vec!["count".to_owned()]);
        assert!(count.root.find("add").is_none(), "the views stay apart");
        let (main, _) = view_until(&c, pane, "", "drew", |f| f.root.find("add").is_some()).await;
        assert!(main.root.find("count").is_none());

        // A press in the pane changes the state; the named view follows.
        call(
            &c,
            Request::AppsInput(api::AppInput {
                pane,
                key: "Enter".into(),
                ..api::AppInput::default()
            }),
        )
        .await;
        view_until(&c, pane, "count", "followed the state", |f| {
            text(f, "count").is_some_and(|t| t.starts_with("count 1 of"))
        })
        .await;

        // A view it does not have is not found.
        let err = c
            .call(Request::AppsTree(api::AppTreeQuery {
                pane,
                after: 0,
                seq: 0,
                wait_ms: Some(0),
                view: "nope".into(),
                instance: String::new(),
            }))
            .await
            .expect_err("no such view");
        assert!(err.to_string().contains("nope"), "{err}");
    });
}
