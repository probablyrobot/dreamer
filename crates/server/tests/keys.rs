//! The user's tmux keys through the daemon: `tmux.key_options` reads the
//! prefix and mode keys (never changing them), `tmux.prefix_key` types a
//! key after the prefix so tmux's own bindings run, and
//! `clipboard.list_tmux_buffers` lists the paste buffers for a chooser.

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use api::{Request, Response};
use client::Client;
use tmux_backend::TmuxServer;
use tmux_backend::server::tmux_program;

const EXE: &str = env!("CARGO_BIN_EXE_dreamerd");

struct Setup {
    root: PathBuf,
    tmux: TmuxServer,
    daemon: Child,
}

impl Setup {
    fn new(tag: &str) -> Setup {
        let root = PathBuf::from(format!("/tmp/drm-keys-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("config")).expect("root");
        let tmux = TmuxServer::start(80, 20, "/bin/sh").expect("tmux");
        let daemon = Command::new(EXE)
            .args(["--background", "--tmux-socket", tmux.socket(), "--tmux"])
            .arg(tmux_program())
            .env("DREAMER_RUNTIME_DIR", root.join("rt"))
            .env("DREAMER_STATE_DIR", root.join("st"))
            .env("DREAMER_CONFIG_DIR", root.join("config"))
            .env("DREAMER_FORBID_DEFAULT_TMUX", "1")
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
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                Err(e) => panic!("daemon never answered: {e}"),
            }
        }
    }

    fn tmux(&self, args: &[&str]) -> String {
        self.tmux.run_checked(args).expect("tmux")
    }

    fn windows(&self) -> Vec<String> {
        self.tmux(&["list-windows", "-a", "-F", "#{session_name}:#{window_name}"])
            .lines()
            .map(str::to_owned)
            .collect()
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

async fn key_options(c: &Client) -> api::KeyOptions {
    match c
        .call(Request::TmuxKeyOptions(api::KeyOptionsParams::default()))
        .await
        .expect("key options")
    {
        Response::TmuxKeyOptions(o) => o,
        other => panic!("unexpected {other:?}"),
    }
}

async fn prefix_key(c: &Client, pane: u32, key: &str) -> Result<api::PrefixKeyResult, String> {
    answer_prefix_key(c, pane, key, None).await
}

async fn answer_prefix_key(
    c: &Client,
    pane: u32,
    key: &str,
    answer: Option<&str>,
) -> Result<api::PrefixKeyResult, String> {
    match c
        .call(Request::TmuxPrefixKey(api::PrefixKey {
            endpoint: None,
            pane,
            key: key.into(),
            answer: answer.map(str::to_owned),
            ..api::PrefixKey::default()
        }))
        .await
    {
        Ok(Response::TmuxPrefixKey(r)) => Ok(r),
        Ok(other) => panic!("unexpected {other:?}"),
        Err(e) => Err(format!("{e:?}")),
    }
}

#[tokio::test]
async fn a_custom_prefix_and_mode_keys_are_read_and_prefix_keys_reach_tmux() {
    let s = Setup::new("opts");
    s.tmux(&["set-option", "-g", "prefix", "C-a"]);
    s.tmux(&["set-option", "-gw", "mode-keys", "vi"]);
    let c = s.client().await;
    let o = key_options(&c).await;
    assert_eq!(
        (o.prefix.as_str(), o.prefix2.as_str(), o.mode_keys.as_str()),
        ("C-a", "None", "vi")
    );
    assert!(!o.mode_style.is_empty());

    // Where tmux has its status line, and so asks a binding's question.
    assert_eq!(o.status_position, "bottom");

    // Changes are followed: the next read sees them.
    s.tmux(&["set-option", "-gw", "mode-keys", "emacs"]);
    s.tmux(&["set-option", "-g", "status-position", "top"]);
    let o = key_options(&c).await;
    assert_eq!(o.mode_keys, "emacs");
    assert_eq!(o.status_position, "top");

    let pane: u32 = s
        .tmux(&["display-message", "-p", "-t", "main:", "#{pane_id}"])
        .trim()
        .trim_start_matches('%')
        .parse()
        .expect("pane");
    // An unbound-by-Dreamer prefix key goes to tmux: prefix c makes a
    // window, as tmux's default binding says.
    let r = prefix_key(&c, pane, "c").await.expect("prefix c");
    assert_eq!(r.mode_cancelled, None);
    assert_eq!(s.windows().len(), 2, "{:?}", s.windows());
    // A binding the user added works the same way.
    s.tmux(&["bind-key", "-T", "prefix", "x", "new-window", "-n", "mine"]);
    prefix_key(&c, pane, "x").await.expect("prefix x");
    assert!(s.windows().contains(&"main:mine".to_owned()));
    // The options were only read.
    assert_eq!(s.tmux(&["show-options", "-gv", "prefix"]).trim(), "C-a");
    // A binding that asks first is not typed: its question comes back,
    // and with the answer tmux itself runs the binding.
    let r = prefix_key(&c, pane, ",").await.expect("prefix ,");
    let q = r.prompt.expect("a question");
    assert_eq!(
        (q.kind.as_str(), q.label.as_str()),
        ("text", "(rename-window) ")
    );
    // It starts from the name of the pane's window, which is unchanged.
    let before = s.windows();
    assert!(before.contains(&format!("main:{}", q.initial)), "{q:?}");
    answer_prefix_key(&c, pane, ",", Some("logs \"1\"; #x"))
        .await
        .expect("answered");
    let w = s.windows();
    assert!(w.contains(&"main:logs \"1\"; #x".to_owned()), "{w:?}");
    assert_eq!(w.len(), before.len());
    // An answer is one line.
    assert!(
        answer_prefix_key(&c, pane, ",", Some("a\nkill-server"))
            .await
            .is_err()
    );
    // One key name, never a command line.
    assert!(prefix_key(&c, pane, "c ; kill-server").await.is_err());
    assert!(prefix_key(&c, 9999, "c").await.is_err());
}

/// A key looked up in a key table, as a window that follows tmux's key
/// tables types it.
async fn table_key(
    c: &Client,
    pane: u32,
    key: &str,
    table: &str,
    repeating: bool,
) -> Result<api::PrefixKeyResult, String> {
    match c
        .call(Request::TmuxPrefixKey(api::PrefixKey {
            pane,
            key: key.into(),
            table: Some(table.into()),
            repeating: repeating.then_some(true),
            ..api::PrefixKey::default()
        }))
        .await
    {
        Ok(Response::TmuxPrefixKey(r)) => Ok(r),
        Ok(other) => panic!("unexpected {other:?}"),
        Err(e) => Err(format!("{e:?}")),
    }
}

#[tokio::test]
async fn keys_bound_without_a_prefix_repeating_keys_and_modes_reach_tmux() {
    let s = Setup::new("tables");
    let c = s.client().await;
    let pane: u32 = s
        .tmux(&["display-message", "-p", "-t", "main:", "#{pane_id}"])
        .trim()
        .trim_start_matches('%')
        .parse()
        .expect("pane");
    // What the program in the pane is sent shows on its screen.
    s.tmux(&["respawn-pane", "-k", "-t", "main:", "cat"]);
    let screen = || {
        s.tmux(&["capture-pane", "-p", "-t", "main:"])
            .trim()
            .to_owned()
    };

    // tmux's own tables: no key is bound without a prefix, so a window
    // takes none from the programs, and one asked about is the program's.
    assert_eq!(key_options(&c).await.root, Vec::<String>::new());
    let r = table_key(&c, pane, "C-p", "root", false)
        .await
        .expect("C-p");
    assert_eq!(r.unbound, Some(true));

    // The person binds some: they are listed the next time it is read.
    s.tmux(&["bind-key", "-n", "C-p", "switch-client", "-T", "panes"]);
    s.tmux(&["bind-key", "-n", "M-n", "new-window", "-d", "-n", "made"]);
    s.tmux(&[
        "bind-key",
        "-T",
        "panes",
        "n",
        "new-window",
        "-d",
        "\\;",
        "switch-client",
        "-T",
        "panes",
    ]);
    s.tmux(&[
        "bind-key",
        "-T",
        "panes",
        "Escape",
        "switch-client",
        "-T",
        "root",
    ]);
    s.tmux(&["bind-key", "-r", "F5", "new-window", "-d"]);
    let mut root = key_options(&c).await.root;
    root.sort();
    assert_eq!(root, ["C-p", "M-n"]);

    // A key bound without a prefix runs its binding.
    let r = table_key(&c, pane, "M-n", "root", false)
        .await
        .expect("M-n");
    assert_eq!((r.unbound, r.table.as_deref()), (None, None));
    assert!(s.windows().contains(&"main:made".to_owned()));
    // A key that enters a mode names the mode; its keys run and it
    // holds; its exit key, or a key it does not bind, ends it.
    let r = table_key(&c, pane, "C-p", "root", false)
        .await
        .expect("C-p");
    assert_eq!(r.table.as_deref(), Some("panes"));
    let before = s.windows().len();
    for n in 1..3 {
        let r = table_key(&c, pane, "n", "panes", false).await.expect("n");
        assert_eq!(r.table.as_deref(), Some("panes"));
        assert_eq!(s.windows().len(), before + n);
    }
    let r = table_key(&c, pane, "Escape", "panes", false)
        .await
        .expect("Escape");
    assert_eq!(r.table, None);
    let r = table_key(&c, pane, "z", "panes", false).await.expect("z");
    assert_eq!((r.table, r.unbound), (None, None));

    // A repeating binding says for how long its table holds; in that
    // time the key alone runs again, and another key ends it.
    let before = s.windows().len();
    let r = prefix_key(&c, pane, "F5").await.expect("prefix F5");
    assert_eq!(
        (r.table.as_deref(), r.repeat_ms),
        (Some("prefix"), Some(500))
    );
    let r = table_key(&c, pane, "F5", "prefix", true).await.expect("F5");
    assert_eq!(
        (r.table.as_deref(), r.repeat_ms),
        (Some("prefix"), Some(500))
    );
    assert_eq!(s.windows().len(), before + 2);
    let r = table_key(&c, pane, "c", "prefix", true).await.expect("c");
    assert_eq!((r.unbound, r.table), (Some(true), None));
    assert_eq!(s.windows().len(), before + 2);

    // None of it was sent to the program, and the key tables are as the
    // person made them.
    assert_eq!(screen(), "");
    // One table name, never a command line.
    assert!(
        table_key(&c, pane, "n", "panes ; kill-server", false)
            .await
            .is_err()
    );
    assert!(table_key(&c, pane, "n", "", false).await.is_err());
}

#[tokio::test]
async fn paste_buffers_are_listed_for_a_chooser() {
    let s = Setup::new("bufs");
    s.tmux(&["set-buffer", "older"]);
    s.tmux(&["set-buffer", "newer text"]);
    let c = s.client().await;
    let list = match c
        .call(Request::ClipboardListTmuxBuffers(
            api::TmuxBufferListParams::default(),
        ))
        .await
        .expect("list")
    {
        Response::ClipboardListTmuxBuffers(l) => l,
        other => panic!("unexpected {other:?}"),
    };
    let got: Vec<(&str, u64)> = list
        .buffers
        .iter()
        .map(|b| (b.sample.as_str(), b.size))
        .collect();
    assert_eq!(got, vec![("newer text", 10), ("older", 5)]);
    assert!(list.buffers.iter().all(|b| !b.name.is_empty()));
}

/// The topology as the daemon has it now, once `ready` holds for it.
async fn topology_when(
    c: &Client,
    what: &str,
    ready: impl Fn(&api::Topology) -> bool,
) -> api::Topology {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let Response::TmuxWatch(u) = c
            .call(Request::TmuxWatch(api::TopologyParams::default()))
            .await
            .expect("watch")
        else {
            panic!("watch")
        };
        let t = u.topology.expect("topology");
        if ready(&t) {
            return t;
        }
        assert!(Instant::now() < deadline, "never saw {what}: {t:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn select_pane(c: &Client, pane: u32) {
    c.call(Request::ActionsSubmit(api::SubmitAction {
        action: Some(api::Action {
            kind: Some(api::action::Kind::SelectPane(api::SelectPane { pane })),
        }),
        ..api::SubmitAction::default()
    }))
    .await
    .expect("select-pane");
}

#[tokio::test]
async fn the_pane_beside_is_selected_by_side_with_no_wrapping_and_ends_a_zoom() {
    use replica::beside::{Side, beside, unzoomed};
    let s = Setup::new("beside");
    // Four panes: two columns, each split in two.
    s.tmux(&["split-window", "-h", "-t", "main:"]);
    s.tmux(&["split-window", "-v", "-t", "main:.0"]);
    s.tmux(&["split-window", "-v", "-t", "main:.2"]);
    let c = s.client().await;
    let t = topology_when(&c, "four panes", |t| t.panes.len() == 4).await;
    let at = |left: bool, top: bool| {
        t.panes
            .iter()
            .find(|p| (p.left == 0) == left && (p.top == 0) == top)
            .expect("a pane in each corner")
            .clone()
    };
    let (tl, tr, bl, br) = (
        at(true, true),
        at(false, true),
        at(true, false),
        at(false, false),
    );
    let go = |from: &api::Pane, side| beside(from, side, &t.panes, &[]);
    for (from, side, want) in [
        (&tl, Side::Right, Some(tr.id)),
        (&tl, Side::Down, Some(bl.id)),
        (&br, Side::Left, Some(bl.id)),
        (&br, Side::Up, Some(tr.id)),
        // The window's edge: tmux's own select-pane -L would wrap around
        // to the far side; here nothing is beside.
        (&tl, Side::Left, None),
        (&tl, Side::Up, None),
        (&br, Side::Right, None),
        (&br, Side::Down, None),
    ] {
        assert_eq!(go(from, side), want, "{side:?} of %{}", from.id);
    }

    // The desktop's move: the pane beside, selected by the typed action.
    let active = |t: &api::Topology| t.windows[0].active_pane;
    select_pane(&c, tl.id).await;
    topology_when(&c, "the top left pane active", |t| active(t) == Some(tl.id)).await;
    select_pane(&c, go(&tl, Side::Right).expect("beside")).await;
    topology_when(&c, "the top right pane active", |t| {
        active(t) == Some(tr.id)
    })
    .await;

    // Zoomed, tmux reports the pane as the whole window and the others
    // where they were: its place in the layout is the one they leave, so
    // the pane beside it is the same one. Selecting that ends the zoom.
    let place = |p: &api::Pane| (p.left, p.top, p.width, p.height);
    for pane in [&tl, &bl, &br, &tr] {
        s.tmux(&["resize-pane", "-Z", "-t", &format!("%{}", pane.id)]);
        let zoomed = topology_when(&c, "the zoom", |t| {
            t.windows[0].zoomed && active(t) == Some(pane.id)
        })
        .await;
        let reported = zoomed
            .panes
            .iter()
            .find(|p| p.id == pane.id)
            .expect("the zoomed pane");
        let from = unzoomed(reported, &zoomed.windows[0], &zoomed.panes);
        assert_eq!(place(&from), place(pane), "%{} zoomed", pane.id);
        if pane.id == tr.id {
            assert_eq!(beside(&from, Side::Down, &zoomed.panes, &[]), Some(br.id));
            assert_eq!(beside(&from, Side::Right, &zoomed.panes, &[]), None);
        } else {
            s.tmux(&["resize-pane", "-Z", "-t", &format!("%{}", pane.id)]);
            topology_when(&c, "the zoom over", |t| !t.windows[0].zoomed).await;
        }
    }
    select_pane(&c, br.id).await;
    topology_when(&c, "the pane below active and the zoom over", |t| {
        !t.windows[0].zoomed && active(t) == Some(br.id)
    })
    .await;

    // The everyday keys of the server's prefix table come through the
    // daemon, for the hint after the prefix.
    let keys = |o: &api::KeyOptions, action: &str| -> Vec<String> {
        o.everyday
            .iter()
            .filter(|k| k.action == action)
            .map(|k| k.key.clone())
            .collect()
    };
    let o = key_options(&c).await;
    assert_eq!(keys(&o, "zoom"), ["z"]);
    assert_eq!(keys(&o, "pane-left"), ["Left"]);
    s.tmux(&["unbind-key", "z"]);
    s.tmux(&["bind-key", "h", "select-pane", "-L"]);
    let o = key_options(&c).await;
    assert_eq!(keys(&o, "zoom"), [""; 0]);
    assert_eq!(keys(&o, "pane-left"), ["h", "Left"]);

    // So do the keys whose binding only selects a window: a desktop that
    // numbers the windows of several sessions along one strip answers
    // those from the strip. A digit bound to anything else is tmux's.
    let window = |o: &api::KeyOptions, key: &str| -> Option<String> {
        o.windows
            .iter()
            .find(|w| w.key == key)
            .map(|w| w.to.clone())
    };
    assert_eq!(o.windows.len(), 12, "{:?}", o.windows);
    assert_eq!(window(&o, "0").as_deref(), Some("0"));
    assert_eq!(window(&o, "9").as_deref(), Some("9"));
    assert_eq!(window(&o, "n").as_deref(), Some("next"));
    assert_eq!(window(&o, "p").as_deref(), Some("previous"));
    s.tmux(&["bind-key", "1", "display-message", "one"]);
    s.tmux(&["bind-key", "F5", "select-window", "-t", ":3"]);
    let o = key_options(&c).await;
    assert_eq!(window(&o, "1"), None);
    assert_eq!(window(&o, "F5").as_deref(), Some("3"));
}
