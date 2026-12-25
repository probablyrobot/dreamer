//! Harnesses in panes through a real daemon and an isolated tmux:
//! `agents.open` starts the configured harness beside a pane or a named
//! one in a new window, for the user only; the retired drawer methods say
//! what replaced them; and what an older Dreamer's drawer left in tmux
//! becomes ordinary windows when the daemon connects.

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use api::{Request, Response};
use client::Client;
use tmux_backend::TmuxServer;
use tmux_backend::server::tmux_program;

const EXE: &str = env!("CARGO_BIN_EXE_dreamerd");

const SETTINGS: &str = "agents:
  default: pi
  pi:
    command: ['/bin/sh', '-c', 'echo HARNESS $PI_CODING_AGENT_DIR; exec sleep 600']
  codex:
    command: ['/bin/sh', '-c', 'echo CODEX in $PWD; exec sleep 600']
";

struct Setup {
    root: PathBuf,
    tmux: TmuxServer,
    daemon: Child,
}

impl Setup {
    fn new(settings: &str) -> Setup {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let root = PathBuf::from(format!(
            "/tmp/drm-harness-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("config")).expect("root");
        std::fs::write(root.join("config/dreamer.yaml"), settings).expect("settings");
        let tmux = TmuxServer::start(100, 30, "/bin/sh").expect("tmux");
        let daemon = Setup::daemon(&root, &tmux);
        Setup { root, tmux, daemon }
    }

    fn daemon(root: &std::path::Path, tmux: &TmuxServer) -> Child {
        Command::new(EXE)
            .args(["--background", "--tmux-socket", tmux.socket(), "--tmux"])
            .arg(tmux_program())
            .env("DREAMER_RUNTIME_DIR", root.join("rt"))
            .env("DREAMER_STATE_DIR", root.join("st"))
            .env("DREAMER_DATA_DIR", root.join("data"))
            .env("DREAMER_CONFIG_DIR", root.join("config"))
            .env("DREAMER_FORBID_DEFAULT_TMUX", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("dreamerd")
    }

    fn stop_daemon(&mut self) {
        if let Some(pid) = std::fs::read_to_string(self.root.join("rt/dreamerd.lock"))
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .filter(|p| platform::process_alive(*p))
        {
            let _ = Command::new("kill").arg(pid.to_string()).status();
            let deadline = Instant::now() + Duration::from_secs(10);
            while platform::process_alive(pid) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }

    fn restart(&mut self) {
        self.stop_daemon();
        self.daemon = Setup::daemon(&self.root, &self.tmux);
    }

    async fn client(&self) -> Client {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match Client::connect(&self.root.join("rt/dreamerd.sock"), "test").await {
                Ok(c) => return c,
                Err(_) if Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(50)).await
                }
                Err(e) => panic!("daemon never answered: {e}"),
            }
        }
    }
}

impl Drop for Setup {
    fn drop(&mut self) {
        self.stop_daemon();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

async fn topology(c: &Client) -> api::Topology {
    match c
        .call(Request::TmuxTopology(api::TopologyParams::default()))
        .await
    {
        Ok(Response::TmuxTopology(t)) => t,
        other => panic!("topology: {other:?}"),
    }
}

fn session_id(t: &api::Topology, name: &str) -> u32 {
    t.sessions
        .iter()
        .find(|s| s.name == name)
        .unwrap_or_else(|| panic!("no session {name}: {t:?}"))
        .id
}

async fn screen(c: &Client, pane: u32) -> String {
    match c
        .call(Request::TerminalRead(api::ReadParams {
            pane,
            history: Some(100),
            endpoint: None,
        }))
        .await
    {
        Ok(Response::TerminalRead(t)) => t.lines.join("\n"),
        other => panic!("read: {other:?}"),
    }
}

async fn until_text(c: &Client, pane: u32, needle: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let text = screen(c, pane).await;
        if text.contains(needle) {
            return text;
        }
        assert!(
            Instant::now() < deadline,
            "%{pane} never showed {needle:?}: {text}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn open(c: &Client, req: api::AgentOpen) -> Result<api::AgentOpened, api::RpcError> {
    match c.call(Request::AgentsOpen(req)).await {
        Ok(Response::AgentsOpen(o)) => Ok(o),
        Ok(other) => panic!("agents.open: {other:?}"),
        Err(client::ClientError::Rpc(e)) => Err(e),
        Err(e) => panic!("agents.open: {e}"),
    }
}

fn pane(t: &api::Topology, id: u32) -> &api::Pane {
    t.panes
        .iter()
        .find(|p| p.id == id)
        .unwrap_or_else(|| panic!("no pane %{id}: {t:?}"))
}

fn pane_id(s: &Setup, target: &str) -> u32 {
    s.tmux
        .format(target, "#{pane_id}")
        .expect("pane id")
        .trim()
        .trim_start_matches('%')
        .parse()
        .expect("pane number")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_harness_opens_beside_a_pane_or_in_a_new_window() {
    let s = Setup::new(SETTINGS);
    let c = s.client().await;
    let t = topology(&c).await;
    let session = session_id(&t, "main");
    let shell = t.panes[0].id;
    s.tmux
        .run_checked(&["send-keys", "-t", &format!("%{shell}"), "cd /usr", "Enter"])
        .expect("cd");

    // The default harness, beside the pane: same window, focused, with
    // pi's profile directory, and the pane it came from is the last one.
    let o = open(
        &c,
        api::AgentOpen {
            pane: Some(shell),
            ..api::AgentOpen::default()
        },
    )
    .await
    .expect("agents.open");
    assert_eq!(o.harness, "pi");
    assert_eq!(o.command.first().map(String::as_str), Some("/bin/sh"));
    assert!(o.problem.is_none());
    let text = until_text(&c, o.pane, "HARNESS /").await;
    assert!(text.contains("pi"), "{text}");
    let t = topology(&c).await;
    assert_eq!(pane(&t, o.pane).window, pane(&t, shell).window);
    assert!(pane(&t, o.pane).active && !pane(&t, o.pane).last);
    assert!(pane(&t, shell).last && !pane(&t, shell).active);
    assert!(pane(&t, o.pane).drawer_of.is_none());

    // A named harness in a new window of the session, named after it,
    // started in the directory of the pane that was active.
    s.tmux
        .run_checked(&["select-pane", "-t", &format!("%{shell}")])
        .expect("select");
    let n = open(
        &c,
        api::AgentOpen {
            session: Some(session),
            harness: Some("codex".into()),
            ..api::AgentOpen::default()
        },
    )
    .await
    .expect("agents.open in a window");
    assert_eq!(n.harness, "codex");
    until_text(&c, n.pane, "CODEX in /usr").await;
    let t = topology(&c).await;
    let w = t
        .windows
        .iter()
        .find(|w| w.id == pane(&t, n.pane).window)
        .expect("window");
    assert_eq!(w.name, "codex");
    assert_ne!(w.id, pane(&t, shell).window);
    let main = t.sessions.iter().find(|x| x.id == session).expect("main");
    assert_eq!(main.active_window, Some(w.id));
    // Both keep running: more than one harness at a time.
    assert!(!pane(&t, o.pane).dead && !pane(&t, n.pane).dead);

    // What cannot be opened says why.
    let e = open(
        &c,
        api::AgentOpen {
            pane: Some(shell),
            harness: Some("nobody".into()),
            ..api::AgentOpen::default()
        },
    )
    .await
    .expect_err("unknown harness");
    assert_eq!(e.code, api::code::INVALID_PARAMS);
    assert!(e.message.contains("no harness `nobody`"), "{}", e.message);
    let e = open(&c, api::AgentOpen::default())
        .await
        .expect_err("nowhere");
    assert_eq!(e.code, api::code::INVALID_PARAMS);
    let e = open(
        &c,
        api::AgentOpen {
            pane: Some(9999),
            ..api::AgentOpen::default()
        },
    )
    .await
    .expect_err("no such pane");
    assert_eq!(e.code, api::code::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_user_starts_a_harness_and_the_drawer_methods_are_retired() {
    let s = Setup::new(SETTINGS);
    let c = s.client().await;
    let t = topology(&c).await;
    let shell = t.panes[0].id;

    // An agent, even one whose grant lists the method, is refused.
    let agent = s.client().await;
    let mut methods = api::agent_methods(api::ActLevel::Elsewhere as i32);
    methods.push(api::method::AGENTS_OPEN.into());
    agent
        .call(Request::GrantsNarrow(api::Grant {
            methods,
            all_panes: true,
            level: api::ActLevel::Elsewhere as i32,
            ..api::Grant::default()
        }))
        .await
        .expect("grants.narrow");
    let e = open(
        &agent,
        api::AgentOpen {
            pane: Some(shell),
            ..api::AgentOpen::default()
        },
    )
    .await
    .expect_err("an agent");
    assert_eq!(e.code, api::code::FORBIDDEN, "{}", e.message);
    assert_eq!(topology(&c).await.panes.len(), 1);

    // The drawer is gone; its methods say what to use.
    let req = api::DrawerRequest {
        pane: Some(shell),
        ..api::DrawerRequest::default()
    };
    for r in [
        Request::DrawerToggle(req.clone()),
        Request::DrawerStatus(req),
    ] {
        match c.call(r).await {
            Err(client::ClientError::Rpc(e)) => {
                assert_eq!(e.code, api::code::PRECONDITION);
                assert!(e.message.contains("agents.open"), "{}", e.message);
                assert!(e.message.contains("dream agents open"), "{}", e.message);
            }
            other => panic!("the drawer answered: {other:?}"),
        }
    }
    assert_eq!(topology(&c).await.panes.len(), 1);
}

/// An older Dreamer left harness panes parked in `_dreamer_drawers`, and
/// one shown in a window. A daemon that connects moves each parked one to
/// a window of its session, keeps one whose session is gone in an
/// ordinary session, clears the marks, and removes the holding session.
/// Every harness keeps running.
#[tokio::test(flavor = "multi_thread")]
async fn panes_an_old_drawer_parked_become_ordinary_windows() {
    let mut s = Setup::new(SETTINGS);
    let c = s.client().await;
    let t = topology(&c).await;
    let main = session_id(&t, "main");
    drop(c);
    s.stop_daemon();

    let tmux = |args: &[&str]| s.tmux.run_checked(args).expect("tmux");
    let hold = tmux_backend::ops::RETIRED_DRAWER_HOLDING;
    let mark = |pane: u32, of: &str, harness: &str| {
        let p = format!("%{pane}");
        tmux(&["set-option", "-p", "-t", &p, "@dreamer_drawer_for", of]);
        tmux(&[
            "set-option",
            "-p",
            "-t",
            &p,
            "@dreamer_drawer_harness",
            harness,
        ]);
        tmux(&["set-option", "-p", "-t", &p, "@dreamer_drawer_return", "%0"]);
    };
    // The holding session: its placeholder, main's parked harness, and
    // one whose session is gone.
    tmux(&["new-session", "-d", "-s", hold, "sleep 600"]);
    tmux(&["set-option", "-t", hold, "destroy-unattached", "off"]);
    tmux(&[
        "new-window",
        "-d",
        "-t",
        &format!("{hold}:"),
        "-n",
        "drawer",
        "sleep 601",
    ]);
    let parked = pane_id(&s, &format!("{hold}:1"));
    mark(parked, &format!("${main}"), "claude");
    tmux(&[
        "new-window",
        "-d",
        "-t",
        &format!("{hold}:"),
        "-n",
        "drawer",
        "sleep 602",
    ]);
    let orphan = pane_id(&s, &format!("{hold}:2"));
    mark(orphan, "$987", "pi");
    // A second session whose drawer is shown in its window.
    tmux(&["new-session", "-d", "-s", "work", "/bin/sh"]);
    tmux(&["split-window", "-d", "-t", "work:", "sleep 603"]);
    let shown = pane_id(&s, "work:0.1");
    let work = tmux(&["display-message", "-p", "-t", "work:", "#{session_id}"]);
    mark(shown, work.trim(), "pi");

    s.daemon = Setup::daemon(&s.root, &s.tmux);
    let c = s.client().await;
    let deadline = Instant::now() + Duration::from_secs(10);
    let t = loop {
        let t = topology(&c).await;
        if !t.sessions.iter().any(|x| x.name == hold) {
            break t;
        }
        assert!(Instant::now() < deadline, "still holding: {t:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let session_of = |id: u32| {
        let w = pane(&t, id).window;
        let w = t.windows.iter().find(|x| x.id == w).expect("window");
        let s = t
            .sessions
            .iter()
            .find(|x| w.sessions.contains(&x.id))
            .expect("session");
        (s.name.clone(), w.name.clone())
    };
    // The parked harness is a window of main, named after the harness.
    assert_eq!(session_of(parked), ("main".to_owned(), "claude".to_owned()));
    // The one with no session left is in an ordinary session.
    assert_eq!(session_of(orphan).0, "harness");
    // The shown one stays where it is.
    assert_eq!(session_of(shown).0, "work");
    // The placeholder went with the holding session; nothing else did.
    assert_eq!(t.panes.len(), 5, "{t:?}");
    assert!(t.sessions.iter().all(|x| !x.holding));
    for id in [parked, orphan, shown] {
        assert!(!pane(&t, id).dead && pane(&t, id).drawer_of.is_none());
        for option in tmux_backend::ops::RETIRED_DRAWER_OPTIONS {
            let v = s
                .tmux
                .format(&format!("%{id}"), &format!("#{{{option}}}"))
                .expect("option");
            assert_eq!(v.trim(), "", "%{id} still has {option}");
        }
    }
    // Still the same programs.
    let command = s
        .tmux
        .format(&format!("%{parked}"), "#{pane_start_command}")
        .expect("command");
    assert!(command.contains("sleep 601"), "{command}");

    // A second start finds nothing to do.
    drop(c);
    s.restart();
    let c = s.client().await;
    let again = topology(&c).await;
    assert_eq!(again.panes.len(), 5);
    assert_eq!(again.sessions.len(), t.sessions.len());
}
