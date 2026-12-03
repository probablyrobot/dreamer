//! The environment for a view: whether the configuration directory is
//! versioned, what changed since the last save, the saves, and what waits
//! for approval. A thread follows `env.changed` and asks the daemon
//! again; the view is woken once per change and sends what the user
//! chose (save, restore, approve) through the same connection. git runs
//! in the daemon: nothing here touches a file.
//!
//! The local daemon only.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use api::{Request, Response};
use client::Pushed;

/// What the view shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shown {
    /// `None` until the daemon has answered.
    pub status: Option<api::EnvStatus>,
    pub held: Vec<api::EnvHeldItem>,
    /// Newest first.
    pub saves: Vec<api::EnvSaveInfo>,
    /// What restoring a save would change, for the save last asked about.
    pub preview: Option<(String, Result<Vec<api::EnvChange>, String>)>,
    /// How the last thing the user chose went: `Ok` with what happened,
    /// `Err` with why it did not.
    pub outcome: Option<Result<String, String>>,
}

#[derive(Debug)]
enum Cmd {
    Refresh,
    Forget,
    Init,
    Save(String),
    Preview(String),
    Restore(String),
    /// By name; empty for everything held.
    Approve(Vec<String>),
}

#[derive(Debug)]
pub struct EnvFeed {
    shown: Arc<Mutex<Shown>>,
    commands: tokio::sync::mpsc::UnboundedSender<Cmd>,
    /// One signal means "something shown changed".
    pub wake: async_channel::Receiver<()>,
}

impl EnvFeed {
    pub fn start(socket: PathBuf) -> std::io::Result<EnvFeed> {
        let shown = Arc::new(Mutex::new(Shown::default()));
        let (wake_tx, wake) = async_channel::bounded(1);
        let (commands, rx) = tokio::sync::mpsc::unbounded_channel();
        let s = shown.clone();
        std::thread::Builder::new()
            .name("dreamer-env".into())
            .spawn(move || {
                let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    return;
                };
                rt.block_on(run(socket, s, wake_tx, rx));
            })?;
        Ok(EnvFeed {
            shown,
            commands,
            wake,
        })
    }

    pub fn shown(&self) -> Shown {
        self.shown.lock().map(|s| s.clone()).unwrap_or_default()
    }

    fn send(&self, c: Cmd) {
        let _ = self.commands.send(c);
    }

    /// Ask the daemon again (a save made elsewhere changes no file).
    pub fn refresh(&self) {
        self.send(Cmd::Refresh);
    }

    /// Drop the last outcome and preview: a new choice starts.
    pub fn forget(&self) {
        self.send(Cmd::Forget);
    }

    pub fn init(&self) {
        self.send(Cmd::Init);
    }

    pub fn save(&self, message: &str) {
        self.send(Cmd::Save(message.to_owned()));
    }

    /// Work out what restoring `revision` would change; `shown().preview`
    /// has it once the daemon answers.
    pub fn preview(&self, revision: &str) {
        self.send(Cmd::Preview(revision.to_owned()));
    }

    pub fn restore(&self, revision: &str) {
        self.send(Cmd::Restore(revision.to_owned()));
    }

    /// Approve these, or with none everything that is held.
    pub fn approve(&self, names: Vec<String>) {
        self.send(Cmd::Approve(names));
    }
}

type Commands = tokio::sync::mpsc::UnboundedReceiver<Cmd>;

struct Out<'a> {
    shown: &'a Mutex<Shown>,
    wake: &'a async_channel::Sender<()>,
}

impl Out<'_> {
    fn change(&self, f: impl FnOnce(&mut Shown)) {
        let changed = self.shown.lock().is_ok_and(|mut s| {
            let before = s.clone();
            f(&mut s);
            *s != before
        });
        if changed {
            let _ = self.wake.try_send(());
        }
    }
}

async fn run(
    socket: PathBuf,
    shown: Arc<Mutex<Shown>>,
    wake: async_channel::Sender<()>,
    mut commands: Commands,
) {
    let out = Out {
        shown: &shown,
        wake: &wake,
    };
    let mut backoff = Duration::from_millis(200);
    loop {
        match follow(&socket, &out, &mut commands).await {
            Ok(()) => return,
            Err(connected) => {
                // A daemon we lost: what it said may no longer hold.
                out.change(|s| *s = Shown::default());
                if connected {
                    backoff = Duration::from_millis(200);
                }
            }
        }
        tokio::time::sleep(backoff).await;
        if commands.is_closed() {
            return;
        }
        backoff = (backoff * 2).min(Duration::from_secs(2));
    }
}

/// `Err` with the daemon's reason for a refusal, `Err(None)` when the
/// connection failed.
async fn call(c: &client::Client, r: Request) -> Result<Response, Option<String>> {
    match c.call(r).await {
        Ok(r) => Ok(r),
        Err(client::ClientError::Rpc(e)) => Err(Some(e.message)),
        Err(_) => Err(None),
    }
}

/// Ask for everything again.
async fn refresh(c: &client::Client, out: &Out<'_>) -> Result<(), bool> {
    let status = match call(c, Request::EnvStatus(api::Empty {})).await {
        Ok(Response::EnvStatus(s)) => s,
        // A daemon without these methods, or no configuration directory:
        // there is no environment to show.
        Ok(_) | Err(Some(_)) => {
            out.change(|s| {
                s.status = None;
                s.held.clear();
                s.saves.clear();
            });
            return Ok(());
        }
        Err(None) => return Err(true),
    };
    let held = if status.held > 0 {
        match call(c, Request::EnvHeld(api::Empty {})).await {
            Ok(Response::EnvHeld(h)) => h.items,
            Ok(_) | Err(Some(_)) => Vec::new(),
            Err(None) => return Err(true),
        }
    } else {
        Vec::new()
    };
    let saves = if status.initialized {
        match call(c, Request::EnvLog(api::EnvLogQuery { limit: 50 })).await {
            Ok(Response::EnvLog(l)) => l.saves,
            Ok(_) | Err(Some(_)) => Vec::new(),
            Err(None) => return Err(true),
        }
    } else {
        Vec::new()
    };
    out.change(|s| {
        s.status = Some(status);
        s.held = held;
        s.saves = saves;
    });
    Ok(())
}

fn count(n: usize, one: &str, many: &str) -> String {
    match n {
        1 => format!("1 {one}"),
        n => format!("{n} {many}"),
    }
}

/// Do what the user chose and say how it went.
async fn act(c: &client::Client, out: &Out<'_>, cmd: Cmd) -> Result<(), bool> {
    let said: Result<String, String> = match cmd {
        Cmd::Refresh => return refresh(c, out).await,
        Cmd::Forget => {
            out.change(|s| {
                s.outcome = None;
                s.preview = None;
            });
            return Ok(());
        }
        Cmd::Preview(revision) => {
            let answer = match call(
                c,
                Request::EnvRestore(api::EnvRestore {
                    revision: revision.clone(),
                    dry_run: true,
                }),
            )
            .await
            {
                Ok(Response::EnvRestore(r)) => Ok(r.changes),
                Ok(_) => Err("the daemon gave another answer".to_owned()),
                Err(Some(why)) => Err(why),
                Err(None) => return Err(true),
            };
            out.change(|s| s.preview = Some((revision, answer)));
            return Ok(());
        }
        Cmd::Init => match call(c, Request::EnvInit(api::Empty {})).await {
            Ok(_) => Ok("The environment is versioned from here".to_owned()),
            Err(Some(why)) => Err(why),
            Err(None) => return Err(true),
        },
        Cmd::Save(message) => match call(
            c,
            Request::EnvSave(api::EnvSaveRequest {
                message: Some(message),
            }),
        )
        .await
        {
            Ok(Response::EnvSave(s)) => Ok(match s.save {
                Some(save) => format!("Saved {} {}", save.short, save.message),
                None => "Nothing changed since the last save".to_owned(),
            }),
            Ok(_) => Err("the daemon gave another answer".to_owned()),
            Err(Some(why)) => Err(why),
            Err(None) => return Err(true),
        },
        Cmd::Restore(revision) => match call(
            c,
            Request::EnvRestore(api::EnvRestore {
                revision,
                dry_run: false,
            }),
        )
        .await
        {
            Ok(Response::EnvRestore(r)) => {
                let mut said = format!(
                    "Restored {}: {}",
                    r.revision.get(..7).unwrap_or(&r.revision),
                    count(r.changes.len(), "file changed", "files changed")
                );
                if !r.held.is_empty() {
                    said.push_str(&format!(
                        "; {} for approval",
                        count(r.held.len(), "thing waits", "things wait")
                    ));
                }
                Ok(said)
            }
            Ok(_) => Err("the daemon gave another answer".to_owned()),
            Err(Some(why)) => Err(why),
            Err(None) => return Err(true),
        },
        Cmd::Approve(names) => match call(
            c,
            Request::EnvApprove(api::EnvApprove {
                all: names.is_empty(),
                names,
            }),
        )
        .await
        {
            Ok(Response::EnvApprove(h)) => Ok(format!(
                "Approved {}",
                h.items
                    .iter()
                    .map(|i| format!("{} {}", i.kind, i.name))
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
            Ok(_) => Err("the daemon gave another answer".to_owned()),
            Err(Some(why)) => Err(why),
            Err(None) => return Err(true),
        },
    };
    out.change(|s| s.outcome = Some(said));
    refresh(c, out).await
}

/// Follow until the connection fails (`Err`, with whether it ever
/// connected) or the view goes (`Ok`).
async fn follow(
    socket: &std::path::Path,
    out: &Out<'_>,
    commands: &mut Commands,
) -> Result<(), bool> {
    let mut c = client::Client::connect(socket, "gui-env")
        .await
        .map_err(|_| false)?;
    let mut pushed = c.pushed().ok_or(false)?;
    c.call(Request::EventsSubscribe(api::EventSubscribe {
        kinds: vec!["env.changed".into()],
        ..api::EventSubscribe::default()
    }))
    .await
    .map_err(|_| false)?;
    // Subscribed first, then asked: a change in between is asked again.
    refresh(&c, out).await?;
    loop {
        tokio::select! {
            p = pushed.recv() => match p {
                Some(Pushed::Event { .. }) => refresh(&c, out).await?,
                Some(Pushed::Bulk { .. }) => {}
                Some(Pushed::Closed { .. }) | None => return Err(true),
            },
            cmd = commands.recv() => {
                let Some(cmd) = cmd else {
                    return Ok(());
                };
                act(&c, out, cmd).await?;
            }
        }
    }
}
