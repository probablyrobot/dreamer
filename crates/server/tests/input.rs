//! Input through the daemon: encoded against the pane's
//! canonical state and delivered to the real program in the pane.

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use api::{Request, Response, terminal_input::Event};
use client::{Client, ClientError};
use tmux_backend::TmuxServer;
use tmux_backend::server::tmux_program;

const EXE: &str = env!("CARGO_BIN_EXE_dreamerd");

struct Setup {
    root: PathBuf,
    tmux: TmuxServer,
    daemon: Child,
}

impl Setup {
    fn new() -> Setup {
        Setup::with_env(&[])
    }

    fn with_env(env: &[(&str, &str)]) -> Setup {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let root = PathBuf::from(format!(
            "/tmp/drm-in-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("root");
        let tmux = TmuxServer::start(100, 30, "/bin/sh").expect("tmux");
        tmux.run_checked(&["set-option", "-g", "default-shell", "/bin/sh"])
            .expect("shell");
        let daemon = Command::new(EXE)
            .args(["--background", "--tmux-socket", tmux.socket(), "--tmux"])
            .arg(tmux_program())
            .env("DREAMER_RUNTIME_DIR", root.join("rt"))
            .env("DREAMER_STATE_DIR", root.join("st"))
            // Its own configuration too: never the user's pins, settings or apps.
            .env("DREAMER_CONFIG_DIR", root.join("cfg"))
            .env("DREAMER_FORBID_DEFAULT_TMUX", "1")
            .envs(env.iter().copied())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("dreamerd");
        Setup { root, tmux, daemon }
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

    /// Type a command line into the pane once its shell waits for one.
    fn type_line(&self, line: &str) {
        self.tmux.type_line("main", line).expect("type");
    }

    fn screen(&self) -> String {
        self.tmux
            .run_checked(&["capture-pane", "-p", "-t", "main"])
            .unwrap_or_default()
    }

    /// Wait until a screen line equals `line` exactly (the shell's echo of
    /// the command never does, because markers are split with quotes).
    fn wait_line(&self, line: &str) -> String {
        let deadline = Instant::now() + Duration::from_secs(30);
        // `od` spacing differs between platforms: compare words.
        let words = |l: &str| l.split_whitespace().collect::<Vec<_>>().join(" ");
        loop {
            let s = self.screen();
            if s.lines().any(|l| words(l) == line) {
                return s;
            }
            assert!(Instant::now() < deadline, "never showed {line:?}:\n{s}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Wait until the daemon's mirror has a line equal to `line`: the
    /// mirror, not just tmux, must have seen what precedes it.
    async fn wait_mirror(&self, c: &Client, line: &str) {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if let Ok(Response::TerminalRead(t)) = c
                .call(Request::TerminalRead(api::ReadParams {
                    pane: 0,
                    history: Some(200),
                    endpoint: None,
                }))
                .await
                && t.lines.iter().any(|l| l.trim_end() == line)
            {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "the mirror never showed {line:?}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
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

async fn input(
    c: &Client,
    event: Event,
    generation: Option<u64>,
) -> Result<api::InputResult, ClientError> {
    match c
        .call(Request::TerminalInput(api::TerminalInput {
            pane: 0,
            generation,
            endpoint: None,
            client: None,
            event: Some(event),
            lease: None,
        }))
        .await?
    {
        Response::TerminalInput(r) => Ok(r),
        other => panic!("{other:?}"),
    }
}

fn key(name: &str) -> Event {
    Event::Key(api::KeyInput {
        key: name.into(),
        ..api::KeyInput::default()
    })
}

#[tokio::test]
async fn keys_are_encoded_against_the_pane_s_current_modes() {
    let s = Setup::new();
    let c = s.client().await;
    // Normal cursor mode: the program reads three raw bytes and shows them.
    s.type_line("stty raw -echo; printf 'K''1\\r\\n'; od -An -tx1 -N3; stty sane; echo D''ONE1");
    s.wait_mirror(&c, "K1").await;
    input(&c, key("ArrowUp"), None).await.expect("key");
    s.wait_line("1b 5b 41");
    // Type the next command only once the terminal is back in normal mode.
    s.wait_line("DONE1");
    // The program switches to application cursor mode first.
    s.type_line(
        "printf '\\033[?1h'; stty raw -echo; printf 'K''2\\r\\n'; od -An -tx1 -N3; stty sane",
    );
    s.wait_mirror(&c, "K2").await;
    input(&c, key("ArrowUp"), None).await.expect("key");
    s.wait_line("1b 4f 41");
    let e = input(&c, key("NoSuchKey"), None)
        .await
        .expect_err("unknown key");
    assert!(
        matches!(e, ClientError::Rpc(ref r) if r.code == api::code::INVALID_PARAMS),
        "{e}"
    );
}

#[tokio::test]
async fn kitty_keyboard_flags_a_program_pushes_are_not_used_and_its_query_gets_no_answer() {
    let s = Setup::new();
    let c = s.client().await;
    // The mirror is live first. tmux keeps no Kitty keyboard flags, so a
    // mirror attached later cannot learn flags pushed before it
    // (docs/tmux-bootstrap.md).
    s.type_line("echo L''IVE");
    s.wait_mirror(&c, "LIVE").await;
    // A program asks for the Kitty keyboard flags, then for DA1, the way
    // programs probe for the protocol. Only tmux's DA1 answer comes back:
    // tmux 3.8 does not answer the flags query, and mirrors never reply.
    s.type_line(
        "stty raw -echo min 64 time 10; printf '\\033[?u\\033[c'; dd bs=64 count=1 2>/dev/null | od -An -tx1; stty sane; echo D''ONE1",
    );
    let screen = s.wait_line("DONE1");
    // The first bytes back are tmux's DA1 answer (its attributes differ
    // between tmux builds): no flags reply (`CSI ? flags u`) came first.
    // `od` prints sixteen bytes to a line, so a longer answer runs on to
    // the next lines.
    let hex = |w: &&str| w.len() == 2 && w.bytes().all(|b| b.is_ascii_hexdigit());
    let reply: Vec<&str> = screen
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>())
        .skip_while(|w| w.first() != Some(&"1b"))
        .take_while(|w| !w.is_empty() && w.iter().all(hex))
        .flatten()
        .collect();
    assert!(!reply.is_empty(), "no reply bytes:\n{screen}");
    assert!(
        reply.starts_with(&["1b", "5b", "3f"])
            && reply.last() == Some(&"63")
            && !reply.contains(&"75"),
        "the reply was not DA1 alone: {reply:?}\n{screen}"
    );
    // A program that pushes the flags anyway (Claude Code pushes 5, then
    // sees no answer) gets keys as tmux would send them: tmux keeps no
    // flags, so Escape is ESC and Ctrl-C is ETX, never `CSI 27 u` or
    // `CSI 99;5u`.
    s.type_line(
        "printf '\\033[>5u'; stty raw -echo min 64 time 20; printf 'K''3\\r\\n'; dd bs=64 count=1 2>/dev/null | od -An -tx1; printf '\\033[<u'; stty sane; echo D''ONE3",
    );
    s.wait_mirror(&c, "K3").await;
    input(&c, key("Escape"), None).await.expect("escape");
    input(
        &c,
        Event::Key(api::KeyInput {
            key: "KeyC".into(),
            mods: 2,
            ..api::KeyInput::default()
        }),
        None,
    )
    .await
    .expect("ctrl-c");
    input(&c, Event::Text(api::TextInput { text: " ".into() }), None)
        .await
        .expect("space");
    let screen = s.wait_line("DONE3");
    assert!(
        screen
            .lines()
            .any(|l| l.split_whitespace().eq(["1b", "03", "20"])),
        "Escape, Ctrl-C and Space as tmux sends them:\n{screen}"
    );
}

#[tokio::test]
async fn a_one_mib_paste_arrives_byte_for_byte() {
    let s = Setup::new();
    let c = s.client().await;
    const N: usize = 1 << 20;
    // Printable bytes only: paste neutralizes control sequences by design.
    let data: Vec<u8> = (0..N).map(|i| b'!' + (i * 7 % 90) as u8).collect();
    let out = s.root.join("paste.bin");
    s.type_line(&format!(
        "stty raw -echo; printf 'P''1\\r\\n'; head -c {N} > '{}'; stty sane; echo PAS''TED",
        out.display()
    ));
    s.wait_mirror(&c, "P1").await;
    // Larger than one request frame: the client sends it in parts and the
    // daemon encodes it as one paste.
    let r = client::paste(&c, 0, None, &data).await.expect("paste");
    assert_eq!(
        r.bytes as usize, N,
        "not bracketed: the program did not ask"
    );
    assert_eq!(r.batches, 512, "2 KiB per tmux batch");
    s.wait_line("PASTED");
    let got = std::fs::read(&out).expect("pasted file");
    assert_eq!(got.len(), N);
    assert!(got == data, "the paste was reordered or corrupted");
}

/// Unfinished pastes (a sender that stopped before the last part) hold
/// no more than a fixed total; finishing one makes room again.
#[tokio::test]
async fn unfinished_pastes_are_bounded() {
    let s = Setup::with_env(&[("DREAMER_TEST_PASTE_TOTAL", "524288")]);
    let c = s.client().await;
    s.type_line("echo RE''ADY");
    s.wait_mirror(&c, "READY").await;
    let part =
        |id: u64, data: Vec<u8>, more: bool| Event::Paste(api::PasteInput { data, more, id });
    let quarter = vec![b'x'; 256 << 10];
    input(&c, part(1, quarter.clone(), true), None)
        .await
        .expect("first");
    input(&c, part(2, quarter.clone(), true), None)
        .await
        .expect("second");
    let e = input(&c, part(3, vec![b'y'], true), None)
        .await
        .expect_err("over the total");
    assert!(
        matches!(e, ClientError::Rpc(ref r) if r.code == api::code::UNAVAILABLE),
        "{e}"
    );
    // The first finishes: its bytes go to the pane and stop counting.
    input(&c, part(1, Vec::new(), false), None)
        .await
        .expect("finish");
    input(&c, part(3, vec![b'y'], true), None)
        .await
        .expect("room again");
}

#[tokio::test]
async fn bracketed_paste_markers_appear_exactly_once() {
    let s = Setup::new();
    let c = s.client().await;
    let out = s.root.join("bracketed.bin");
    // 11 bytes of text plus the 6-byte start and end markers.
    s.type_line(&format!(
        "printf '\\033[?2004h'; stty raw -echo; printf 'B''1\\r\\n'; head -c 23 > '{}'; stty sane; printf '\\033[?2004l'; echo BDO''NE",
        out.display()
    ));
    s.wait_mirror(&c, "B1").await;
    client::paste(&c, 0, None, b"hello world")
        .await
        .expect("paste");
    s.wait_line("BDONE");
    assert_eq!(
        std::fs::read(&out).expect("file"),
        b"\x1b[200~hello world\x1b[201~"
    );
}

#[tokio::test]
async fn input_for_a_replaced_process_is_refused() {
    let s = Setup::new();
    let c = s.client().await;
    s.type_line("echo R''EADY");
    s.wait_mirror(&c, "READY").await;
    let Response::TerminalMirrors(m) = c
        .call(Request::TerminalMirrors(api::TopologyParams::default()))
        .await
        .expect("mirrors")
    else {
        panic!("mirrors")
    };
    let generation = m.mirrors[0].generation;
    input(
        &c,
        Event::Text(api::TextInput {
            text: "echo ok\r".into(),
        }),
        Some(generation),
    )
    .await
    .expect("current generation is accepted");
    s.tmux
        .run_checked(&["respawn-pane", "-k", "-t", "main", "/bin/sh"])
        .expect("respawn");
    // Wait until the daemon has the new process's mirror.
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Ok(Response::TerminalMirrors(m)) = c
            .call(Request::TerminalMirrors(api::TopologyParams::default()))
            .await
            && m.mirrors
                .iter()
                .any(|x| x.generation > generation && x.state == api::MirrorState::Live as i32)
        {
            break;
        }
        assert!(Instant::now() < deadline, "never saw the respawned mirror");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let e = input(
        &c,
        Event::Text(api::TextInput {
            text: "echo must-not-run\r".into(),
        }),
        Some(generation),
    )
    .await
    .expect_err("stale generation");
    assert!(
        matches!(e, ClientError::Rpc(ref r) if r.code == api::code::PRECONDITION),
        "{e}"
    );
    std::thread::sleep(Duration::from_millis(300));
    assert!(!s.screen().contains("must-not-run"));
}

fn mouse(action: api::MouseAction, button: api::MouseButton, col: u32, row: u32) -> Event {
    Event::Mouse(api::MouseInput {
        action: action as i32,
        button: button as i32,
        col,
        row,
        ..api::MouseInput::default()
    })
}

#[tokio::test]
async fn mouse_reaches_only_programs_that_track_it() {
    use api::{MouseAction as A, MouseButton as B};
    let s = Setup::new();
    let c = s.client().await;
    s.type_line("echo M''0");
    s.wait_mirror(&c, "M0").await;
    let r = input(&c, mouse(A::Press, B::Left, 3, 1), None)
        .await
        .expect("mouse");
    assert_eq!(r.bytes, 0, "the shell did not ask for mouse reports");
    // Normal tracking with SGR coordinates; the program reads one press and
    // one wheel step (9 + 10 bytes).
    s.type_line(
        "printf '\\033[?1000h\\033[?1006h'; stty raw -echo; printf 'M''1\\r\\n'; head -c 19 | tr '\\033' E; printf '\\r\\n'; stty sane; printf '\\033[?1000l\\033[?1006l'",
    );
    s.wait_mirror(&c, "M1").await;
    input(&c, mouse(A::Press, B::Left, 3, 1), None)
        .await
        .expect("press");
    input(&c, mouse(A::Press, B::WheelDown, 0, 0), None)
        .await
        .expect("wheel");
    s.wait_line("E[<0;4;2ME[<65;1;1M");
    let e = input(&c, mouse(A::Unspecified, B::Left, 0, 0), None)
        .await
        .expect_err("no action");
    assert!(
        matches!(e, ClientError::Rpc(ref r) if r.code == api::code::INVALID_PARAMS),
        "{e}"
    );
}

async fn leased(c: &Client, lease: &str, text: &str) -> Result<api::InputResult, ClientError> {
    match c
        .call(Request::TerminalInput(api::TerminalInput {
            pane: 0,
            lease: Some(lease.into()),
            event: Some(Event::Text(api::TextInput { text: text.into() })),
            ..api::TerminalInput::default()
        }))
        .await?
    {
        Response::TerminalInput(r) => Ok(r),
        other => panic!("{other:?}"),
    }
}

/// Automation types under a lease; a person typing into the
/// pane takes it over, and the automation's later input is refused instead
/// of landing in the middle of what the person is doing.
#[tokio::test]
async fn a_person_typing_takes_over_from_leased_automation() {
    let s = Setup::new();
    let agent = s.client().await;
    let person = s.client().await;
    s.type_line("echo R''EADY");
    s.wait_mirror(&agent, "READY").await;

    let Response::LeasesAcquire(lease) = agent
        .call(Request::LeasesAcquire(api::LeaseAcquire {
            pane: 0,
            ttl_ms: None,
        }))
        .await
        .expect("acquire")
    else {
        panic!("lease")
    };
    // Typed through the daemon, so wait for the shell here.
    s.tmux.wait_prompt("main").expect("prompt");
    leased(&agent, &lease.id, "echo AUTO''MATED\r")
        .await
        .expect("leased input");
    s.wait_line("AUTOMATED");

    // Another connection cannot use or take the lease.
    assert!(leased(&person, &lease.id, "x").await.is_err());
    assert!(
        person
            .call(Request::LeasesAcquire(api::LeaseAcquire {
                pane: 0,
                ttl_ms: None,
            }))
            .await
            .is_err()
    );

    // The person types; the agent's next input is refused.
    s.tmux.wait_prompt("main").expect("prompt");
    input(
        &person,
        Event::Text(api::TextInput {
            text: "echo PER''SON\r".into(),
        }),
        None,
    )
    .await
    .expect("person");
    s.wait_line("PERSON");
    let e = leased(&agent, &lease.id, "echo must-not-run\r")
        .await
        .expect_err("revoked");
    assert!(
        matches!(e, ClientError::Rpc(ref r) if r.code == api::code::PRECONDITION
            && r.message.contains("a person typed")),
        "{e}"
    );
    std::thread::sleep(Duration::from_millis(300));
    assert!(!s.screen().contains("must-not-run"));
}

/// A program that asked for modified keys (xterm's modifyOtherKeys, as
/// pi and Claude Code do under tmux) gets Shift-Enter, Ctrl-Enter,
/// Alt-Enter and Shift-Tab in the xterm form, whatever tmux's
/// `extended-keys-format` says: that option is for tmux's own clients.
#[tokio::test]
async fn modified_keys_reach_a_program_in_the_xterm_form_whatever_tmux_s_format() {
    let s = Setup::new();
    let c = s.client().await;
    s.tmux
        .run_checked(&["set-option", "-s", "extended-keys", "on"])
        .expect("extended-keys");
    s.type_line("echo L''IVE");
    s.wait_mirror(&c, "LIVE").await;
    for (n, format) in ["xterm", "csi-u"].into_iter().enumerate() {
        s.tmux
            .run_checked(&["set-option", "-s", "extended-keys-format", format])
            .expect("format");
        s.type_line(&format!(
            "clear; printf '\\033[>4;2m'; stty raw -echo min 64 time 20; printf 'K''{n}\\r\\n'; dd bs=64 count=1 2>/dev/null | od -An -tx1 | tr -d ' \\n'; printf '\\033[>4;0m'; stty sane; echo; echo D''ONE{n}"
        ));
        s.wait_mirror(&c, &format!("K{n}")).await;
        for (name, mods) in [("Enter", 1), ("Enter", 2), ("Enter", 4), ("Tab", 1)] {
            input(
                &c,
                Event::Key(api::KeyInput {
                    key: name.into(),
                    mods,
                    ..api::KeyInput::default()
                }),
                None,
            )
            .await
            .expect("key");
        }
        let screen = s.wait_line(&format!("DONE{n}"));
        // CSI 27 ; modifier ; code ~, with Shift 2, Alt 3, Ctrl 5.
        let hex = |text: &str| text.bytes().map(|b| format!("{b:02x}")).collect::<String>();
        let want = hex("\x1b[27;2;13~\x1b[27;5;13~\x1b[27;3;13~\x1b[27;2;9~");
        let got: String = screen.split_whitespace().collect();
        assert!(got.contains(&want), "with {format}:\n{screen}");
    }
}

/// tmux's mode on the pane (`view-mode`, `copy-mode`), or nothing.
fn pane_mode(s: &Setup) -> String {
    s.tmux.format("main", "#{pane_mode}").expect("mode")
}

#[tokio::test]
async fn typing_reaches_the_program_of_a_pane_tmux_put_in_view_mode() {
    let s = Setup::new();
    let c = s.client().await;
    s.tmux.wait_prompt("main").expect("prompt");
    s.type_line("echo RE''ADY");
    s.wait_mirror(&c, "READY").await;
    s.tmux.wait_prompt("main").expect("prompt");
    // A command tmux runs for a hook fails: tmux shows `'...' returned 1`
    // in the pane, in view mode, which takes the pane's keys. No Dreamer
    // view draws that mode, so the pane would look as usual and be dead.
    let _ = s
        .tmux
        .run(&["run-shell", "-b", "-t", "main", "echo relayout; exit 1"]);
    let deadline = Instant::now() + Duration::from_secs(30);
    while pane_mode(&s) != "view-mode" {
        assert!(Instant::now() < deadline, "tmux never entered view mode");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let text = |t: &str| Event::Text(api::TextInput { text: t.into() });
    input(&c, text("echo TY''PED"), None).await.expect("text");
    input(&c, key("Enter"), None).await.expect("enter");
    s.wait_line("TYPED");
    assert_eq!(pane_mode(&s), "");
}

#[tokio::test]
async fn typing_leaves_a_pane_in_tmux_copy_mode_there() {
    let s = Setup::new();
    let c = s.client().await;
    s.tmux.wait_prompt("main").expect("prompt");
    s.type_line("echo RE''ADY");
    s.wait_mirror(&c, "READY").await;
    // Copy mode started on purpose, by another tmux client.
    s.tmux
        .run_checked(&["copy-mode", "-t", "main"])
        .expect("copy mode");
    assert_eq!(pane_mode(&s), "copy-mode");
    input(&c, Event::Text(api::TextInput { text: "j".into() }), None)
        .await
        .expect("text");
    assert_eq!(pane_mode(&s), "copy-mode");
}

/// Pane 0 as the daemon's topology has it, once `done` holds for it.
async fn wait_pane(c: &Client, what: &str, done: impl Fn(&api::Pane) -> bool) -> api::Pane {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let Response::TmuxTopology(t) = c
            .call(Request::TmuxTopology(api::TopologyParams::default()))
            .await
            .expect("topology")
        else {
            panic!("topology")
        };
        let pane = t.panes.into_iter().find(|p| p.id == 0).expect("pane 0");
        if done(&pane) {
            return pane;
        }
        assert!(Instant::now() < deadline, "never: {what}: {pane:?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn the_topology_has_what_tmux_shows_in_view_mode_until_typing_leaves_it() {
    let s = Setup::new();
    let c = s.client().await;
    s.tmux.wait_prompt("main").expect("prompt");
    s.type_line("echo RE''ADY");
    s.wait_mirror(&c, "READY").await;
    s.tmux.wait_prompt("main").expect("prompt");
    let before = wait_pane(&c, "the pane", |_| true).await;
    assert_eq!((before.mode, before.mode_text), (None, Vec::new()));
    // A command tmux runs fails, as a hook's does: its output and its
    // status are over the pane, in view mode, where no Dreamer view draws
    // them. The topology has both the mode and the text.
    let _ = s
        .tmux
        .run(&["run-shell", "-b", "-t", "main", "echo relayout; exit 1"]);
    let shown = wait_pane(&c, "view mode with its text", |p| {
        p.mode.as_deref() == Some("view-mode") && p.mode_text.len() == 2
    })
    .await;
    assert_eq!(shown.mode_text[0], "relayout");
    assert!(
        shown.mode_text[1].ends_with("returned 1"),
        "{:?}",
        shown.mode_text
    );
    // tmux adds the next message to the open mode. The topology keeps to
    // the end of it: the last eight lines, the failed command's status
    // last.
    let _ = s.tmux.run(&[
        "run-shell",
        "-b",
        "-t",
        "main",
        "for i in 1 2 3 4 5 6 7 8 9 10 11 12; do echo line-$i; done; exit 3",
    ]);
    // The mode was open already, so tmux reports no change: something
    // else makes the daemon read tmux again.
    let deadline = Instant::now() + Duration::from_secs(30);
    let long = loop {
        s.tmux
            .run_checked(&["rename-window", "-t", "main", "again"])
            .expect("rename");
        s.tmux
            .run_checked(&["rename-window", "-t", "main", "more"])
            .expect("rename");
        tokio::time::sleep(Duration::from_millis(100)).await;
        let p = wait_pane(&c, "the pane", |_| true).await;
        if p.mode_text
            .last()
            .is_some_and(|l| l.ends_with("returned 3"))
        {
            break p;
        }
        assert!(Instant::now() < deadline, "never the later message: {p:?}");
    };
    assert_eq!(long.mode.as_deref(), Some("view-mode"));
    assert_eq!(long.mode_text.len(), 8, "{:?}", long.mode_text);
    assert_eq!(long.mode_text[0], "line-6");
    assert_eq!(long.mode_text[6], "line-12");

    // Typing leaves the mode, and the topology has neither any more.
    let text = |t: &str| Event::Text(api::TextInput { text: t.into() });
    input(&c, text("echo TY''PED"), None).await.expect("text");
    input(&c, key("Enter"), None).await.expect("enter");
    s.wait_line("TYPED");
    let after = wait_pane(&c, "no mode", |p| p.mode.is_none()).await;
    assert_eq!(after.mode_text, Vec::<String>::new());
}

#[tokio::test]
async fn focus_and_mouse_reports_neither_reach_a_mode_nor_leave_it() {
    use api::{MouseAction as A, MouseButton as B};
    let s = Setup::new();
    let c = s.client().await;
    // tmux's default keys for modes unless the editor is vi: with them
    // Escape, the first byte of every report, leaves a mode.
    s.tmux
        .run_checked(&["set-option", "-g", "mode-keys", "emacs"])
        .expect("mode keys");
    s.tmux.wait_prompt("main").expect("prompt");
    // The mirror follows the pane before the program asks for anything: a
    // mirror attached later reads the screen and the mouse modes from
    // tmux, which does not tell whether focus reports were asked for.
    s.type_line("echo RE''ADY");
    s.wait_mirror(&c, "READY").await;
    s.tmux.wait_prompt("main").expect("prompt");
    // A program that asked for focus reports and for the mouse, and shows
    // what it reads. A report is encoded only for a program that asked: a
    // shell's pane gets none.
    s.type_line(
        "printf '\\033[?1004h\\033[?1000h\\033[?1006h'; stty raw -echo; printf 'F''1\\r\\n'; cat -v",
    );
    s.wait_mirror(&c, "F1").await;
    let focus = |gained| Event::Focus(api::FocusInput { gained });
    let r = input(&c, focus(false), None).await.expect("focus");
    assert_eq!(r.bytes, 3, "the program asked for focus reports");

    let _ = s
        .tmux
        .run(&["run-shell", "-b", "-t", "main", "echo relayout; exit 1"]);
    wait_pane(&c, "view mode", |p| p.mode.as_deref() == Some("view-mode")).await;
    // In the mode tmux would take a report's bytes for keys. None is sent.
    for event in [
        focus(false),
        focus(true),
        mouse(A::Press, B::Left, 7, 7),
        mouse(A::Release, B::Left, 7, 7),
        mouse(A::Press, B::WheelDown, 0, 0),
    ] {
        let r = input(&c, event, None).await.expect("report");
        assert_eq!((r.bytes, r.batches), (0, 0));
    }
    assert_eq!(pane_mode(&s), "view-mode");

    // The mode ends (as `q` in a tmux client ends it): reports arrive
    // again, and the program has read none of those made meanwhile.
    s.tmux
        .run_checked(&["send-keys", "-X", "-t", "main", "cancel"])
        .expect("cancel");
    wait_pane(&c, "no mode", |p| p.mode.is_none()).await;
    let r = input(&c, mouse(A::Press, B::Left, 3, 1), None)
        .await
        .expect("press");
    assert_eq!(r.bytes, 9);
    // The focus report from before the mode, then this press, with
    // nothing in between.
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let screen = s.screen();
        if screen
            .lines()
            .any(|l| l.trim_end().ends_with("^[[O^[[<0;4;2M"))
        {
            break;
        }
        assert!(Instant::now() < deadline, "the program read:\n{screen}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
