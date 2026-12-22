//! Pressure: a pane flooding output and a subscriber that
//! never reads must not delay input to another pane.

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use api::{Request, Response, terminal_input::Event};
use client::Client;
use tmux_backend::TmuxServer;
use tmux_backend::server::tmux_program;

const EXE: &str = env!("CARGO_BIN_EXE_dreamerd");

/// One of these tests at a time. Each floods a pane and times typing into
/// another, so side by side they time each other's floods as well: with
/// three copies of this file running at once, the flood of the first test
/// was read at 0.2 to 0.5 MB/s and the test failed eight times in nine;
/// with one test of each copy at a time, once in eighteen (#636).
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct Setup {
    root: PathBuf,
    tmux: TmuxServer,
    daemon: Child,
    /// Let go last, once this test's tmux server and daemon are gone.
    _turn: std::sync::MutexGuard<'static, ()>,
}

impl Setup {
    /// Two panes: %0 and %1, both running /bin/sh.
    fn new(env: &[(&str, &str)]) -> Setup {
        // A test that failed in its turn leaves nothing the next one uses.
        let turn = ONE_AT_A_TIME
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let root = PathBuf::from(format!(
            "/tmp/drm-pr-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("root");
        let tmux = TmuxServer::start(100, 30, "/bin/sh").expect("tmux");
        tmux.run_checked(&["set-option", "-g", "default-shell", "/bin/sh"])
            .expect("shell");
        tmux.run_checked(&["split-window", "-t", "main", "/bin/sh"])
            .expect("split");
        let mut cmd = Command::new(EXE);
        cmd.args(["--background", "--tmux-socket", tmux.socket(), "--tmux"])
            .arg(tmux_program())
            .env("DREAMER_RUNTIME_DIR", root.join("rt"))
            .env("DREAMER_STATE_DIR", root.join("st"))
            // Its own configuration too: never the user's pins, settings or apps.
            .env("DREAMER_CONFIG_DIR", root.join("cfg"))
            .env("DREAMER_FORBID_DEFAULT_TMUX", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        for (k, v) in env {
            cmd.env(k, v);
        }
        let daemon = cmd.spawn().expect("dreamerd");
        Setup {
            root,
            tmux,
            daemon,
            _turn: turn,
        }
    }

    fn socket(&self) -> PathBuf {
        self.root.join("rt/dreamerd.sock")
    }

    async fn client(&self) -> Client {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match Client::connect(&self.socket(), "test").await {
                Ok(c) => return c,
                Err(_) if Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(50)).await
                }
                Err(e) => panic!("daemon never answered: {e}"),
            }
        }
    }

    /// Type a command line into the pane once its shell waits for one.
    fn type_into(&self, pane: u32, line: &str) {
        self.tmux
            .type_line(&format!("%{pane}"), line)
            .expect("type");
    }

    /// Interrupt the program flooding the pane. It reads nothing and the
    /// pane shows no prompt, so this does not wait for one.
    fn interrupt(&self, pane: u32) {
        self.tmux
            .run_checked(&["send-keys", "-t", &format!("%{pane}"), "C-c"])
            .expect("interrupt");
    }

    /// Whether the daemon's mirror of `pane` shows a line equal to `line`.
    async fn mirror_shows(&self, c: &Client, pane: u32, line: &str) -> bool {
        matches!(
            c.call(Request::TerminalRead(api::ReadParams {
                pane,
                history: Some(5),
                endpoint: None,
            }))
            .await,
            Ok(Response::TerminalRead(t)) if t.lines.iter().any(|l| l.trim_end() == line)
        )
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

/// Type `echo K<n>` into `pane` through the daemon and time how long until
/// the daemon's mirror shows the output: input delivery plus the echo's
/// way back, the latency a person would feel.
async fn round_trips(s: &Setup, c: &Client, pane: u32, n: usize) -> Vec<Duration> {
    // Every marker is new: one still on the screen from an earlier call
    // would be found before its echo came back, and time nothing.
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let mut times = Vec::new();
    for _ in 0..n {
        let i = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let marker = format!("RT{i}X");
        // Not part of the round trip: the shell has to be reading, or the
        // echo of what is typed shares a line with the marker.
        s.tmux.wait_prompt(&format!("%{pane}")).expect("prompt");
        let started = Instant::now();
        c.call(Request::TerminalInput(api::TerminalInput {
            pane,
            event: Some(Event::Text(api::TextInput {
                // Quotes split the marker so the echoed command never matches.
                text: format!("echo RT{i}''X\r"),
            })),
            ..api::TerminalInput::default()
        }))
        .await
        .expect("input");
        let deadline = started + Duration::from_secs(20);
        while !s.mirror_shows(c, pane, &marker).await {
            assert!(Instant::now() < deadline, "{marker} never came back");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        times.push(started.elapsed());
    }
    times.sort();
    times
}

fn p95(times: &[Duration]) -> Duration {
    times[(times.len() * 95 / 100).min(times.len() - 1)]
}

#[tokio::test]
async fn a_flooding_pane_and_a_stalled_subscriber_do_not_delay_another_pane() {
    // One mirror worker: both panes share an owner thread, the hard case.
    let s = Setup::new(&[("DREAMER_MIRROR_WORKERS", "1")]);
    let c = s.client().await;
    // Both panes live first.
    s.type_into(0, "echo A''READY");
    s.type_into(1, "echo B''READY");
    let deadline = Instant::now() + Duration::from_secs(30);
    while !(s.mirror_shows(&c, 0, "AREADY").await && s.mirror_shows(&c, 1, "BREADY").await) {
        assert!(Instant::now() < deadline, "panes never came up");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let quiet = round_trips(&s, &c, 1, 20).await;

    // Pane %0 floods, and a subscriber to it never reads its stream.
    let stalled = Client::connect_with(&s.socket(), "stalled", 1)
        .await
        .expect("stalled client");
    let _sub = stalled
        .call(Request::TerminalSubscribe(api::TerminalSubscribe {
            pane: 0,
            ..api::TerminalSubscribe::default()
        }))
        .await
        .expect("subscribe");
    s.type_into(
        0,
        "yes 0123456789abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz",
    );
    tokio::time::sleep(Duration::from_secs(1)).await;
    // A large paste into the busy pane at the same time.
    let paster = s.client().await;
    let paste = tokio::spawn(async move {
        let data = vec![b'p'; 8 << 20];
        let t = Instant::now();
        let r = client::paste(&paster, 0, None, &data).await;
        (r.is_ok(), t.elapsed())
    });
    let before = ingested(&c, 0).await;
    let t = Instant::now();
    let busy = round_trips(&s, &c, 1, 20).await;
    let rate = (ingested(&c, 0).await - before) as f64 / t.elapsed().as_secs_f64() / 1e6;
    s.interrupt(0);
    let (pasted, paste_time) = paste.await.expect("paste task");

    println!(
        "pressure: pane %1 input round trip p95 {:?} quiet, {:?} with %0 flooding ({rate:.1} MB/s ingested), a stalled subscriber, and an 8 MiB paste to %0 ({} in {paste_time:?}) (max {:?})",
        p95(&quiet),
        p95(&busy),
        if pasted { "delivered" } else { "failed" },
        busy.last().copied().unwrap_or_default()
    );
    assert!(
        rate > 1.0,
        "pane %0 was not really flooding ({rate:.2} MB/s)"
    );
    assert!(
        p95(&busy) < Duration::from_millis(250).max(p95(&quiet) * 5),
        "input to a quiet pane was delayed by a busy one: p95 {:?} (quiet {:?}); every round trip: {busy:?}",
        p95(&busy),
        p95(&quiet)
    );
}

async fn ingested(c: &Client, pane: u32) -> u64 {
    let Ok(Response::TerminalMirrors(m)) = c
        .call(Request::TerminalMirrors(api::TopologyParams::default()))
        .await
    else {
        return 0;
    };
    m.mirrors
        .iter()
        .find(|x| x.pane == pane)
        .map_or(0, |x| x.ingested_bytes)
}

async fn reattaches(c: &Client, pane: u32) -> u32 {
    let Ok(Response::TerminalMirrors(m)) = c
        .call(Request::TerminalMirrors(api::TopologyParams::default()))
        .await
    else {
        return 0;
    };
    m.mirrors
        .iter()
        .find(|x| x.pane == pane)
        .map_or(0, |x| x.reattaches)
}

#[tokio::test]
async fn a_pane_that_outruns_its_mirror_is_reattached_without_stalling_others() {
    // Pane %0's output takes 2 ms per chunk to apply, so a flood fills its
    // worker's lane; %0 and %1 are on different workers, so only a router
    // waiting on %0 could delay %1.
    let s = Setup::new(&[
        ("DREAMER_MIRROR_WORKERS", "2"),
        ("DREAMER_TEST_SLOW_PANE", "0:2000"),
    ]);
    let c = s.client().await;
    s.type_into(0, "echo A''READY");
    s.type_into(1, "echo B''READY");
    let deadline = Instant::now() + Duration::from_secs(30);
    while !(s.mirror_shows(&c, 0, "AREADY").await && s.mirror_shows(&c, 1, "BREADY").await) {
        assert!(Instant::now() < deadline, "panes never came up");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let mut follower = replica::Follower::start(s.socket(), 0, replica::RetryPolicy::default())
        .await
        .expect("follow %0");
    let quiet = round_trips(&s, &c, 1, 10).await;

    s.type_into(
        0,
        "yes 0123456789abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz",
    );
    let deadline = Instant::now() + Duration::from_secs(30);
    while reattaches(&c, 0).await == 0 {
        assert!(Instant::now() < deadline, "pane %0 never outran its mirror");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let busy = round_trips(&s, &c, 1, 20).await;
    s.interrupt(0);
    s.type_into(0, "clear; echo A''FTER");
    println!(
        "pressure: pane %1 round trip p95 {:?} quiet, {:?} while %0 outran its mirror ({} reattaches)",
        p95(&quiet),
        p95(&busy),
        reattaches(&c, 0).await
    );
    // A router waiting on %0 would delay every round trip, so all but two
    // must be quick. Two may be slow: the round trip under way when %0 is
    // captured again waits for the capture, and that wait is tmux's own.
    // tmux runs one command at a time, and writing out a full history
    // (50,000 lines here, about 3.4 MB) takes it 160 to 250 ms on a
    // 24-core x86-64 machine; a `send-keys` from any other client waits
    // as long, with no Dreamer running. With a history of 1,000 lines the
    // slow round trip is gone. None may take long.
    let bound = Duration::from_millis(250).max(p95(&quiet) * 5);
    let all_but_two = busy[busy.len() - 3];
    assert!(
        all_but_two < bound,
        "a pane that outran its mirror delayed another: {busy:?} (quiet p95 {:?})",
        p95(&quiet)
    );
    assert!(
        p95(&busy) < Duration::from_secs(2),
        "a round trip stalled while a pane outran its mirror: {busy:?}"
    );

    // The mirror of %0 recovers and shows the truth, and a follower that
    // was ended as reattached follows on from a fresh checkpoint.
    let deadline = Instant::now() + Duration::from_secs(60);
    while !s.mirror_shows(&c, 0, "AFTER").await {
        assert!(
            Instant::now() < deadline,
            "the mirror of %0 never caught up"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let deadline = Instant::now() + Duration::from_secs(60);
    while !follower
        .replica()
        .text()
        .lines()
        .any(|l| l.trim_end() == "AFTER")
    {
        assert!(Instant::now() < deadline, "the follower never caught up");
        let _ = tokio::time::timeout(Duration::from_millis(500), follower.step()).await;
    }
    assert!(
        follower.checkpoints >= 2,
        "the follower did not restart from a checkpoint"
    );
}

#[tokio::test]
async fn a_reattach_that_fails_is_tried_again_and_the_follower_goes_on() {
    // Pane %0 outruns its mirror, and its next two attaches fail. A failed
    // flow would keep the old mirror, with its subscribers given neither
    // records nor an end.
    let s = Setup::new(&[
        ("DREAMER_MIRROR_WORKERS", "2"),
        ("DREAMER_TEST_SLOW_PANE", "0:2000"),
        ("DREAMER_TEST_FAIL_REATTACH", "0:2"),
    ]);
    let c = s.client().await;
    s.type_into(0, "echo A''READY");
    let deadline = Instant::now() + Duration::from_secs(30);
    while !s.mirror_shows(&c, 0, "AREADY").await {
        assert!(Instant::now() < deadline, "the pane never came up");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let mut follower = replica::Follower::start(s.socket(), 0, replica::RetryPolicy::default())
        .await
        .expect("follow %0");
    s.type_into(
        0,
        "yes 0123456789abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz",
    );
    let deadline = Instant::now() + Duration::from_secs(30);
    while reattaches(&c, 0).await == 0 {
        assert!(Instant::now() < deadline, "pane %0 never outran its mirror");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    s.interrupt(0);
    s.type_into(0, "clear; echo A''FTER");
    let deadline = Instant::now() + Duration::from_secs(60);
    while !s.mirror_shows(&c, 0, "AFTER").await {
        assert!(
            Instant::now() < deadline,
            "the mirror of %0 never caught up after its attaches failed"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let deadline = Instant::now() + Duration::from_secs(60);
    while !follower
        .replica()
        .text()
        .lines()
        .any(|l| l.trim_end() == "AFTER")
    {
        assert!(Instant::now() < deadline, "the follower never caught up");
        let _ = tokio::time::timeout(Duration::from_millis(500), follower.step()).await;
    }
}

async fn stale(c: &Client, pane: u32) -> bool {
    let Ok(Response::TerminalMirrors(m)) = c
        .call(Request::TerminalMirrors(api::TopologyParams::default()))
        .await
    else {
        return false;
    };
    m.mirrors
        .iter()
        .any(|x| x.pane == pane && x.state == api::MirrorState::Stale as i32)
}

#[tokio::test]
async fn a_pane_that_keeps_outrunning_its_mirror_stays_paused_and_catches_up_lazily() {
    // ADR 0014. Pane %0 floods and its mirror is slow, so it outruns the
    // mirror again right after each re-attach. It must then stay paused
    // (stale) and be caught up about once a second, never captured over
    // and over: each capture stalls every other pane on the connection.
    // It goes stale only by holding the whole backlog again within a
    // second of an attach. A flood fills 8 MiB that fast on a quiet
    // machine only: on a loaded one %0 was attached again every two or
    // three seconds and never went stale (#636), so the backlog here is
    // one that a slow flood fills too.
    let s = Setup::new(&[
        ("DREAMER_MIRROR_WORKERS", "2"),
        ("DREAMER_TEST_SLOW_PANE", "0:2000"),
        ("DREAMER_TEST_BACKLOG", "262144"),
    ]);
    let c = s.client().await;
    s.type_into(0, "echo A''READY");
    s.type_into(1, "echo B''READY");
    let deadline = Instant::now() + Duration::from_secs(30);
    while !(s.mirror_shows(&c, 0, "AREADY").await && s.mirror_shows(&c, 1, "BREADY").await) {
        assert!(Instant::now() < deadline, "panes never came up");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let quiet = round_trips(&s, &c, 1, 10).await;

    s.type_into(
        0,
        "yes 0123456789abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz",
    );
    let deadline = Instant::now() + Duration::from_secs(30);
    while !stale(&c, 0).await {
        assert!(Instant::now() < deadline, "pane %0 never went stale");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    // Typing into %1 over several catch-ups of %0.
    let before = reattaches(&c, 0).await;
    let started = Instant::now();
    let mut busy = Vec::new();
    // When each catch-up was seen, and how %0's mirror was then: a run
    // that fails says how it got there (see #636).
    let mut seen: Vec<(u128, u32, bool)> = Vec::new();
    // The slowest single step, and when: the 4 s below is only 4 s if no
    // call hangs, and a p95 does not show one that does.
    let mut slowest = (Duration::ZERO, "", 0u128);
    while started.elapsed() < Duration::from_secs(4) {
        let at = started.elapsed().as_millis();
        let trips = round_trips(&s, &c, 1, 5).await;
        let asked = Instant::now();
        let now = (
            started.elapsed().as_millis(),
            reattaches(&c, 0).await - before,
            stale(&c, 0).await,
        );
        for (took, what) in [
            (trips[trips.len() - 1], "a round trip"),
            (asked.elapsed(), "terminal.mirrors"),
        ] {
            if took > slowest.0 {
                slowest = (took, what, at);
            }
        }
        busy.extend(trips);
        if seen.last().is_none_or(|l| (l.1, l.2) != (now.1, now.2)) {
            seen.push(now);
        }
    }
    busy.sort();
    let window = started.elapsed();
    let caught_up = reattaches(&c, 0).await - before;
    let evidence = format!(
        "slowest step: {} took {:?}, in the pass that began at {} ms; the window was {window:?}\n(ms, catch-ups, stale) as they changed: {seen:?}\nmirrors: {:?}\ndiagnostics: {:?}",
        slowest.1,
        slowest.0,
        slowest.2,
        c.call(Request::TerminalMirrors(api::TopologyParams::default()))
            .await,
        c.call(Request::DaemonDiagnostics(api::Empty {})).await,
    );
    println!(
        "lazy: pane %1 round trip p95 {:?} quiet, {:?} over {window:?} while %0 stayed stale ({caught_up} catch-ups, {} round trips; slowest step {} at {:?})",
        p95(&quiet),
        p95(&busy),
        busy.len(),
        slowest.1,
        slowest.0
    );
    // One call that hangs is a delay too, and it stretches the window the
    // catch-ups are counted over.
    assert!(
        slowest.0 < Duration::from_secs(5),
        "a call hung while %0 was stale: {} took {:?}\n{evidence}",
        slowest.1,
        slowest.0
    );
    assert!(
        p95(&busy) < Duration::from_millis(250).max(p95(&quiet) * 5),
        "a stale pane delayed another: p95 {:?} (quiet {:?})\n{evidence}",
        p95(&busy),
        p95(&quiet)
    );
    // About one a second: at most two for each second the loop really ran.
    let most = 2 * window.as_secs_f64().ceil() as u32;
    assert!(
        (1..=most).contains(&caught_up),
        "a stale pane is caught up about once a second, not {caught_up} times in {window:?}\n{evidence}"
    );

    // Its content is current when asked for.
    s.interrupt(0);
    s.type_into(0, "clear; echo A''FTER");
    let deadline = Instant::now() + Duration::from_secs(30);
    while !s.mirror_shows(&c, 0, "AFTER").await {
        assert!(
            Instant::now() < deadline,
            "the mirror of %0 never caught up"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test]
async fn busy_panes_stay_under_tmux_flow_control_with_other_sessions_attached() {
    // The daemon runs a control client in every session. tmux keeps
    // reading a pane while any attached control client was never told
    // about it, so unless every client but the pane's own has it off, a
    // flood outruns the client carrying it: tmux's replies wait behind
    // the backlog, and input to a quiet pane stalls for seconds. The same
    // load is timed first with one session, so a slow machine is compared
    // with itself.
    let s = Setup::new(&[]);
    let c = s.client().await;
    s.type_into(1, "echo B''READY");
    let deadline = Instant::now() + Duration::from_secs(30);
    while !s.mirror_shows(&c, 1, "BREADY").await {
        assert!(Instant::now() < deadline, "pane %1 never came up");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    s.type_into(
        0,
        "yes 0123456789abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz",
    );
    for _ in 0..7 {
        s.tmux
            .run_checked(&[
                "new-window",
                "-d",
                "-t",
                "main",
                "yes 0123456789abcdefghijklmnopqrstuvwxyz",
            ])
            .expect("busy window");
    }
    tokio::time::sleep(Duration::from_secs(3)).await;
    let alone = round_trips(&s, &c, 1, 20).await;
    for _ in 0..4 {
        s.tmux
            .run_checked(&["new-session", "-d", "/bin/sh"])
            .expect("session");
    }
    // The new sessions' clients attach, and their shells are mirrored.
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let clients = s
            .tmux
            .run_checked(&["list-clients", "-F", "#{client_name}"])
            .expect("clients");
        if clients.lines().count() >= 5 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the sessions' clients never attached"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    tokio::time::sleep(Duration::from_secs(3)).await;
    let shared = round_trips(&s, &c, 1, 20).await;
    s.interrupt(0);
    println!(
        "sessions: pane %1 input round trip p95 {:?} with 8 busy panes, {:?} with 4 more sessions attached",
        p95(&alone),
        p95(&shared)
    );
    assert!(
        p95(&shared) < Duration::from_millis(250).max(p95(&alone) * 3),
        "input to a quiet pane stalled once other sessions were attached: p95 {:?} (one session {:?})",
        p95(&shared),
        p95(&alone)
    );
}
