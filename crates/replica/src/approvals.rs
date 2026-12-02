//! What agents wait to have approved, for a view to ask the user about:
//! a thread follows `approvals.requested` and `approvals.answered` and
//! keeps the daemon's list of waiting approvals; the view is woken once
//! per change, and answers through the same connection.
//!
//! The local daemon only: a host's approvals are answered on that host.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use api::{ApprovalDecision, Request, Response};
use client::Pushed;

#[derive(Debug)]
pub struct ApprovalsFeed {
    waiting: Arc<Mutex<Vec<api::Approval>>>,
    answers: tokio::sync::mpsc::UnboundedSender<(String, ApprovalDecision)>,
    /// One signal means "the list changed".
    pub wake: async_channel::Receiver<()>,
}

impl ApprovalsFeed {
    pub fn start(socket: PathBuf) -> std::io::Result<ApprovalsFeed> {
        let waiting = Arc::new(Mutex::new(Vec::new()));
        let (wake_tx, wake) = async_channel::bounded(1);
        let (answers, answers_rx) = tokio::sync::mpsc::unbounded_channel();
        let w = waiting.clone();
        std::thread::Builder::new()
            .name("dreamer-approvals".into())
            .spawn(move || {
                let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    return;
                };
                rt.block_on(run(socket, w, wake_tx, answers_rx));
            })?;
        Ok(ApprovalsFeed {
            waiting,
            answers,
            wake,
        })
    }

    /// What waits now, oldest first.
    pub fn waiting(&self) -> Vec<api::Approval> {
        self.waiting.lock().map(|w| w.clone()).unwrap_or_default()
    }

    /// Answer one. It leaves the list at once; the daemon's answer (or its
    /// refusal, when it was answered elsewhere) follows as an event.
    pub fn answer(&self, id: &str, decision: ApprovalDecision) {
        if let Ok(mut w) = self.waiting.lock() {
            w.retain(|a| a.id != id);
        }
        let _ = self.answers.send((id.to_owned(), decision));
    }
}

type Answers = tokio::sync::mpsc::UnboundedReceiver<(String, ApprovalDecision)>;

async fn run(
    socket: PathBuf,
    waiting: Arc<Mutex<Vec<api::Approval>>>,
    wake: async_channel::Sender<()>,
    mut answers: Answers,
) {
    let mut backoff = Duration::from_millis(200);
    loop {
        match follow(&socket, &waiting, &wake, &mut answers).await {
            // The view dropped the feed.
            Ok(()) => return,
            Err(connected) => {
                // Approvals of a daemon we lost went with it.
                publish(&waiting, &wake, Vec::new());
                if connected {
                    backoff = Duration::from_millis(200);
                }
            }
        }
        tokio::time::sleep(backoff).await;
        if answers.is_closed() {
            return;
        }
        backoff = (backoff * 2).min(Duration::from_secs(2));
    }
}

fn publish(
    waiting: &Mutex<Vec<api::Approval>>,
    wake: &async_channel::Sender<()>,
    now: Vec<api::Approval>,
) {
    let changed = waiting.lock().is_ok_and(|mut w| {
        if *w == now {
            false
        } else {
            *w = now;
            true
        }
    });
    if changed {
        let _ = wake.try_send(());
    }
}

/// Follow until the connection fails (`Err`, with whether it ever
/// connected) or the view goes (`Ok`).
async fn follow(
    socket: &std::path::Path,
    waiting: &Mutex<Vec<api::Approval>>,
    wake: &async_channel::Sender<()>,
    answers: &mut Answers,
) -> Result<(), bool> {
    let mut c = client::Client::connect(socket, "gui-approvals")
        .await
        .map_err(|_| false)?;
    let mut pushed = c.pushed().ok_or(false)?;
    c.call(Request::EventsSubscribe(api::EventSubscribe {
        kinds: vec!["approvals.requested".into(), "approvals.answered".into()],
        ..api::EventSubscribe::default()
    }))
    .await
    .map_err(|_| false)?;
    // Subscribed first, then listed: a change in between is listed again.
    list(&c, waiting, wake).await?;
    loop {
        tokio::select! {
            p = pushed.recv() => match p {
                Some(Pushed::Event { .. }) => list(&c, waiting, wake).await?,
                Some(Pushed::Bulk { .. }) => {}
                Some(Pushed::Closed { .. }) | None => return Err(true),
            },
            a = answers.recv() => {
                let Some((id, decision)) = a else {
                    return Ok(());
                };
                match c
                    .call(Request::ApprovalsAnswer(api::ApprovalAnswer {
                        id,
                        decision: decision as i32,
                    }))
                    .await
                {
                    // Answered elsewhere, or timed out: the list says so.
                    Ok(_) | Err(client::ClientError::Rpc(_)) => {}
                    Err(_) => return Err(true),
                }
                list(&c, waiting, wake).await?;
            }
        }
    }
}

async fn list(
    c: &client::Client,
    waiting: &Mutex<Vec<api::Approval>>,
    wake: &async_channel::Sender<()>,
) -> Result<(), bool> {
    match c.call(Request::ApprovalsList(api::Empty {})).await {
        Ok(Response::ApprovalsList(l)) => {
            publish(waiting, wake, l.approvals);
            Ok(())
        }
        // A daemon without approvals: nothing ever waits.
        Ok(_) | Err(client::ClientError::Rpc(_)) => Ok(()),
        Err(_) => Err(true),
    }
}
