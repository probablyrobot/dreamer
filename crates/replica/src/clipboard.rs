//! tmux's paste buffers for a desktop: a thread follows
//! `clipboard.tmux_buffer` events and reads each new buffer's text for the
//! window to put on the system clipboard, and takes the window's own copies
//! to tmux as its newest buffer. The event never carries the text; it is
//! read here, on request, over the desktop's own connection.
//!
//! Whether either direction is used is the window's decision
//! (`clipboard.tmux` in the settings); this only carries the text.
//!
//! The same connection reads tmux's key options (the prefix and the copy
//! mode keys) and types keys after the prefix for the window's key layer,
//! so none of that waits on, or blocks, the window. Each of those asks
//! names the tmux server it is for: the local daemon's, or a host's, which
//! the local daemon reaches (`hosts.call`).

use std::path::PathBuf;
use std::time::Duration;

use api::{Request, Response};
use client::Pushed;

use crate::Via;

/// What the window asks of the thread.
#[derive(Debug)]
enum Ask {
    /// Make this text tmux's newest buffer.
    Write(Via, String),
    /// Read a buffer (the newest when unnamed) and answer.
    Read(
        Via,
        Option<String>,
        tokio::sync::oneshot::Sender<Option<String>>,
    ),
    /// List the buffers, newest first.
    List(Via, tokio::sync::oneshot::Sender<Vec<api::TmuxBufferInfo>>),
    /// Read tmux's key options.
    Keys(Via, tokio::sync::oneshot::Sender<Option<api::KeyOptions>>),
    /// Type the prefix and a key on a pane.
    PrefixKey {
        via: Via,
        pane: u32,
        key: String,
        answer: Option<String>,
        /// The key table the key is looked up in, and whether it follows
        /// a repeating binding; `None` types the prefix first.
        table: Option<(String, bool)>,
        reply: tokio::sync::oneshot::Sender<Result<api::PrefixKeyResult, String>>,
    },
}

#[derive(Debug)]
pub struct TmuxBuffers {
    asks: tokio::sync::mpsc::UnboundedSender<Ask>,
    /// The text of each buffer tmux reports as changed (not Dreamer's own).
    pub copied: async_channel::Receiver<String>,
}

impl TmuxBuffers {
    pub fn start(socket: PathBuf) -> std::io::Result<TmuxBuffers> {
        let (copied_tx, copied) = async_channel::bounded(8);
        let (asks, asks_rx) = tokio::sync::mpsc::unbounded_channel();
        std::thread::Builder::new()
            .name("dreamer-tmux-buffers".into())
            .spawn(move || {
                let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    return;
                };
                rt.block_on(run(socket, copied_tx, asks_rx));
            })?;
        Ok(TmuxBuffers { asks, copied })
    }

    /// Make `text` the newest paste buffer of the tmux reached `via`
    /// (empty text is ignored).
    pub fn write(&self, via: &Via, text: String) {
        if !text.is_empty() {
            let _ = self.asks.send(Ask::Write(via.clone(), text));
        }
    }

    /// That tmux's newest paste buffer, if there is one.
    pub async fn newest(&self, via: &Via) -> Option<String> {
        self.named(via, None).await
    }

    /// A paste buffer's text: `name`, or the newest.
    pub async fn named(&self, via: &Via, name: Option<String>) -> Option<String> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.asks.send(Ask::Read(via.clone(), name, tx)).ok()?;
        rx.await.ok().flatten()
    }

    /// That tmux's paste buffers, newest first, without their text.
    pub async fn list(&self, via: &Via) -> Vec<api::TmuxBufferInfo> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        if self.asks.send(Ask::List(via.clone(), tx)).is_err() {
            return Vec::new();
        }
        rx.await.unwrap_or_default()
    }

    /// That tmux's prefix, prefix2, mode-keys, and mode-style; `None`
    /// when it cannot be asked (a host that is not connected, or whose
    /// daemon has no such method).
    pub async fn key_options(&self, via: &Via) -> Option<api::KeyOptions> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.asks.send(Ask::Keys(via.clone(), tx)).ok()?;
        rx.await.ok().flatten()
    }

    /// Type tmux's prefix and then `key` (a tmux key name) on `pane` of
    /// the tmux reached `via`, so tmux's own binding for it runs there. A
    /// binding that asks a question first returns the question instead;
    /// `answer` answers it.
    pub async fn prefix_key(
        &self,
        via: &Via,
        pane: u32,
        key: String,
        answer: Option<String>,
    ) -> Result<api::PrefixKeyResult, String> {
        self.typed_key(via, pane, key, None, answer).await
    }

    /// Type `key` on `pane` as [`Self::prefix_key`] does, looked up in
    /// the key table `table` names in place of the prefix table: `root`
    /// for a key bound without a prefix, or the table the last answer
    /// named (`PrefixKeyResult::table`), with whether the key follows a
    /// repeating binding within its time. `None` types the prefix first.
    pub async fn typed_key(
        &self,
        via: &Via,
        pane: u32,
        key: String,
        table: Option<(String, bool)>,
        answer: Option<String>,
    ) -> Result<api::PrefixKeyResult, String> {
        let (reply, rx) = tokio::sync::oneshot::channel();
        self.asks
            .send(Ask::PrefixKey {
                via: via.clone(),
                pane,
                key,
                answer,
                table,
                reply,
            })
            .map_err(|_| "the daemon connection is gone".to_owned())?;
        rx.await
            .unwrap_or_else(|_| Err("the daemon connection is gone".into()))
    }
}

async fn run(
    socket: PathBuf,
    copied: async_channel::Sender<String>,
    mut asks: tokio::sync::mpsc::UnboundedReceiver<Ask>,
) {
    let mut backoff = Duration::from_millis(200);
    loop {
        match follow(&socket, &copied, &mut asks).await {
            Ok(()) => return,
            Err(()) => {
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(Duration::from_secs(2));
            }
        }
    }
}

/// Follow until the connection fails (`Err`) or the window goes (`Ok`).
async fn follow(
    socket: &std::path::Path,
    copied: &async_channel::Sender<String>,
    asks: &mut tokio::sync::mpsc::UnboundedReceiver<Ask>,
) -> Result<(), ()> {
    let mut c = client::Client::connect(socket, "gui-clipboard")
        .await
        .map_err(|_| ())?;
    let mut pushed = c.pushed().ok_or(())?;
    c.call(Request::EventsSubscribe(api::EventSubscribe {
        kinds: vec!["clipboard.tmux_buffer".into()],
        ..api::EventSubscribe::default()
    }))
    .await
    .map_err(|_| ())?;
    loop {
        tokio::select! {
            p = pushed.recv() => match p {
                Some(Pushed::Event { topic, payload, .. }) => {
                    let Ok(api::Notification::EventsBatch(b)) =
                        api::Notification::decode(&topic, &payload)
                    else {
                        continue;
                    };
                    // Only the newest change matters to a clipboard.
                    if let Some(name) = b.events.iter().rev().find_map(|e| e.subject.clone())
                        && let Some(text) = read(&c, &Via::Local, Some(name)).await
                    {
                        let _ = copied.try_send(text);
                    }
                }
                Some(_) => {}
                None => return Err(()),
            },
            a = asks.recv() => match a {
                Some(Ask::Write(via, text)) => {
                    let _ = via
                        .call(
                            &c,
                            Request::ClipboardWriteTmuxBuffer(api::TmuxBufferWrite {
                                endpoint: None,
                                text,
                            }),
                        )
                        .await;
                }
                Some(Ask::Read(via, name, reply)) => {
                    let _ = reply.send(read(&c, &via, name).await);
                }
                Some(Ask::List(via, reply)) => {
                    let list = match via
                        .call(
                            &c,
                            Request::ClipboardListTmuxBuffers(api::TmuxBufferListParams::default()),
                        )
                        .await
                    {
                        Ok(Response::ClipboardListTmuxBuffers(l)) => l.buffers,
                        _ => Vec::new(),
                    };
                    let _ = reply.send(list);
                }
                Some(Ask::Keys(via, reply)) => {
                    let keys = match via
                        .call(&c, Request::TmuxKeyOptions(api::KeyOptionsParams::default()))
                        .await
                    {
                        Ok(Response::TmuxKeyOptions(o)) => Some(o),
                        _ => None,
                    };
                    let _ = reply.send(keys);
                }
                Some(Ask::PrefixKey {
                    via,
                    pane,
                    key,
                    answer,
                    table,
                    reply,
                }) => {
                    let repeating = table.as_ref().map(|(_, repeating)| *repeating);
                    let r = match via
                        .call(
                            &c,
                            Request::TmuxPrefixKey(api::PrefixKey {
                                endpoint: None,
                                pane,
                                key,
                                answer,
                                table: table.map(|(table, _)| table),
                                repeating: repeating.filter(|r| *r),
                            }),
                        )
                        .await
                    {
                        Ok(Response::TmuxPrefixKey(r)) => Ok(r),
                        Ok(_) => Err("unexpected answer".into()),
                        Err(e) => Err(e.to_string()),
                    };
                    let _ = reply.send(r);
                }
                None => return Ok(()),
            },
        }
    }
}

async fn read(c: &client::Client, via: &Via, name: Option<String>) -> Option<String> {
    match via
        .call(
            c,
            Request::ClipboardReadTmuxBuffer(api::TmuxBufferRead {
                endpoint: None,
                name,
            }),
        )
        .await
    {
        Ok(Response::ClipboardReadTmuxBuffer(b)) if b.found => Some(b.text),
        _ => None,
    }
}
