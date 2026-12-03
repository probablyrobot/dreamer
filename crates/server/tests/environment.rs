//! The environment through a real daemon (`env.*`): the user's own client
//! versions the configuration directory, saves, lists and restores, and
//! hears when to look again; an agent's grant may do none of it.

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use api::{Request, Response, code};
use client::{Client, ClientError, Pushed};
use tmux_backend::TmuxServer;
use tmux_backend::server::tmux_program;

const EXE: &str = env!("CARGO_BIN_EXE_dreamerd");

struct Setup {
    root: PathBuf,
    _tmux: TmuxServer,
    daemon: Child,
}

impl Setup {
    fn new() -> Setup {
        let root = PathBuf::from(format!("/tmp/drm-envapi-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("config")).expect("root");
        std::fs::create_dir_all(root.join("home")).expect("home");
        std::fs::write(root.join("config/dreamer.yaml"), "font:\n  size: 14\n").expect("settings");
        let tmux = TmuxServer::start(100, 30, "/bin/sh").expect("tmux");
        let daemon = Command::new(EXE)
            .args(["--background", "--tmux-socket", tmux.socket(), "--tmux"])
            .arg(tmux_program())
            .env("HOME", root.join("home"))
            .env("DREAMER_RUNTIME_DIR", root.join("rt"))
            .env("DREAMER_STATE_DIR", root.join("st"))
            .env("DREAMER_DATA_DIR", root.join("data"))
            .env("DREAMER_CONFIG_DIR", root.join("config"))
            .env("DREAMER_FORBID_DEFAULT_TMUX", "1")
            // git as the daemon runs it: none of the user's configuration.
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
            .env("USER", "tester")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("dreamerd");
        Setup {
            root,
            _tmux: tmux,
            daemon,
        }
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

    fn write(&self, settings: &str) {
        std::fs::write(self.root.join("config/dreamer.yaml"), settings).expect("settings");
    }

    fn settings(&self) -> String {
        std::fs::read_to_string(self.root.join("config/dreamer.yaml")).expect("settings")
    }
}

impl Drop for Setup {
    fn drop(&mut self) {
        if let Some(pid) = std::fs::read_to_string(self.root.join("rt/dreamerd.lock"))
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .filter(|p| platform::process_alive(*p))
        {
            let _ = Command::new("kill").arg(pid.to_string()).status();
        }
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

async fn status(c: &Client) -> api::EnvStatus {
    match c.call(Request::EnvStatus(api::Empty {})).await {
        Ok(Response::EnvStatus(s)) => s,
        other => panic!("env.status: {other:?}"),
    }
}

async fn save(c: &Client, message: &str) -> Result<api::EnvSaved, ClientError> {
    match c
        .call(Request::EnvSave(api::EnvSaveRequest {
            message: Some(message.to_owned()),
        }))
        .await?
    {
        Response::EnvSave(s) => Ok(s),
        other => panic!("env.save: {other:?}"),
    }
}

async fn restore(c: &Client, revision: &str, dry_run: bool) -> api::EnvRestored {
    match c
        .call(Request::EnvRestore(api::EnvRestore {
            revision: revision.to_owned(),
            dry_run,
        }))
        .await
    {
        Ok(Response::EnvRestore(r)) => r,
        other => panic!("env.restore: {other:?}"),
    }
}

/// Wait for an `env.changed` event.
async fn told(pushed: &mut tokio::sync::mpsc::Receiver<Pushed>, what: &str) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let p = tokio::time::timeout_at(deadline, pushed.recv())
            .await
            .unwrap_or_else(|_| panic!("no env.changed after {what}"));
        if let Some(Pushed::Event { topic, payload, .. }) = p
            && let Ok(api::Notification::EventsBatch(b)) =
                api::Notification::decode(&topic, &payload)
            && b.events.iter().any(|e| e.kind == "env.changed")
        {
            return;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_owner_versions_saves_lists_and_restores_and_an_agent_may_not() {
    let s = Setup::new();
    let mut c = s.client().await;
    let mut pushed = c.pushed().expect("pushed");
    c.call(Request::EventsSubscribe(api::EventSubscribe {
        kinds: vec!["env.changed".into()],
        ..api::EventSubscribe::default()
    }))
    .await
    .expect("subscribe");

    // Not an environment yet: nothing to save or list, and saying so.
    let st = status(&c).await;
    assert!(!st.initialized && st.head.is_none(), "{st:?}");
    let refused = save(&c, "x").await.expect_err("not yet");
    assert!(
        refused.to_string().contains("not an environment yet"),
        "{refused}"
    );

    // Versioned from here.
    let st = match c.call(Request::EnvInit(api::Empty {})).await {
        Ok(Response::EnvInit(st)) => st,
        other => panic!("env.init: {other:?}"),
    };
    assert!(
        st.initialized && st.changes.is_empty() && st.problems.is_empty(),
        "{st:?}"
    );
    let first = st.head.expect("a first save");
    told(&mut pushed, "init").await;

    // A change is listed by kind, and saved with a message.
    s.write("font:\n  size: 18\n");
    told(&mut pushed, "an edit").await;
    let st = status(&c).await;
    assert_eq!(st.changes.len(), 1, "{st:?}");
    assert_eq!(
        (
            st.changes[0].path.as_str(),
            st.changes[0].kind.as_str(),
            st.changes[0].what.as_str()
        ),
        ("dreamer.yaml", "settings", "changed")
    );
    let saved = save(&c, "Bigger text").await.expect("save");
    let second = saved.save.expect("saved");
    assert_eq!(second.message, "Bigger text");
    assert!(!second.automatic);
    assert!(status(&c).await.changes.is_empty());
    assert!(save(&c, "again").await.expect("nothing").save.is_none());
    let log = match c.call(Request::EnvLog(api::EnvLogQuery { limit: 0 })).await {
        Ok(Response::EnvLog(l)) => l,
        other => panic!("env.log: {other:?}"),
    };
    let messages: Vec<&str> = log.saves.iter().map(|x| x.message.as_str()).collect();
    assert_eq!(messages, ["Bigger text", "Start the environment"]);

    // What does not validate is not saved, and the status says why.
    s.write("font:\n  size: enormous\n");
    let refused = save(&c, "broken").await.expect_err("invalid");
    assert!(
        refused.to_string().contains("does not validate"),
        "{refused}"
    );
    let st = status(&c).await;
    assert!(
        st.problems.iter().any(|p| p.starts_with("dreamer.yaml")),
        "{st:?}"
    );
    s.write("font:\n  size: 18\n");

    // Restoring: first what it would change, then the files.
    let would = restore(&c, &first.short, true).await;
    assert_eq!(would.changes.len(), 1, "{would:?}");
    assert_eq!(s.settings(), "font:\n  size: 18\n");
    let done = restore(&c, &first.short, false).await;
    assert_eq!(done.changes.len(), 1, "{done:?}");
    assert!(done.held.is_empty(), "{done:?}");
    assert_eq!(s.settings(), "font:\n  size: 14\n");

    // An agent's grant, however wide, is not the user's own client.
    let agent = s.client().await;
    let level = api::ActLevel::Elsewhere as i32;
    let mut methods = api::agent_methods(level);
    methods.extend(["env.status", "env.save", "env.restore"].map(str::to_owned));
    agent
        .call(Request::GrantsNarrow(api::Grant {
            methods,
            all_panes: true,
            level,
            ..api::Grant::default()
        }))
        .await
        .expect("narrow");
    for request in [
        Request::EnvStatus(api::Empty {}),
        Request::EnvSave(api::EnvSaveRequest::default()),
        Request::EnvRestore(api::EnvRestore {
            revision: second.short.clone(),
            dry_run: false,
        }),
    ] {
        match agent.call(request).await {
            Err(ClientError::Rpc(e)) => assert_eq!(e.code, code::FORBIDDEN, "{e:?}"),
            other => panic!("an agent reached the environment: {other:?}"),
        }
    }
    assert_eq!(s.settings(), "font:\n  size: 14\n");
}
