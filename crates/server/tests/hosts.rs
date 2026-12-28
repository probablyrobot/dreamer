//! Remote terminal streams through the coordinator: a
//! pane on another host followed through the local daemon, SSH cut under
//! it, and the subscription resumed from the host's journal with no new
//! checkpoint; a host daemon restart told apart from a lost link.
//!
//! The "other host" is a second daemon with its own tmux server and private
//! directories, reached only through a stand-in `ssh` that runs the remote
//! command in a shell, as sshd does. Needs `dream` built next to `dreamerd`
//! (a workspace build or test run does that). Screen frames pass through
//! the coordinator too, across switches of feed and a cut link.

mod frames_check;

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use api::{Request, Response};
use client::{Client, Pushed};
use prost::Message as _;
use replica::Replica;
use tmux_backend::TmuxServer;
use tmux_backend::server::tmux_program;

const EXE: &str = env!("CARGO_BIN_EXE_dreamerd");

struct Two {
    root: PathBuf,
    near: TmuxServer,
    far: TmuxServer,
    daemon: std::process::Child,
}

impl Two {
    fn new() -> Two {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let root = PathBuf::from(format!(
            "/tmp/drm-hosts-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("config")).expect("root");
        let near = TmuxServer::start(100, 30, "/bin/sh").expect("tmux");
        let far = TmuxServer::start(100, 30, "/bin/sh").expect("remote tmux");
        far.run_checked(&["set-option", "-g", "default-shell", "/bin/sh"])
            .expect("shell");
        let dream = PathBuf::from(EXE).with_file_name("dream");
        assert!(
            dream.exists(),
            "{} is missing; build it with `cargo build -p dreamer-cli`",
            dream.display()
        );
        let ssh = root.join("ssh");
        std::fs::write(
            &ssh,
            format!(
                r#"#!/bin/sh
while [ "$1" != -- ]; do shift; done
echo $$ > '{pid}'
export DREAMER_RUNTIME_DIR='{rt}' DREAMER_STATE_DIR='{st}' DREAMER_DATA_DIR='{data}'
export DREAMER_FORBID_DEFAULT_TMUX=1 DREAMER_DAEMON='{daemon}'
exec /bin/sh -c "exec $3"
"#,
                pid = root.join("bridge-pid").display(),
                rt = root.join("far/rt").display(),
                st = root.join("far/st").display(),
                data = root.join("far/data").display(),
                daemon = EXE,
            ),
        )
        .expect("stand-in ssh");
        std::fs::set_permissions(&ssh, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .expect("chmod");
        let daemon = Command::new(EXE)
            .args(["--background", "--tmux-socket", near.socket(), "--tmux"])
            .arg(tmux_program())
            .env("DREAMER_RUNTIME_DIR", root.join("rt"))
            .env("DREAMER_STATE_DIR", root.join("st"))
            .env("DREAMER_CONFIG_DIR", root.join("config"))
            .env("DREAMER_DATA_DIR", root.join("data"))
            // Server archives are "downloaded" from here, never the network.
            .env(
                "DREAMER_SERVER_URL",
                format!("file://{}", root.join("release").display()),
            )
            .env_remove("DREAMER_SERVER_ARTIFACTS")
            .env("DREAMER_FORBID_DEFAULT_TMUX", "1")
            .env("DREAMER_SSH", &ssh)
            .env("DREAMER_TEST_BACKOFF_MS", "100")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("dreamerd");
        Two {
            root,
            near,
            far,
            daemon,
        }
    }

    async fn client(&self) -> Client {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match Client::connect(&self.root.join("rt/dreamerd.sock"), "test").await {
                Ok(c) => return c,
                Err(_) if Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                Err(e) => panic!("daemon never answered: {e}"),
            }
        }
    }

    fn far_pid(&self) -> Option<u32> {
        std::fs::read_to_string(self.root.join("far/rt/dreamerd.lock"))
            .ok()
            .and_then(|s| s.trim().parse().ok())
    }

    fn kill(pid: &str) {
        let _ = Command::new("kill").args(["-9", pid.trim()]).status();
    }

    fn cut_ssh(&self) {
        Two::kill(&std::fs::read_to_string(self.root.join("bridge-pid")).expect("bridge pid"));
    }

    /// Type a command line into the far pane once its shell waits for one.
    fn type_far(&self, line: &str) {
        self.far.type_line("main", line).expect("type");
    }
}

impl Drop for Two {
    fn drop(&mut self) {
        for lock in ["rt/dreamerd.lock", "far/rt/dreamerd.lock"] {
            if let Some(pid) = std::fs::read_to_string(self.root.join(lock))
                .ok()
                .filter(|p| p.trim().parse().is_ok_and(platform::process_alive))
            {
                Two::kill(&pid);
            }
        }
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
        let _ = &self.near;
        if std::env::var_os("DREAMER_TEST_KEEP").is_none() {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
}

/// What the local connection received for a relayed subscription.
#[derive(Default)]
struct Seen {
    checkpoints: usize,
    ends: Vec<api::SubscriptionEnd>,
}

/// Apply pushed items to the replica until `done` holds.
async fn pump(
    rx: &mut tokio::sync::mpsc::Receiver<Pushed>,
    replica: &mut Replica,
    seen: &mut Seen,
    what: &str,
    done: impl Fn(&Replica, &Seen) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done(replica, seen) {
        assert!(
            Instant::now() < deadline,
            "never {what}; replica shows:\n{}",
            replica.text()
        );
        let Ok(Some(p)) = tokio::time::timeout(Duration::from_millis(200), rx.recv()).await else {
            continue;
        };
        match p {
            Pushed::Bulk { topic, data, .. } if topic == "terminal.checkpoint" => {
                seen.checkpoints += 1;
                let d = api::CheckpointData::decode(data.as_slice()).expect("checkpoint");
                replica.checkpoint(&d).expect("restore");
            }
            Pushed::Event { topic, payload, .. } if topic == "terminal.records" => {
                let b = api::RecordBatch::decode(payload.as_slice()).expect("records");
                replica.records(&b).expect("apply");
            }
            Pushed::Event { topic, payload, .. } if topic == "terminal.end" => {
                seen.ends
                    .push(api::SubscriptionEnd::decode(payload.as_slice()).expect("end"));
            }
            Pushed::Closed { error } => panic!("local connection closed: {error:?}"),
            _ => {}
        }
    }
}

async fn host_state(c: &Client) -> api::HostStatus {
    let Response::HostsList(l) = c
        .call(Request::HostsList(api::Empty {}))
        .await
        .expect("list")
    else {
        panic!("list");
    };
    l.hosts.into_iter().next().expect("a host")
}

/// The remote mirror's text, read through the coordinator.
async fn far_text(c: &Client) -> String {
    let Response::HostsCall(r) = c
        .call(Request::HostsCall(api::HostCall {
            name: "devbox".into(),
            method: "terminal.read".into(),
            payload: Request::TerminalRead(api::ReadParams {
                pane: 0,
                history: Some(0),
                endpoint: None,
            })
            .encode(),
        }))
        .await
        .expect("read")
    else {
        panic!("read");
    };
    let Response::TerminalRead(t) = Response::decode("terminal.read", &r.payload).expect("decode")
    else {
        panic!("read");
    };
    t.lines.join("\n")
}

fn normalized(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = text.split('\n').map(|l| l.trim_end().to_owned()).collect();
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_relayed_pane_resumes_from_the_journal_after_ssh_is_cut() {
    let two = Two::new();
    let mut c = two.client().await;
    let mut rx = c.pushed().expect("pushed");
    let Response::HostsConnect(s) = c
        .call(Request::HostsConnect(api::HostConnect {
            name: "devbox".into(),
            destination: "devbox".into(),
            dream: Some(
                PathBuf::from(EXE)
                    .with_file_name("dream")
                    .display()
                    .to_string(),
            ),
            tmux: Some(tmux_program().display().to_string()),
            tmux_socket: Some(two.far.socket().into()),
            tmux_socket_path: None,
            auto_reconnect: Some(true),
        }))
        .await
        .expect("connect")
    else {
        panic!("connect");
    };
    assert_eq!(s.state, api::LinkState::Live as i32);
    let far_pid = two.far_pid().expect("remote daemon");

    let Response::HostsSubscribe(sub) = c
        .call(Request::HostsSubscribe(api::HostSubscribe {
            name: "devbox".into(),
            subscribe: Some(api::TerminalSubscribe {
                pane: 0,
                ..api::TerminalSubscribe::default()
            }),
        }))
        .await
        .expect("subscribe")
    else {
        panic!("subscribe");
    };
    assert_eq!(sub.mode, api::SubscribeMode::Checkpoint as i32);
    let mut replica = Replica::new(0);
    replica.begin(&sub).expect("begin");
    let mut seen = Seen::default();

    two.type_far("echo one-$((1+1))");
    pump(&mut rx, &mut replica, &mut seen, "showed one-2", |r, _| {
        r.text().contains("\none-2")
    })
    .await;
    assert_eq!(seen.checkpoints, 1);

    // Cut SSH. While the link is down the remote pane keeps running and its
    // mirror keeps journaling.
    two.cut_ssh();
    two.type_far("echo two-$((2+2))");
    pump(
        &mut rx,
        &mut replica,
        &mut seen,
        "resumed with two-4",
        |r, _| r.text().contains("\ntwo-4"),
    )
    .await;
    assert_eq!(seen.checkpoints, 1, "the resume sent a new checkpoint");
    assert!(
        seen.ends.is_empty(),
        "the subscription ended: {:?}",
        seen.ends
    );
    assert_eq!(two.far_pid(), Some(far_pid), "the remote daemon restarted");
    let status = host_state(&c).await;
    assert_eq!(status.state, api::LinkState::Live as i32, "{status:?}");

    // The replica, built from one checkpoint and the journal alone, matches
    // the remote mirror.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let far = normalized(&far_text(&c).await);
        let near = normalized(&replica.text());
        if !far.is_empty() && near.ends_with(&far) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "replica\n{near:#?}\nremote mirror\n{far:#?}"
        );
        pump(&mut rx, &mut replica, &mut seen, "settled", |_, _| true).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    // A restart of the host's daemon is not a lost link: the journal is
    // gone, and the subscription ends saying so.
    Two::kill(&far_pid.to_string());
    pump(&mut rx, &mut replica, &mut seen, "ended", |_, s| {
        !s.ends.is_empty()
    })
    .await;
    assert_eq!(
        seen.ends[0].reason,
        api::EndReason::HostRestarted as i32,
        "{:?}",
        seen.ends
    );
    assert_eq!(seen.ends[0].subscription, sub.id);
    assert_ne!(two.far_pid(), Some(far_pid), "a new remote daemon runs");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hosts_topology_follows_changes_across_a_reconnect() {
    let two = Two::new();
    let mut c = two.client().await;
    let mut rx = c.pushed().expect("pushed");
    c.call(Request::HostsConnect(api::HostConnect {
        name: "devbox".into(),
        destination: "devbox".into(),
        dream: Some(
            PathBuf::from(EXE)
                .with_file_name("dream")
                .display()
                .to_string(),
        ),
        tmux: Some(tmux_program().display().to_string()),
        tmux_socket: Some(two.far.socket().into()),
        tmux_socket_path: None,
        auto_reconnect: Some(true),
    }))
    .await
    .expect("connect");
    let Response::HostsWatch(first) = c
        .call(Request::HostsWatch(api::HostRef {
            name: "devbox".into(),
        }))
        .await
        .expect("watch")
    else {
        panic!("watch");
    };
    let names = |u: &api::TopologyUpdate| -> Vec<String> {
        u.topology
            .as_ref()
            .map(|t| t.windows.iter().map(|w| w.name.clone()).collect())
            .unwrap_or_default()
    };
    let next_with = async |rx: &mut tokio::sync::mpsc::Receiver<Pushed>, after: u64, name: &str| {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            assert!(Instant::now() < deadline, "no topology with window {name}");
            let Ok(Some(Pushed::Event { topic, payload, .. })) =
                tokio::time::timeout(Duration::from_millis(200), rx.recv()).await
            else {
                continue;
            };
            if topic != "tmux.topology" {
                continue;
            }
            let u = api::TopologyUpdate::decode(payload.as_slice()).expect("update");
            assert!(u.revision > after, "revisions must increase");
            if names(&u).iter().any(|n| n == name) {
                return u;
            }
        }
    };
    two.far
        .run_checked(&["new-window", "-d", "-n", "alpha", "-t", "main"])
        .expect("window");
    let a = next_with(&mut rx, first.revision, "alpha").await;

    two.cut_ssh();
    two.far
        .run_checked(&["new-window", "-d", "-n", "beta", "-t", "main"])
        .expect("window");
    let b = next_with(&mut rx, a.revision, "beta").await;
    assert!(b.revision > a.revision);
}

/// Make the stand-in host a Linux x86-64 machine with its own home, with
/// version `old` installed, and server archives for this version in
/// `artifacts`. Every installed `dream` runs the real one.
fn fake_host_with(two: &Two, old: &str) -> PathBuf {
    fake_host_env(two, old, "")
}

/// Like `fake_host_with`, with `env` (shell lines) in the host's SSH
/// sessions.
fn fake_host_env(two: &Two, old: &str, env: &str) -> PathBuf {
    let root = &two.root;
    let home = root.join("far/home");
    let fakebin = root.join("far/fakebin");
    std::fs::create_dir_all(&fakebin).expect("dirs");
    let write_exe = |path: &std::path::Path, body: &str| {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(path, body).expect("write");
        std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .expect("chmod");
    };
    write_exe(
        &fakebin.join("uname"),
        "#!/bin/sh\ncase \"$1\" in -s) echo Linux;; -m) echo x86_64;; esac\n",
    );
    let dream = PathBuf::from(EXE).with_file_name("dream");
    let wrapper = format!("#!/bin/sh\nexec '{}' \"$@\"\n", dream.display());
    let base = home.join(".local/share/dreamer");
    write_exe(&base.join(format!("versions/{old}/bin/dream")), &wrapper);
    std::fs::write(
        base.join(format!("versions/{old}/VERSION")),
        format!("version {old}\n"),
    )
    .expect("VERSION");
    let _ = std::fs::remove_file(base.join("current"));
    std::os::unix::fs::symlink(format!("versions/{old}"), base.join("current")).expect("link");
    // The stand-in ssh, now with the host's home and uname.
    write_exe(
        &root.join("ssh"),
        &format!(
            r#"#!/bin/sh
while [ "$1" != -- ]; do shift; done
echo $$ > '{pid}'
export HOME='{home}' PATH='{fakebin}':"$PATH"
export DREAMER_RUNTIME_DIR='{rt}' DREAMER_STATE_DIR='{st}' DREAMER_DATA_DIR='{data}'
export DREAMER_FORBID_DEFAULT_TMUX=1 DREAMER_DAEMON='{daemon}'
{env}
exec /bin/sh -c "exec $3"
"#,
            pid = root.join("bridge-pid").display(),
            home = home.display(),
            fakebin = fakebin.display(),
            rt = root.join("far/rt").display(),
            st = root.join("far/st").display(),
            data = root.join("far/data").display(),
            daemon = EXE,
        ),
    );
    // This version's archive for the host.
    let version = env!("CARGO_PKG_VERSION");
    let artifacts = root.join("artifacts");
    let name = format!("dreamer-server-{version}-x86_64-unknown-linux-gnu");
    let stage = artifacts.join("stage").join(&name);
    write_exe(&stage.join("bin/dream"), &wrapper);
    std::fs::write(stage.join("VERSION"), format!("version {version}\n")).expect("VERSION");
    let tarball = artifacts.join(format!("{name}.tar.gz"));
    assert!(
        Command::new("tar")
            .arg("-C")
            .arg(artifacts.join("stage"))
            .arg("-czf")
            .arg(&tarball)
            .arg(&name)
            .status()
            .expect("tar")
            .success()
    );
    let out = Command::new("shasum")
        .args(["-a", "256"])
        .arg(&tarball)
        .output()
        .or_else(|_| Command::new("sha256sum").arg(&tarball).output())
        .expect("sha256");
    let sum = String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .next()
        .expect("sum")
        .to_owned();
    std::fs::write(
        artifacts.join(format!("{name}.tar.gz.sha256")),
        format!("{sum}  {name}.tar.gz\n"),
    )
    .expect("sha file");
    artifacts
}

async fn plan_id(c: &Client, artifacts: &std::path::Path) -> String {
    let Response::HostsInstallPlan(p) = c
        .call(Request::HostsInstallPlan(api::InstallPlanParams {
            name: "devbox".into(),
            artifacts: Some(artifacts.display().to_string()),
        }))
        .await
        .expect("plan")
    else {
        panic!("plan");
    };
    assert_eq!(p.target, "x86_64-unknown-linux-gnu");
    p.plan_id
}

async fn upgrade(
    c: &Client,
    artifacts: &std::path::Path,
    allow_older: bool,
) -> Result<api::UpgradeResult, client::ClientError> {
    let plan_id = plan_id(c, artifacts).await;
    match c
        .call(Request::HostsUpgrade(api::UpgradeParams {
            name: "devbox".into(),
            artifacts: Some(artifacts.display().to_string()),
            plan_id,
            allow_older,
        }))
        .await?
    {
        Response::HostsUpgrade(r) => Ok(r),
        other => panic!("{other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_upgrade_restarts_the_hosts_daemon_and_views_recover_from_a_checkpoint() {
    let two = Two::new();
    let artifacts = fake_host_with(&two, "0.0.9");
    let mut c = two.client().await;
    let mut rx = c.pushed().expect("pushed");
    let Response::HostsConnect(s) = c
        .call(Request::HostsConnect(api::HostConnect {
            name: "devbox".into(),
            destination: "devbox".into(),
            // No dream: the installed one is used.
            dream: None,
            tmux: Some(tmux_program().display().to_string()),
            tmux_socket: Some(two.far.socket().into()),
            tmux_socket_path: None,
            auto_reconnect: Some(true),
        }))
        .await
        .expect("connect")
    else {
        panic!("connect");
    };
    let pid_before = s.remote_pid.expect("remote pid");

    let Response::HostsSubscribe(sub) = c
        .call(Request::HostsSubscribe(api::HostSubscribe {
            name: "devbox".into(),
            subscribe: Some(api::TerminalSubscribe {
                pane: 0,
                ..api::TerminalSubscribe::default()
            }),
        }))
        .await
        .expect("subscribe")
    else {
        panic!("subscribe");
    };
    let mut replica = Replica::new(0);
    replica.begin(&sub).expect("begin");
    let mut seen = Seen::default();
    two.type_far("echo before-$((40+2))");
    pump(
        &mut rx,
        &mut replica,
        &mut seen,
        "showed before-42",
        |r, _| r.text().contains("\nbefore-42"),
    )
    .await;

    let r = upgrade(&c, &artifacts, false).await.expect("upgrade");
    assert!(r.restarted, "{r:?}");
    assert_eq!(r.from.as_deref(), Some("0.0.9"));
    assert_eq!(r.to, env!("CARGO_PKG_VERSION"));
    assert!(r.note.contains("restarted"), "{}", r.note);
    assert_eq!(r.pid_before, Some(pid_before));
    assert!(r.pid_after.is_some_and(|p| p != pid_before), "{r:?}");

    // The view's relay says the daemon restarted; the pane kept running.
    pump(
        &mut rx,
        &mut replica,
        &mut seen,
        "the relay ended",
        |_, s| !s.ends.is_empty(),
    )
    .await;
    assert_eq!(seen.ends[0].reason, api::EndReason::HostRestarted as i32);
    two.far
        .run_checked(&["has-session", "-t", "main"])
        .expect("the remote tmux kept running");
    // Following again starts from a fresh checkpoint that still shows it.
    let Response::HostsSubscribe(again) = c
        .call(Request::HostsSubscribe(api::HostSubscribe {
            name: "devbox".into(),
            subscribe: Some(api::TerminalSubscribe {
                pane: 0,
                ..api::TerminalSubscribe::default()
            }),
        }))
        .await
        .expect("subscribe again")
    else {
        panic!("subscribe");
    };
    assert_eq!(again.mode, api::SubscribeMode::Checkpoint as i32);
    let mut fresh = Replica::new(0);
    fresh.begin(&again).expect("begin");
    let before = seen.checkpoints;
    pump(
        &mut rx,
        &mut fresh,
        &mut seen,
        "a fresh checkpoint",
        |r, s| s.checkpoints > before && r.text().contains("\nbefore-42"),
    )
    .await;

    // The same version again: nothing happens.
    let r = upgrade(&c, &artifacts, false).await.expect("no-op");
    assert!(!r.restarted, "{r:?}");

    // Going back to an older version needs saying so.
    std::fs::write(
        two.root.join(format!(
            "far/home/.local/share/dreamer/versions/{}/VERSION",
            env!("CARGO_PKG_VERSION")
        )),
        "version 99.0.0\n",
    )
    .expect("pretend newer");
    let e = upgrade(&c, &artifacts, false)
        .await
        .expect_err("older refused");
    assert!(e.to_string().contains("newer"), "{e}");
    let r = upgrade(&c, &artifacts, true).await.expect("allowed");
    assert!(r.restarted);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_incompatible_host_is_refused_in_the_handshake_and_an_upgrade_fixes_it() {
    let two = Two::new();
    // The host's daemon is another build.
    let artifacts = fake_host_env(
        &two,
        "0.0.9",
        "export DREAMER_TEST_BUILD_FAMILY=another-build",
    );
    let c = two.client().await;
    let connect = api::HostConnect {
        name: "devbox".into(),
        destination: "devbox".into(),
        dream: None,
        tmux: Some(tmux_program().display().to_string()),
        tmux_socket: Some(two.far.socket().into()),
        tmux_socket_path: None,
        auto_reconnect: Some(true),
    };
    let e = c
        .call(Request::HostsConnect(connect.clone()))
        .await
        .expect_err("refused");
    assert!(e.to_string().contains("build family another-build"), "{e}");
    let s = host_state(&c).await;
    assert_eq!(s.failure, api::HostFailure::Incompatible as i32, "{s:?}");
    assert_eq!(s.next_retry_unix_ms, None, "never retried by itself");
    // Refused before Welcome: nothing of the host's was ever taken in.
    assert_eq!(s.remote_pid, None);
    assert!(s.remote.is_none());
    let detail = s.detail.unwrap_or_default();
    assert!(detail.contains("dream hosts upgrade devbox"), "{detail}");
    let old = two.far_pid().expect("the other build's daemon");

    // A matching build installed over it: the old daemon is stopped by its
    // pid, and the host connects.
    let artifacts2 = fake_host_env(&two, "0.0.9", "");
    assert_eq!(artifacts, artifacts2);
    let r = upgrade(&c, &artifacts, false).await.expect("upgrade");
    assert!(r.restarted, "{r:?}");
    let s = host_state(&c).await;
    assert_eq!(s.state, api::LinkState::Live as i32, "{s:?}");
    assert_ne!(s.remote_pid, Some(old));
    assert_eq!(
        s.remote.map(|v| v.build_family),
        Some(wire::Identity::current("test").build_family)
    );
}

/// Give the stand-in host a Dreamer `has` from pacman's package: `dream`
/// and `dreamer` on its PATH, and a `pacman` that owns them.
fn packaged_host(two: &Two, has: &str) -> PathBuf {
    let fakebin = two.root.join("far/fakebin");
    let write_exe = |name: &str, body: String| {
        let path = fakebin.join(name);
        std::fs::write(&path, body).expect("write");
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .expect("chmod");
    };
    write_exe(
        "dream",
        format!("#!/bin/sh\n[ \"$1\" = --version ] && echo 'dream {has}'\n"),
    );
    write_exe("dreamer", "#!/bin/sh\n".into());
    write_exe(
        "pacman",
        "#!/bin/sh\n[ \"$1\" = -Qqo ] && echo dreamer\n".into(),
    );
    std::fs::canonicalize(&fakebin).expect("fakebin")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_packaged_host_keeps_its_package_and_the_plan_and_the_result_say_so() {
    let two = Two::new();
    let artifacts = fake_host_with(&two, "0.0.9");
    let bin = packaged_host(&two, "0.0.9");
    let c = two.client().await;
    connect_devbox(&two, &c).await;
    let version = env!("CARGO_PKG_VERSION");

    let Response::HostsInstallPlan(plan) = c
        .call(Request::HostsInstallPlan(api::InstallPlanParams {
            name: "devbox".into(),
            artifacts: Some(artifacts.display().to_string()),
        }))
        .await
        .expect("plan")
    else {
        panic!("plan");
    };
    let sys = plan.system.clone().expect("the packaged Dreamer");
    assert_eq!(PathBuf::from(&sys.dream), bin.join("dream"));
    assert_eq!(sys.version.as_deref(), Some("0.0.9"));
    assert_eq!(
        PathBuf::from(sys.desktop.expect("desktop")),
        bin.join("dreamer")
    );
    assert_eq!(sys.manager.as_deref(), Some("pacman"));
    assert_eq!(sys.package.as_deref(), Some("dreamer"));
    assert!(!sys.matches);
    let update = format!("dream update --version {version}");
    assert_eq!(sys.update.as_deref(), Some(update.as_str()));
    assert_eq!(plan.notes.len(), 4, "{:?}", plan.notes);
    assert!(
        plan.notes[1].starts_with("It is not replaced"),
        "{:?}",
        plan.notes
    );
    assert!(plan.notes[3].contains(&update), "{:?}", plan.notes);

    // The upgrade installs the server alone, and says what it left.
    let r = upgrade(&c, &artifacts, false).await.expect("upgrade");
    assert!(r.restarted, "{r:?}");
    assert!(
        r.note.contains("was not changed and does not match") && r.note.contains(&update),
        "{}",
        r.note
    );
    assert_eq!(
        std::fs::read_to_string(bin.join("dream")).expect("the package's dream"),
        "#!/bin/sh\n[ \"$1\" = --version ] && echo 'dream 0.0.9'\n"
    );

    // Run again with nothing to do, it still says so.
    let r = upgrade(&c, &artifacts, false).await.expect("upgrade again");
    assert!(!r.restarted, "{r:?}");
    assert!(r.note.contains("does not match"), "{}", r.note);
}

/// A host where the install script put the desktop for this user keeps
/// it in the tree the server goes into: the plan says the server alone
/// takes its place and how to have the desktop again, and so does the
/// result.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hosts_per_user_desktop_is_named_in_the_plan_and_the_result() {
    let two = Two::new();
    let artifacts = fake_host_with(&two, "0.0.9");
    let base = two.root.join("far/home/.local/share/dreamer");
    let desktop = base.join("versions/0.0.9/bin/dreamer");
    std::fs::write(&desktop, "#!/bin/sh\n").expect("desktop");
    std::fs::set_permissions(
        &desktop,
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .expect("chmod");
    let c = two.client().await;
    connect_devbox(&two, &c).await;
    let version = env!("CARGO_PKG_VERSION");
    let again = format!("dream update --version {version}");

    let Response::HostsInstallPlan(plan) = c
        .call(Request::HostsInstallPlan(api::InstallPlanParams {
            name: "devbox".into(),
            artifacts: Some(artifacts.display().to_string()),
        }))
        .await
        .expect("plan")
    else {
        panic!("plan");
    };
    let said: Vec<&String> = plan
        .steps
        .iter()
        .filter(|s| s.contains("desktop"))
        .collect();
    assert_eq!(said.len(), 1, "{:?}", plan.steps);
    assert!(
        said[0].contains("no longer starts") && said[0].ends_with(&again),
        "{}",
        said[0]
    );

    let r = upgrade(&c, &artifacts, false).await.expect("upgrade");
    assert!(
        r.note.contains("replaced by the server alone") && r.note.ends_with(&again),
        "{}",
        r.note
    );
    // As said: the new version has no desktop, and the old one is kept.
    assert!(!base.join("current/bin/dreamer").exists());
    assert!(desktop.exists());

    // A host without one is told nothing of it.
    let two = Two::new();
    let artifacts = fake_host_with(&two, "0.0.9");
    let c = two.client().await;
    connect_devbox(&two, &c).await;
    let Response::HostsInstallPlan(plan) = c
        .call(Request::HostsInstallPlan(api::InstallPlanParams {
            name: "devbox".into(),
            artifacts: Some(artifacts.display().to_string()),
        }))
        .await
        .expect("plan")
    else {
        panic!("plan");
    };
    assert!(
        !plan.steps.iter().any(|s| s.contains("desktop")),
        "{:?}",
        plan.steps
    );
}

async fn install_plan(c: &Client) -> Result<api::InstallPlan, client::ClientError> {
    match c
        .call(Request::HostsInstallPlan(api::InstallPlanParams {
            name: "devbox".into(),
            artifacts: None,
        }))
        .await?
    {
        Response::HostsInstallPlan(p) => Ok(p),
        other => panic!("{other:?}"),
    }
}

async fn install(c: &Client, plan_id: &str) -> Result<api::InstallResult, client::ClientError> {
    match c
        .call(Request::HostsInstall(api::InstallParams {
            name: "devbox".into(),
            artifacts: None,
            plan_id: plan_id.into(),
        }))
        .await?
    {
        Response::HostsInstall(r) => Ok(r),
        other => panic!("{other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_no_archive_here_the_releases_is_downloaded_checked_and_kept() {
    let two = Two::new();
    let artifacts = fake_host_with(&two, "0.0.9");
    let c = two.client().await;
    connect_devbox(&two, &c).await;
    let version = env!("CARGO_PKG_VERSION");
    let file = format!("dreamer-server-{version}-x86_64-unknown-linux-gnu.tar.gz");
    let current = || {
        std::fs::read_link(two.root.join("far/home/.local/share/dreamer/current")).expect("current")
    };

    // Not published: the plan says where it looked and what to do.
    let e = install_plan(&c).await.expect_err("nothing published");
    assert!(
        e.to_string().contains("DREAMER_SERVER_URL") && e.to_string().contains(&file),
        "{e}"
    );

    // Published (the stand-in release is a file:// directory).
    let release = two.root.join("release");
    std::fs::create_dir_all(&release).expect("release");
    for f in [file.clone(), format!("{file}.sha256")] {
        std::fs::copy(artifacts.join(&f), release.join(&f)).expect("publish");
    }
    let sum_file = release.join(format!("{file}.sha256"));
    let sum = std::fs::read_to_string(&sum_file).expect("sum");
    let p = install_plan(&c).await.expect("plan");
    assert_eq!(
        p.archive,
        format!("file://{}/{file}", release.display()),
        "{p:?}"
    );
    assert_eq!(
        p.size,
        std::fs::metadata(release.join(&file)).expect("size").len()
    );
    assert_eq!(Some(p.sha256.as_str()), sum.split_whitespace().next());
    assert!(p.steps[0].starts_with(&format!("Download {file}")), "{p:?}");

    // The release's checksum changed after the review: refused.
    let wrong = format!("{}  {file}\n", "0".repeat(64));
    std::fs::write(&sum_file, &wrong).expect("change the sum");
    let e = install(&c, &p.plan_id).await.expect_err("changed");
    assert!(e.to_string().contains("review it again"), "{e}");

    // A plan whose checksum the download does not match installs nothing
    // and keeps nothing.
    let bad = install_plan(&c).await.expect("plan with the wrong sum");
    let e = install(&c, &bad.plan_id).await.expect_err("mismatch");
    assert!(
        e.to_string().contains("SHA-256") && e.to_string().contains("nothing was installed"),
        "{e}"
    );
    let cache = two.root.join("data/server-archives");
    assert!(!cache.join(&file).exists());
    assert_eq!(current(), PathBuf::from("versions/0.0.9"));

    // The right one is downloaded, checked, kept, and installed.
    std::fs::write(&sum_file, &sum).expect("restore the sum");
    let p = install_plan(&c).await.expect("plan");
    let r = install(&c, &p.plan_id).await.expect("install");
    assert_eq!(r.version, version);
    assert_eq!(current(), PathBuf::from(format!("versions/{version}")));
    assert_eq!(
        std::fs::read(cache.join(&file)).expect("kept"),
        std::fs::read(artifacts.join(&file)).expect("archive")
    );
    let left: Vec<_> = std::fs::read_dir(&cache)
        .expect("cache")
        .filter_map(|e| Some(e.ok()?.file_name().to_string_lossy().into_owned()))
        .filter(|n| n.ends_with(".part"))
        .collect();
    assert!(left.is_empty(), "{left:?}");

    // Kept: the next plan takes it from the cache, with the release gone.
    std::fs::remove_dir_all(&release).expect("unpublish");
    let p = install_plan(&c).await.expect("plan from the cache");
    assert_eq!(p.archive, cache.join(&file).display().to_string());
    assert!(p.steps[0].starts_with("Send"), "{p:?}");
}

async fn connect_devbox(two: &Two, c: &Client) -> api::HostStatus {
    let Response::HostsConnect(s) = c
        .call(Request::HostsConnect(api::HostConnect {
            name: "devbox".into(),
            destination: "devbox".into(),
            dream: Some(
                PathBuf::from(EXE)
                    .with_file_name("dream")
                    .display()
                    .to_string(),
            ),
            tmux: Some(tmux_program().display().to_string()),
            tmux_socket: Some(two.far.socket().into()),
            tmux_socket_path: None,
            auto_reconnect: Some(true),
        }))
        .await
        .expect("connect")
    else {
        panic!("connect");
    };
    s
}

async fn subscribe_devbox(c: &Client) -> api::Subscription {
    let Response::HostsSubscribe(s) = c
        .call(Request::HostsSubscribe(api::HostSubscribe {
            name: "devbox".into(),
            subscribe: Some(api::TerminalSubscribe {
                pane: 0,
                ..api::TerminalSubscribe::default()
            }),
        }))
        .await
        .expect("subscribe")
    else {
        panic!("subscribe");
    };
    s
}

/// `dream hosts connect NAME` with no profile of that name: the name is
/// what SSH is given, as `ssh NAME` would be, and the failure is SSH's or
/// the host's, never "no such profile".
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_name_with_no_profile_is_the_ssh_destination() {
    let two = Two::new();
    let c = two.client().await;
    let answer = c
        .call(Request::HostsConnect(api::HostConnect {
            name: "elsewhere".into(),
            ..api::HostConnect::default()
        }))
        .await;
    if let Err(client::ClientError::Rpc(e)) = &answer {
        assert_ne!(e.code, api::code::NOT_FOUND, "{e:?}");
    }
    let host = host_state(&c).await;
    assert_eq!(
        (host.name.as_str(), host.destination.as_str()),
        ("elsewhere", "elsewhere"),
        "{host:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_host_link_outlives_every_local_client_and_ssh_cuts_find_the_same_daemon() {
    let two = Two::new();
    // A client (the GUI) connects the host and follows a pane, then goes
    // away entirely.
    let first = {
        let mut c = two.client().await;
        let mut rx = c.pushed().expect("pushed");
        let s = connect_devbox(&two, &c).await;
        let sub = subscribe_devbox(&c).await;
        let mut replica = Replica::new(0);
        replica.begin(&sub).expect("begin");
        let mut seen = Seen::default();
        two.type_far("echo first-$((1+1))");
        pump(&mut rx, &mut replica, &mut seen, "first-2", |r, _| {
            r.text().contains("\nfirst-2")
        })
        .await;
        (s.remote_instance.clone(), sub.epoch)
    };
    tokio::time::sleep(Duration::from_millis(500)).await;

    // The pane keeps working with no client at all.
    two.type_far("echo unseen-$((2+3))");

    // A new client finds the host still live on the same link, and the
    // remote mirror still in its first epoch: nothing was recaptured.
    let mut c = two.client().await;
    let mut rx = c.pushed().expect("pushed");
    let s = host_state(&c).await;
    assert_eq!(s.state, api::LinkState::Live as i32, "{s:?}");
    assert_eq!(s.remote_instance, first.0);
    let sub = subscribe_devbox(&c).await;
    assert_eq!(sub.epoch, first.1, "the remote mirror was recaptured");
    let mut replica = Replica::new(0);
    replica.begin(&sub).expect("begin");
    let mut seen = Seen::default();
    pump(&mut rx, &mut replica, &mut seen, "unseen-5", |r, _| {
        r.text().contains("\nunseen-5")
    })
    .await;

    // SSH cut. Output typed after it can only arrive over a new link, and
    // that link reaches the very same remote daemon.
    two.cut_ssh();
    two.type_far("echo after-$((3+4))");
    pump(
        &mut rx,
        &mut replica,
        &mut seen,
        "after-7 through the resumed relay",
        |r, _| r.text().contains("\nafter-7"),
    )
    .await;
    let s = host_state(&c).await;
    assert_eq!(s.state, api::LinkState::Live as i32, "{s:?}");
    assert_eq!(s.remote_instance, first.0, "a different remote daemon");
    assert!(seen.ends.is_empty(), "{:?}", seen.ends);
}

/// A web server on the "host's" loopback: every request gets `body`.
async fn serve(listener: tokio::net::TcpListener, body: std::sync::Arc<Vec<u8>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    while let Ok((mut s, _)) = listener.accept().await {
        let body = body.clone();
        tokio::spawn(async move {
            let (mut req, mut b) = (Vec::new(), [0u8; 1024]);
            while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                match s.read(&mut b).await {
                    Ok(0) | Err(_) => return,
                    Ok(n) => req.extend_from_slice(&b[..n]),
                }
            }
            let head = format!("HTTP/1.0 200 OK\r\nContent-Length: {}\r\n\r\n", body.len());
            let _ = s.write_all(head.as_bytes()).await;
            let _ = s.write_all(&body).await;
            let _ = s.shutdown().await;
        });
    }
}

/// `GET /` from 127.0.0.1:`port`: the response's body.
async fn get(port: u32) -> std::io::Result<Vec<u8>> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port as u16)).await?;
    s.write_all(b"GET / HTTP/1.0\r\nHost: localhost\r\n\r\n")
        .await?;
    let mut all = Vec::new();
    s.read_to_end(&mut all).await?;
    let at = all
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| std::io::Error::other("no response head"))?;
    Ok(all.split_off(at + 4))
}

async fn forward(c: &Client, port: u16) -> Result<api::HostForwarded, client::ClientError> {
    match c
        .call(Request::HostsForward(api::HostForward {
            name: "devbox".into(),
            port: u32::from(port),
        }))
        .await?
    {
        Response::HostsForward(f) => Ok(f),
        _ => panic!("forward"),
    }
}

/// Whether anything accepts on 127.0.0.1:`port`.
async fn accepting(port: u32) -> bool {
    tokio::net::TcpStream::connect(("127.0.0.1", port as u16))
        .await
        .is_ok()
}

/// An address of this machine that is not the loopback, when it has one
/// that this machine itself can reach. A firewall or a network tool may
/// drop a connection to the machine's own address: what is checked on
/// that address is then said to be not checked, and nothing waits on it.
fn outside_address() -> Option<std::net::IpAddr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    let ip = s.local_addr().ok()?.ip();
    if ip.is_loopback() || ip.is_unspecified() {
        return None;
    }
    // Reach means bytes both ways, not only a connection: a firewall can
    // let a connection to the machine's own address open and then carry
    // nothing on it.
    use std::io::{Read as _, Write as _};
    let wait = std::time::Duration::from_secs(2);
    let listener = std::net::TcpListener::bind((ip, 0)).ok()?;
    let to = listener.local_addr().ok()?;
    let far = std::thread::spawn(move || -> Option<()> {
        let (mut s, _) = listener.accept().ok()?;
        s.set_read_timeout(Some(wait)).ok()?;
        let mut asked = [0u8; 4];
        s.read_exact(&mut asked).ok()?;
        s.write_all(&asked).ok()
    });
    let answered = (|| {
        let mut s = std::net::TcpStream::connect_timeout(&to, wait).ok()?;
        s.set_read_timeout(Some(wait)).ok()?;
        s.write_all(b"ping").ok()?;
        let mut back = [0u8; 4];
        s.read_exact(&mut back).ok()?;
        (&back == b"ping").then_some(())
    })();
    // A listener nobody connected to would wait for ever: it is left to
    // end with the test's process.
    if answered.is_some() {
        let _ = far.join();
    }
    answered.map(|()| ip)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_forward_reaches_the_hosts_loopback_and_closes_with_its_last_hold() {
    let two = Two::new();
    let mut c = two.client().await;
    let mut rx = c.pushed().expect("pushed");
    assert_eq!(
        connect_devbox(&two, &c).await.state,
        api::LinkState::Live as i32
    );
    // The "host" here is this machine: its server listens on the loopback
    // only, and the forward reaches it through the host's daemon.
    let server = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("server");
    let port = server.local_addr().expect("addr").port();
    let mut body = Vec::with_capacity(8 << 20);
    let mut x = 0x2545_f491_u32;
    while body.len() < 8 << 20 {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        body.extend_from_slice(&x.to_le_bytes());
    }
    let body = std::sync::Arc::new(body);
    tokio::spawn(serve(server, body.clone()));

    // A connection with an agent's reach to hosts, but not web.forward.
    let agent = two.client().await;
    let _ = agent
        .call(Request::GrantsNarrow(api::Grant {
            methods: vec!["hosts.*".into(), "web.open".into()],
            all_panes: true,
            ..api::Grant::default()
        }))
        .await
        .expect("narrow");
    let e = forward(&agent, port).await.expect_err("no web.forward");
    assert!(e.to_string().contains("hosts.forward"), "{e}");
    let open = Request::HostsCall(api::HostCall {
        name: "devbox".into(),
        method: "web.open".into(),
        payload: Request::WebOpen(api::WebOpen {
            url: format!("localhost:{port}"),
            ..api::WebOpen::default()
        })
        .encode(),
    });
    let e = agent.call(open).await.expect_err("a page on the loopback");
    assert!(e.to_string().contains("web.forward"), "{e}");

    // The owner's forward: a loopback port of this machine, and only that.
    let f = forward(&c, port).await.expect("forward");
    assert_ne!(f.local_port, u32::from(port));
    match outside_address() {
        Some(ip) => assert!(
            tokio::net::TcpStream::connect((ip, f.local_port as u16))
                .await
                .is_err(),
            "the forward answers on {ip}"
        ),
        None => println!("no address besides the loopback: outside reach not checked"),
    }

    // Four 8 MiB pages at once, byte for byte, while the host's terminal
    // keeps showing what it prints.
    let sub = subscribe_devbox(&c).await;
    let mut replica = Replica::new(0);
    replica.begin(&sub).expect("begin");
    let mut seen = Seen::default();
    two.type_far("echo ready-$((1+1))");
    pump(&mut rx, &mut replica, &mut seen, "ready-2", |r, _| {
        r.text().contains("\nready-2")
    })
    .await;
    let started = Instant::now();
    let busy = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let downloads: Vec<_> = (0..4)
        .map(|_| {
            let (body, busy, port) = (body.clone(), busy.clone(), f.local_port);
            tokio::spawn(async move {
                let mut bytes = 0;
                while busy.load(std::sync::atomic::Ordering::SeqCst) || bytes == 0 {
                    let got = get(port).await.expect("page");
                    assert!(got == *body, "a page arrived changed ({} bytes)", got.len());
                    bytes += got.len();
                }
                bytes
            })
        })
        .collect();
    let mut worst = Duration::ZERO;
    for i in 0..10 {
        // The wait for the shell is not part of the echo's time.
        two.far.wait_prompt("main").expect("prompt");
        let t = Instant::now();
        two.type_far(&format!("echo mark-$(({i}+100))"));
        let want = format!("\nmark-{}", i + 100);
        pump(&mut rx, &mut replica, &mut seen, &want, |r, _| {
            r.text().contains(&want)
        })
        .await;
        worst = worst.max(t.elapsed());
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    busy.store(false, std::sync::atomic::Ordering::SeqCst);
    let mut bytes = 0;
    for d in downloads {
        bytes += d.await.expect("downloads");
    }
    println!(
        "forward: {bytes} bytes in {} ms; slowest terminal echo meanwhile {} ms",
        started.elapsed().as_millis(),
        worst.as_millis()
    );
    assert!(worst < Duration::from_secs(2), "terminal output waited");

    // Holds of one port share its listener, which closes with the last.
    let again = forward(&c, port).await.expect("second hold");
    assert_eq!(again.local_port, f.local_port);
    let unforward = |id| Request::HostsUnforward(api::HostForwardRef { forward: id });
    c.call(unforward(f.forward)).await.expect("release one");
    assert_eq!(
        get(f.local_port).await.expect("still held").len(),
        body.len()
    );
    c.call(unforward(again.forward))
        .await
        .expect("release last");
    assert!(
        !accepting(f.local_port).await,
        "the listener outlived its holds"
    );
    assert!(c.call(unforward(again.forward)).await.is_err());

    // A connection's holds go with it.
    let other = two.client().await;
    let held = forward(&other, port).await.expect("forward");
    assert!(accepting(held.local_port).await);
    drop(other);
    let deadline = Instant::now() + Duration::from_secs(5);
    while accepting(held.local_port).await {
        assert!(
            Instant::now() < deadline,
            "a closed connection's forward stayed"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Send `request` to 127.0.0.1:`port` and read until the other side
/// closes.
async fn exchange(port: u32, request: &[u8]) -> Vec<u8> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port as u16))
        .await
        .expect("the proxy's port");
    s.write_all(request).await.expect("request");
    let mut all = Vec::new();
    // A proxy that never answers fails the test; it does not hang it.
    let asked = String::from_utf8_lossy(request);
    let asked = asked.lines().next().unwrap_or_default();
    tokio::time::timeout(std::time::Duration::from_secs(60), s.read_to_end(&mut all))
        .await
        .unwrap_or_else(|_| {
            panic!(
                "the proxy did not answer `{asked}` within a minute (it had sent {} bytes)",
                all.len()
            )
        })
        .ok();
    all
}

/// The status line of a response.
fn status(response: &[u8]) -> String {
    String::from_utf8_lossy(response)
        .lines()
        .next()
        .unwrap_or_default()
        .to_owned()
}

/// What follows a response's head.
fn body_of(response: &[u8]) -> &[u8] {
    response
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map_or(&[][..], |at| &response[at + 4..])
}

async fn proxy(c: &Client) -> Result<api::HostProxied, client::ClientError> {
    match c
        .call(Request::HostsProxy(api::HostProxy {
            name: "devbox".into(),
        }))
        .await?
    {
        Response::HostsProxy(p) => Ok(p),
        _ => panic!("proxy"),
    }
}

/// `Proxy-Authorization` for a proxy's user and secret.
fn authorization(p: &api::HostProxied) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes = format!("{}:{}", p.user, p.secret).into_bytes();
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = u32::from(c[0]) << 16
            | u32::from(*c.get(1).unwrap_or(&0)) << 8
            | u32::from(*c.get(2).unwrap_or(&0));
        for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            out.push(if i <= c.len() {
                ABC[(n >> shift) as usize & 63] as char
            } else {
                '='
            });
        }
    }
    format!("Proxy-Authorization: Basic {out}\r\n")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_proxy_loads_pages_from_the_host_under_its_secret_and_the_hosts_rule() {
    let two = Two::new();
    let c = two.client().await;
    assert_eq!(
        connect_devbox(&two, &c).await.state,
        api::LinkState::Live as i32
    );
    // The "host" is this machine: a page on its loopback, asked for by
    // name through the host's daemon.
    let server = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("server");
    let port = server.local_addr().expect("addr").port();
    let mut body = Vec::with_capacity(1 << 20);
    let mut x = 0x9e37_79b9_u32;
    while body.len() < 1 << 20 {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        body.extend_from_slice(&x.to_le_bytes());
    }
    let body = std::sync::Arc::new(body);
    tokio::spawn(serve(server, body.clone()));

    // A connection that may forward loopback ports may not proxy.
    let agent = two.client().await;
    let _ = agent
        .call(Request::GrantsNarrow(api::Grant {
            methods: vec!["hosts.*".into(), "web.forward".into()],
            all_panes: true,
            ..api::Grant::default()
        }))
        .await
        .expect("narrow");
    let e = proxy(&agent).await.expect_err("no web.proxy");
    assert!(e.to_string().contains("hosts.proxy"), "{e}");

    // Nor does the owner, until the host's profile says its pages load
    // through it.
    let e = proxy(&c).await.expect_err("no `pages: host`");
    assert!(e.to_string().contains("pages: host"), "{e}");
    let config = two.root.join("config");
    std::fs::create_dir_all(&config).expect("config dir");
    std::fs::write(
        config.join("hosts.yaml"),
        "hosts:\n  - {name: devbox, destination: devbox, pages: host}\n",
    )
    .expect("hosts.yaml");
    let Response::HostsList(l) = c
        .call(Request::HostsList(api::Empty {}))
        .await
        .expect("list")
    else {
        panic!("list");
    };
    assert!(
        l.hosts
            .iter()
            .any(|h| h.name == "devbox" && h.pages_through_host),
        "{l:?}"
    );

    let p = proxy(&c).await.expect("proxy");
    assert_eq!(p.user, "dreamer");
    assert_eq!(p.secret.len(), 64, "a 256-bit secret, as hex");
    let auth = authorization(&p);
    match outside_address() {
        Some(ip) => assert!(
            tokio::net::TcpStream::connect((ip, p.local_port as u16))
                .await
                .is_err(),
            "the proxy answers on {ip}"
        ),
        None => println!("no address besides the loopback: outside reach not checked"),
    }

    // Without the secret, or with another, nothing is opened.
    let plain = |auth: &str| {
        format!("GET http://localhost:{port}/ HTTP/1.1\r\nHost: localhost:{port}\r\n{auth}\r\n")
    };
    let connect = |target: &str| format!("CONNECT {target} HTTP/1.1\r\n{auth}\r\n");
    for bad in [
        plain(""),
        plain("Proxy-Authorization: Basic ZHJlYW1lcjp3cm9uZw==\r\n"),
        format!("CONNECT localhost:{port} HTTP/1.1\r\n\r\n"),
    ] {
        let r = exchange(p.local_port, bad.as_bytes()).await;
        assert!(status(&r).contains(" 407 "), "{}", status(&r));
        assert!(
            String::from_utf8_lossy(&r).contains("Proxy-Authenticate: Basic"),
            "a challenge"
        );
    }

    // A plain request, and a tunnel: the page, byte for byte.
    let r = exchange(p.local_port, plain(&auth).as_bytes()).await;
    assert!(status(&r).contains(" 200 "), "{}", status(&r));
    assert!(
        body_of(&r) == body.as_slice(),
        "the page through a plain request"
    );
    let mut through = connect(&format!("localhost:{port}")).into_bytes();
    through.extend_from_slice(b"GET / HTTP/1.0\r\n\r\n");
    let r = exchange(p.local_port, &through).await;
    assert!(
        status(&r).contains(" 200 Connection established"),
        "{}",
        status(&r)
    );
    // The tunnel's own answer, then the origin's response inside it.
    let inner = body_of(&r);
    assert!(status(inner).contains(" 200 "), "{}", status(inner));
    assert!(
        body_of(inner) == body.as_slice(),
        "the page through a tunnel"
    );

    // Nothing listening there: said, not hung.
    let r = exchange(p.local_port, connect("localhost:1").as_bytes()).await;
    assert!(status(&r).contains(" 502 "), "{}", status(&r));

    // The host's own rule. An address of this machine that is not the
    // loopback stands in for "elsewhere on the host's network".
    match outside_address() {
        None => println!("no address besides the loopback: remote.outbound not checked"),
        Some(ip) => {
            let outside = tokio::net::TcpListener::bind((ip, 0))
                .await
                .expect("outside");
            let far = format!("{}", outside.local_addr().expect("addr"));
            tokio::spawn(serve(outside, std::sync::Arc::new(b"outside".to_vec())));
            let ask = || async {
                let mut through = connect(&far).into_bytes();
                through.extend_from_slice(b"GET / HTTP/1.0\r\n\r\n");
                exchange(p.local_port, &through).await
            };
            let r = ask().await;
            assert!(
                status(&r).contains(" 200 "),
                "any by default: {}",
                status(&r)
            );
            assert_eq!(body_of(body_of(&r)), b"outside");
            // Both daemons read this directory; the rule is the host's.
            let settings = two.root.join("config/dreamer.yaml");
            let until = |want: &'static str| {
                let ask = &ask;
                async move {
                    let deadline = Instant::now() + Duration::from_secs(20);
                    loop {
                        let r = ask().await;
                        if status(&r).contains(want) {
                            return r;
                        }
                        assert!(
                            Instant::now() < deadline,
                            "never answered {want}: {}",
                            status(&r)
                        );
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                }
            };
            std::fs::write(&settings, "remote:\n  outbound: loopback\n").expect("settings");
            let r = until(" 403 ").await;
            let why = String::from_utf8_lossy(body_of(&r)).into_owned();
            assert!(
                why.contains("devbox") && why.contains("remote.outbound (loopback)"),
                "{why}"
            );
            // Its own loopback is still reached.
            let r = exchange(p.local_port, plain(&auth).as_bytes()).await;
            assert!(status(&r).contains(" 200 "), "{}", status(&r));
            std::fs::write(&settings, format!("remote:\n  outbound: ['{ip}']\n"))
                .expect("settings");
            until(" 200 ").await;
            std::fs::write(&settings, "remote:\n  outbound: ['192.0.2.0/24']\n").expect("settings");
            until(" 403 ").await;
        }
    }

    // A second hold shares the listener and its secret; the port closes
    // with the last.
    let again = proxy(&c).await.expect("second hold");
    assert_eq!((again.local_port, &again.secret), (p.local_port, &p.secret));
    for hold in [p.forward, again.forward] {
        assert!(accepting(p.local_port).await);
        c.call(Request::HostsUnforward(api::HostForwardRef {
            forward: hold,
        }))
        .await
        .expect("unforward");
    }
    assert!(
        !accepting(p.local_port).await,
        "the proxy closed with its last hold"
    );
    // A new one has a new secret.
    let fresh = proxy(&c).await.expect("a new proxy");
    assert_ne!(fresh.secret, p.secret);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn screen_frames_pass_through_the_coordinator_across_switches_and_a_cut_link() {
    const FRAMES: &str = wire::feature::TERMINAL_FRAMES;
    let two = Two::new();
    let socket = two.root.join("rt/dreamerd.sock");
    let _ = two.client().await;
    let mut c = Client::connect_features(&socket, "test", 1 << 20, &[FRAMES])
        .await
        .expect("client");
    assert!(c.has_feature(FRAMES));
    let mut rx = c.pushed().expect("pushed");
    connect_devbox(&two, &c).await;
    let sub = subscribe_devbox(&c).await;
    let mut check = frames_check::Checker::new(&sub);
    let shows = |check: &frames_check::Checker, text: &str| {
        check.view.rows.iter().any(|r| r.text() == text)
    };
    two.type_far("seq 1 60000; echo FAR-DONE");
    for i in 0..20 {
        tokio::time::sleep(Duration::from_millis(20 + (i % 3) * 15)).await;
        let feed = if i % 2 == 0 {
            api::TerminalFeed::Frames
        } else {
            api::TerminalFeed::Stream
        };
        let Response::TerminalSetFeed(r) = c
            .call(Request::TerminalSetFeed(api::SetFeed {
                subscription: sub.id,
                feed: feed as i32,
            }))
            .await
            .expect("switch")
        else {
            panic!("switch");
        };
        check.switched(r);
        while let Ok(p) = rx.try_recv() {
            check.push(p);
        }
    }
    let Response::TerminalSetFeed(r) = c
        .call(Request::TerminalSetFeed(api::SetFeed {
            subscription: sub.id,
            feed: api::TerminalFeed::Frames as i32,
        }))
        .await
        .expect("switch")
    else {
        panic!("switch");
    };
    check.switched(r);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    while !(check.settled() && shows(&check, "FAR-DONE")) {
        let p = tokio::time::timeout_at(deadline, rx.recv())
            .await
            .expect("the output never finished")
            .expect("open");
        check.push(p);
    }
    assert!(check.checkpoints >= 10 && check.records > 0, "{check:?}");

    // On frames when the link is cut: the relay comes back on frames with a
    // full frame, numbered on from the last.
    let full = check.full_frames;
    two.cut_ssh();
    two.type_far("echo after-$((3+4))");
    while !shows(&check, "after-7") {
        let p = tokio::time::timeout_at(deadline, rx.recv())
            .await
            .expect("frames never came back after the cut")
            .expect("open");
        check.push(p);
    }
    assert!(check.full_frames > full, "{check:?}");

    // A hold through the coordinator: the host switches back to the
    // stream, and to frames again after the release, each time with a
    // notice in order with the data.
    let hold = |hold: bool| {
        c.call(Request::TerminalHoldFeed(api::HoldFeed {
            subscription: sub.id,
            hold,
        }))
    };
    hold(true).await.expect("hold");
    while !(check.notices == 1 && check.settled()) {
        let p = tokio::time::timeout_at(deadline, rx.recv())
            .await
            .expect("no switch to the stream for the hold")
            .expect("open");
        check.push(p);
    }
    assert!(!check.on_frames(), "{check:?}");
    hold(false).await.expect("release");
    two.type_far("printf '\\007'; seq 1 20000; printf '\\007'; echo FX''-FAR");
    while !(check.notices == 2 && check.bells == 2 && shows(&check, "FX-FAR")) {
        let p = tokio::time::timeout_at(deadline, rx.recv())
            .await
            .expect("not back on frames after the release, or no bells")
            .expect("open");
        check.push(p);
    }
    assert!(check.on_frames(), "{check:?}");
}

/// The names of a tmux server's windows.
fn windows(tmux: &TmuxServer) -> Vec<String> {
    tmux.run_checked(&["list-windows", "-a", "-F", "#{window_name}"])
        .expect("windows")
        .lines()
        .map(str::to_owned)
        .collect()
}

/// A desktop's prefix layer in a host's window: the prefix is the host's
/// tmux server's own, and the key after it runs on the host, with the
/// question a binding asks answered there. The local tmux is untouched.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_prefix_in_a_hosts_window_is_the_hosts_and_its_keys_run_there() {
    let two = Two::new();
    // Window names are compared below: tmux must not rename a window
    // after the program it finds running in it, a moment after it starts.
    for tmux in [&two.far, &two.near] {
        tmux.run_checked(&["set-option", "-gw", "automatic-rename", "off"])
            .expect("automatic-rename");
    }
    two.far
        .run_checked(&["set-option", "-g", "prefix", "C-a"])
        .expect("prefix");
    two.far
        .run_checked(&["set-option", "-gw", "mode-keys", "vi"])
        .expect("mode keys");
    // The host's own bindings: `|` splits to the right there, not `%`.
    two.far
        .run_checked(&["bind-key", "|", "split-window", "-h"])
        .expect("bind");
    two.far.run_checked(&["unbind-key", "%"]).expect("unbind");
    let c = two.client().await;
    c.call(Request::HostsConnect(api::HostConnect {
        name: "devbox".into(),
        destination: "devbox".into(),
        dream: Some(
            PathBuf::from(EXE)
                .with_file_name("dream")
                .display()
                .to_string(),
        ),
        tmux: Some(tmux_program().display().to_string()),
        tmux_socket: Some(two.far.socket().into()),
        tmux_socket_path: None,
        auto_reconnect: Some(true),
    }))
    .await
    .expect("connect");
    let (host, local) = (replica::Via::Host("devbox".into()), replica::Via::Local);
    // What a desktop's window asks tmux through.
    let keys = replica::clipboard::TmuxBuffers::start(two.root.join("rt/dreamerd.sock"))
        .expect("the desktop's connection");

    let far = keys.key_options(&host).await.expect("the host's options");
    assert_eq!((far.prefix.as_str(), far.mode_keys.as_str()), ("C-a", "vi"));
    assert!(far.asking.iter().any(|k| k == ","), "{far:?}");
    let near = keys.key_options(&local).await.expect("local options");
    assert_eq!(near.prefix, "C-b");
    // The keys the hint after the prefix lists are each server's own.
    let splits_right = |o: &api::KeyOptions| -> Vec<String> {
        o.everyday
            .iter()
            .filter(|k| k.action == "split-right")
            .map(|k| k.key.clone())
            .collect()
    };
    assert_eq!(splits_right(&far), ["|"]);
    assert_eq!(splits_right(&near), ["%"]);
    // A host this daemon does not know has no prefix layer.
    assert!(
        keys.key_options(&replica::Via::Host("nowhere".into()))
            .await
            .is_none()
    );

    let pane: u32 = two
        .far
        .run_checked(&["display-message", "-p", "-t", "main:", "#{pane_id}"])
        .expect("pane")
        .trim()
        .trim_start_matches('%')
        .parse()
        .expect("pane id");
    let (far_before, near_before) = (windows(&two.far), windows(&two.near));

    // A key that needs no answer: prefix c makes a window on the host.
    keys.prefix_key(&host, pane, "c".into(), None)
        .await
        .expect("prefix c");
    assert_eq!(windows(&two.far).len(), far_before.len() + 1);
    assert_eq!(windows(&two.near), near_before);

    // A key that asks: the question comes back, and the answer renames
    // the host's window.
    let asked = keys
        .prefix_key(&host, pane, ",".into(), None)
        .await
        .expect("prefix ,");
    let q = asked.prompt.expect("a question");
    assert_eq!(
        (q.kind.as_str(), q.label.as_str()),
        ("text", "(rename-window) ")
    );
    keys.prefix_key(&host, pane, ",".into(), Some("on the host".into()))
        .await
        .expect("answered");
    assert!(
        windows(&two.far).contains(&"on the host".to_owned()),
        "{:?}",
        windows(&two.far)
    );
    assert_eq!(windows(&two.near), near_before);

    // The host's key tables are the host's too: a key it binds without a
    // prefix enters a mode there, whose key runs there, and the local
    // tmux binds none of it.
    for bind in [
        vec!["bind-key", "-n", "F7", "switch-client", "-T", "far"],
        vec![
            "bind-key",
            "-T",
            "far",
            "w",
            "new-window",
            "-d",
            "-n",
            "in the mode",
        ],
    ] {
        two.far.run_checked(&bind).expect("bind");
    }
    let far = keys.key_options(&host).await.expect("the host's options");
    assert_eq!(far.root, ["F7"]);
    let near = keys.key_options(&local).await.expect("local options");
    assert_eq!(near.root, Vec::<String>::new());
    let entered = keys
        .typed_key(&host, pane, "F7".into(), Some(("root".into(), false)), None)
        .await
        .expect("F7");
    assert_eq!(entered.table.as_deref(), Some("far"));
    let left = keys
        .typed_key(&host, pane, "w".into(), Some(("far".into(), false)), None)
        .await
        .expect("w");
    assert_eq!(left.table, None);
    assert!(
        windows(&two.far).contains(&"in the mode".to_owned()),
        "{:?}",
        windows(&two.far)
    );
    assert_eq!(windows(&two.near), near_before);

    // Copy mode's copy and prefix ]: the host's buffers, not the local ones.
    keys.write(&host, "copied on the host".into());
    let deadline = Instant::now() + Duration::from_secs(10);
    while keys.newest(&host).await.as_deref() != Some("copied on the host") {
        assert!(Instant::now() < deadline, "the host's buffer never arrived");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        two.far.run_checked(&["show-buffer"]).expect("buffer"),
        "copied on the host"
    );
    assert!(
        keys.list(&host)
            .await
            .first()
            .is_some_and(|b| b.sample.contains("copied on the host")),
        "{:?}",
        keys.list(&host).await
    );
    assert!(keys.newest(&local).await.is_none());
}
