//! The router: one task, each control client's events in order, a small
//! state machine per mirrored pane. A pane's events are taken from one
//! client only, its source (see the crate docs).

use std::collections::{BTreeSet, HashMap, HashSet};

use domain::{ConnectionEpoch, PaneGeneration, PaneKey, TmuxPaneId, TmuxServerRef, WindowLayout};
use tmux_backend::bootstrap::{
    pane_output_command, parse_captures, phase1_batch, phase1_found, phase2_batch, resume_command,
};
use tmux_backend::layout::parse_layout;
use tmux_backend::{Batch, CommandError, ConnEvent, Connection, TmuxCommand, affects_structure};
use tmux_protocol::{Notification, PaneId};
use tokio::sync::{mpsc, watch};

use crate::worker::{Record, WorkerHandle, WorkerMsg};
use crate::{Control, MirrorState, SessionClients, worker_of};

/// Memory of output held for a pane whose worker lane is full (see
/// [`held_cost`]), before the pane is declared overrun and re-attached.
/// Absorbs bursts without a re-capture.
const BACKLOG_BYTES: usize = 8 << 20;

/// [`BACKLOG_BYTES`], or `DREAMER_TEST_BACKLOG` for tests: a pane goes
/// stale only when it holds this much again within
/// [`CATCH_UP_INTERVAL`] of an attach, and on a loaded machine a flood is
/// too slow to hold 8 MiB in a second.
fn backlog_limit() -> usize {
    static LIMIT: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *LIMIT.get_or_init(|| {
        std::env::var("DREAMER_TEST_BACKLOG")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(BACKLOG_BYTES)
    })
}

/// Attaches in progress at once; more wait their turn. Each attach is a
/// few command batches on the shared control connection, whose queue is
/// bounded: hundreds of new panes at once would overflow it.
const MAX_ATTACHES: usize = 16;

/// How often held output is offered to its worker again when no more of
/// that pane's output arrives (which offers it at once).
const BACKLOG_TICK: std::time::Duration = std::time::Duration::from_millis(5);
/// A pane that outruns its mirror again within this long of its last
/// attach is left paused (stale) instead of being captured again, and a
/// stale pane is caught up at most this often (ADR 0014). A capture runs
/// in tmux without yielding, so every other pane on the connection waits
/// for it; captures in a row would stall them over and over.
const CATCH_UP_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);

/// Connection events handled in one turn of the router before the output
/// they carried goes to the workers. Records are handed over in batches so
/// a worker wakes once per batch, not once per record.
const EVENT_BATCH: usize = 256;

/// The most records, and about the most bytes, one batch holds. A worker
/// applies a batch before it looks at its urgent lane again, so a batch is
/// kept small enough not to delay an attach or a read on another pane; 32
/// records per wake still removes nearly all of the per-record handoff.
const BATCH_RECORDS: usize = 32;
const BATCH_BYTES: usize = 64 << 10;
/// The most bytes of output joined into one record. Kept near the size
/// of tmux's own largest notification (about 2 KiB): queues that are
/// bounded by a count of records (a tap's, a subscriber's, a worker's
/// lane) then hold about what they held before, and a reader that stops
/// is still told so after about as much output. Larger records measured
/// no faster.
const JOIN_BYTES: usize = 4 << 10;

/// How long the router handles output in a row before it lets other tasks
/// on its runtime thread run. Far below what a person notices in an echo,
/// and long enough that stepping aside costs nothing measurable.
const GIVE_WAY: std::time::Duration = std::time::Duration::from_micros(500);

/// Subscription that reports pane process changes (respawns) as
/// `%subscription-changed`; tmux checks it about once a second.
const PID_SUBSCRIPTION: &str = "dreamer-pid";

/// Events from the per-session clients waiting for the router.
const STREAM_CAPACITY: usize = 4096;

fn pid_subscription() -> TmuxCommand {
    TmuxCommand::new("refresh-client")
        .opt_format("-B", format!("{PID_SUBSCRIPTION}:%*:#{{pane_pid}}"))
}

/// One session's control client.
enum Client {
    /// Attaching; its events are read but no pane takes them yet.
    Starting {
        serial: u64,
    },
    Up {
        serial: u64,
        conn: Connection,
    },
}

impl Client {
    fn serial(&self) -> u64 {
        match self {
            Client::Starting { serial } | Client::Up { serial, .. } => *serial,
        }
    }
}

/// An event from a session's client: the session, the client's serial
/// (a client made again for the same session gets a new one), the event.
type Tagged = (u32, u64, ConnEvent);

enum Flow {
    /// Waiting for `%pause`; output before it is already in the capture.
    Pausing {
        generation: PaneGeneration,
    },
    /// Paused and captured (or capturing); everything after `%pause` is the
    /// continuation, kept in order.
    Buffering {
        generation: PaneGeneration,
        records: Vec<Record>,
        continued: bool,
        captured: Option<
            Box<(
                tmux_backend::bootstrap::PaneState,
                tmux_backend::bootstrap::Captures,
            )>,
        >,
    },
    Live {
        generation: PaneGeneration,
    },
    Failed {
        generation: PaneGeneration,
        reason: String,
    },
    /// The Cold tier: no mirror and no journal; the pane's output is
    /// dropped here, before any VT work. (tmux's per-pane `off` is not
    /// used: with no other client it stops reading the pane, which would
    /// stall the program.)
    Cold {
        generation: PaneGeneration,
    },
    /// Waiting for a turn to attach (see `MAX_ATTACHES`); its output is in
    /// the coming capture.
    Queued {
        generation: PaneGeneration,
    },
    /// Outran its mirror again soon after an attach: paused for its client,
    /// so its output stays off the connection, while tmux keeps running it.
    /// The mirror keeps its last content until the pane is caught up, at
    /// `due` or as soon as something asks for its content (ADR 0014).
    Stale {
        generation: PaneGeneration,
        due: tokio::time::Instant,
    },
}

impl Flow {
    fn generation(&self) -> PaneGeneration {
        match self {
            Flow::Pausing { generation }
            | Flow::Buffering { generation, .. }
            | Flow::Live { generation }
            | Flow::Failed { generation, .. }
            | Flow::Cold { generation }
            | Flow::Queued { generation }
            | Flow::Stale { generation, .. } => *generation,
        }
    }
}

/// A pane's held output, in order. Each record keeps its decode time
/// while diagnostics are on.
type Held = std::collections::VecDeque<(Record, Option<std::time::Instant>)>;

/// One pane's output from the current turn, not yet handed to its worker.
struct Staged {
    generation: PaneGeneration,
    attach: u32,
    records: Vec<(Record, Option<std::time::Instant>)>,
    bytes: usize,
}

/// A map keyed by pane. Pane ids are small numbers tmux counts up, and
/// the router looks several of these maps up for every piece of output:
/// the id is spread by a multiplication instead of the default hash, which
/// is made to resist chosen keys and costs far more.
type PaneMap<V> = HashMap<TmuxPaneId, V, std::hash::BuildHasherDefault<IdHasher>>;

#[derive(Default)]
struct IdHasher(u64);

impl std::hash::Hasher for IdHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 = (self.0 ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
        }
    }

    fn write_u32(&mut self, n: u32) {
        // Fibonacci hashing; the high bits, which the table uses, change
        // with every id.
        self.0 = (self.0 ^ u64::from(n)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
}

pub(crate) struct Router {
    conn: Connection,
    events: mpsc::Receiver<ConnEvent>,
    control: mpsc::Receiver<Control>,
    to_self: mpsc::Sender<Control>,
    workers: Vec<WorkerHandle>,
    tmux: Option<TmuxServerRef>,
    /// Each pane's current attach; output is tagged with it so a worker can
    /// drop output queued before a re-attach.
    attaches: PaneMap<u32>,
    /// Output waiting for room in a full worker lane, in order, with the
    /// memory it holds: the router itself never waits on one pane.
    backlog: PaneMap<(Held, usize)>,
    /// Output decoded in this turn, per pane, with the generation and
    /// attach it follows and the memory it holds; handed to the workers as
    /// one batch per pane at the end of the turn.
    staged: PaneMap<Staged>,
    epoch: ConnectionEpoch,
    changes: watch::Sender<u64>,
    flows: PaneMap<Flow>,
    sizes: PaneMap<(u16, u16)>,
    /// The Cold panes, shared with the host so a request can tell at once
    /// whether a pane needs waking.
    cold: crate::ColdSet,
    /// Panes that are stale (see [`Flow::Stale`]), for the host to catch
    /// up before it reads one.
    stale: crate::ColdSet,
    /// When each pane last became live after a re-attach or catch-up, to
    /// tell a pane that keeps outrunning its mirror.
    live_since: PaneMap<tokio::time::Instant>,
    /// Panes being attached again because they outran their mirror.
    reattaching: std::collections::HashSet<TmuxPaneId>,
    /// Attaches of a pane that had a mirror and failed in a row: each waits
    /// longer before the next try.
    refused: PaneMap<u32>,
    /// Tests: a pane and how many of its attaches after the first fail.
    fail_reattach: Option<(TmuxPaneId, u32)>,
    /// Panes attaching now, and those waiting for a turn, in order.
    attaching: std::collections::HashSet<TmuxPaneId>,
    queued: std::collections::VecDeque<(TmuxPaneId, PaneGeneration)>,
    /// When to hand freed memory back to the system: shortly after the
    /// last pane went Cold, once for a whole batch of demotions.
    release_at: Option<tokio::time::Instant>,
    /// tmux's paste-buffer changes, for the host's followers.
    buffers: Option<watch::Sender<(u64, String)>>,
    /// Diagnostics only: when the read the current notifications came
    /// from returned, and when it was decoded.
    read_at: Option<(std::time::Instant, std::time::Instant)>,
    /// Diagnostics only: when input was last sent to each pane, until its
    /// next output is read.
    inputs: PaneMap<std::time::Instant>,
    /// The session the main connection (`conn`, `events`) is attached to.
    primary: u32,
    /// How to attach a client to each other session; `None`: only the
    /// main connection's session streams.
    sessions: Option<SessionClients>,
    /// The control clients by session, the main connection's included.
    clients: HashMap<u32, Client>,
    next_serial: u64,
    /// The other clients' events, each client's in order.
    streams: mpsc::Receiver<Tagged>,
    streams_tx: mpsc::Sender<Tagged>,
    /// The sessions holding each pane's window (from the last sync).
    homes: PaneMap<BTreeSet<u32>>,
    /// The session whose client each pane's current attach reads: the only
    /// client its output, pauses and sizes are taken from.
    sources: PaneMap<u32>,
    /// Panes each client was told to send no output for.
    muted: HashMap<u32, HashSet<TmuxPaneId>>,
    /// Panes waiting for their session's client to attach.
    waiting: HashSet<TmuxPaneId>,
}

/// How long after the last demotion freed memory is released.
const RELEASE_AFTER: std::time::Duration = std::time::Duration::from_millis(500);

pub(crate) async fn spawn(router: Router) {
    tokio::spawn(router.run());
}

fn pid(p: TmuxPaneId) -> PaneId {
    PaneId(p.0)
}

impl Router {
    pub(crate) fn new(
        conn: Connection,
        events: mpsc::Receiver<ConnEvent>,
        control: mpsc::Receiver<Control>,
        to_self: mpsc::Sender<Control>,
        workers: Vec<WorkerHandle>,
        epoch: ConnectionEpoch,
        changes: watch::Sender<u64>,
    ) -> Router {
        let (streams_tx, streams) = mpsc::channel(STREAM_CAPACITY);
        let mut clients = HashMap::new();
        clients.insert(
            0,
            Client::Up {
                serial: 0,
                conn: conn.clone(),
            },
        );
        Router {
            conn,
            events,
            control,
            to_self,
            workers,
            tmux: None,
            attaches: PaneMap::default(),
            backlog: PaneMap::default(),
            staged: PaneMap::default(),
            epoch,
            changes,
            flows: PaneMap::default(),
            sizes: PaneMap::default(),
            cold: crate::ColdSet::default(),
            stale: crate::ColdSet::default(),
            live_since: PaneMap::default(),
            reattaching: std::collections::HashSet::new(),
            refused: PaneMap::default(),
            fail_reattach: std::env::var("DREAMER_TEST_FAIL_REATTACH")
                .ok()
                .and_then(|v| {
                    let (pane, n) = v.split_once(':')?;
                    Some((TmuxPaneId(pane.parse().ok()?), n.parse().ok()?))
                }),
            attaching: std::collections::HashSet::new(),
            queued: std::collections::VecDeque::new(),
            release_at: None,
            buffers: None,
            read_at: None,
            inputs: PaneMap::default(),
            primary: 0,
            sessions: None,
            clients,
            next_serial: 0,
            streams,
            streams_tx,
            homes: PaneMap::default(),
            sources: PaneMap::default(),
            muted: HashMap::new(),
            waiting: HashSet::new(),
        }
    }

    /// Keep a control client per tmux session (see [`SessionClients`]).
    pub(crate) fn with_sessions(mut self, sessions: Option<SessionClients>) -> Router {
        if let Some(s) = &sessions {
            let main = self.clients.remove(&self.primary);
            self.primary = s.primary;
            if let Some(main) = main {
                self.clients.insert(s.primary, main);
            }
        }
        self.sessions = sessions;
        self
    }

    /// Share the Cold panes with the host.
    pub(crate) fn with_cold(mut self, cold: crate::ColdSet) -> Router {
        self.cold = cold;
        self
    }

    pub(crate) fn with_stale(mut self, stale: crate::ColdSet) -> Router {
        self.stale = stale;
        self
    }

    /// Report paste-buffer changes on `tx`.
    pub(crate) fn with_buffers(mut self, tx: watch::Sender<(u64, String)>) -> Router {
        self.buffers = Some(tx);
        self
    }

    fn set_cold(&self, pane: TmuxPaneId, cold: bool) {
        if let Ok(mut c) = self.cold.lock() {
            if cold {
                c.insert(pane);
            } else {
                c.remove(&pane);
            }
        }
    }

    fn set_stale(&self, pane: TmuxPaneId, stale: bool) {
        if let Ok(mut c) = self.stale.lock() {
            if stale {
                c.insert(pane);
            } else {
                c.remove(&pane);
            }
        }
    }

    /// The pane's held output went over `BACKLOG_BYTES`: its mirror cannot
    /// keep up. The first time, capture it again at once. If it outran
    /// its mirror again within `CATCH_UP_INTERVAL` of the end of its last
    /// re-attach, it is flooding: leave it paused and catch it up later
    /// (ADR 0014).
    fn outran(&mut self, pane: TmuxPaneId, generation: PaneGeneration) {
        let now = tokio::time::Instant::now();
        let recent = self
            .live_since
            .get(&pane)
            .is_some_and(|t| now.duration_since(*t) < CATCH_UP_INTERVAL);
        if !recent {
            perf::count(perf::Counter::Reattaches, 1);
            self.start(pane, generation);
            self.reattaching.insert(pane);
            self.changed();
            return;
        }
        let Some(conn) = self
            .sources
            .get(&pane)
            .and_then(|s| self.conn_of(*s))
            .cloned()
        else {
            // Its client is gone: nothing to pause through; attach as usual.
            self.start(pane, generation);
            self.changed();
            return;
        };
        // tmux keeps running the pane and keeps its screen; it only stops
        // sending its output to this client.
        tokio::spawn(
            conn.submit(tmux_backend::Batch::new().push(
                TmuxCommand::new("refresh-client").opt("-A", format!("{}:pause", pid(pane))),
            )),
        );
        self.backlog.remove(&pane);
        self.staged.remove(&pane);
        let due = self
            .live_since
            .get(&pane)
            .map_or(now, |t| *t + CATCH_UP_INTERVAL);
        self.flows.insert(pane, Flow::Stale { generation, due });
        self.set_stale(pane, true);
        self.changed();
    }

    /// An attach failed. A pane that had a mirror keeps it and is tried
    /// again as a stale pane is, later each time: its subscribers are ended
    /// as reattached when an attach succeeds, where a failed flow would
    /// leave them with neither records nor an end. A pane with no mirror
    /// yet is failed, with the reason.
    fn attach_failed(&mut self, pane: TmuxPaneId, generation: PaneGeneration, reason: String) {
        if !self.reattaching.remove(&pane) {
            self.flows.insert(pane, Flow::Failed { generation, reason });
            return;
        }
        let tries = self.refused.entry(pane).or_default();
        *tries += 1;
        let wait = CATCH_UP_INTERVAL * (1 << (*tries).min(5));
        self.backlog.remove(&pane);
        self.staged.remove(&pane);
        let due = tokio::time::Instant::now() + wait;
        self.flows.insert(pane, Flow::Stale { generation, due });
        self.set_stale(pane, true);
        self.changed();
    }

    /// Catch up stale panes that are due.
    fn catch_up_due(&mut self) {
        let now = tokio::time::Instant::now();
        let due: Vec<(TmuxPaneId, PaneGeneration)> = self
            .flows
            .iter()
            .filter_map(|(p, f)| match f {
                Flow::Stale { generation, due } if *due <= now => Some((*p, *generation)),
                _ => None,
            })
            .collect();
        for (pane, generation) in due {
            self.catch_up(pane, generation);
        }
    }

    /// Attach a stale pane again (on/pause/capture/continue, as any
    /// attach): its mirror is rebuilt from tmux's current screen.
    fn catch_up(&mut self, pane: TmuxPaneId, generation: PaneGeneration) {
        self.set_stale(pane, false);
        // It is paused for its client, and tmux reports `%pause` only for a
        // pane that is not paused yet: resume it first, so the attach's own
        // pause is reported. Submitted in order on the same connection.
        if let Some(conn) = self.sources.get(&pane).and_then(|s| self.conn_of(*s)) {
            tokio::spawn(conn.submit(resume_command(pid(pane))));
        }
        perf::count(perf::Counter::Reattaches, 1);
        self.start(pane, generation);
        self.reattaching.insert(pane);
        self.changed();
    }

    /// The earliest time a stale pane is due for catching up.
    fn next_catch_up(&self) -> Option<tokio::time::Instant> {
        self.flows
            .values()
            .filter_map(|f| match f {
                Flow::Stale { due, .. } => Some(*due),
                _ => None,
            })
            .min()
    }

    fn worker(&self, pane: TmuxPaneId) -> &WorkerHandle {
        &self.workers[worker_of(pane, self.workers.len())]
    }

    fn changed(&self) {
        self.changes.send_modify(|n| *n += 1);
    }

    async fn run(mut self) {
        tokio::spawn(self.conn.submit(pid_subscription()));
        // One ticker for the whole run: a sleep made afresh on each turn
        // would never end while events arrive faster than the tick, and held
        // output would wait for a lull in every pane's output.
        let mut tick = tokio::time::interval(BACKLOG_TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut since_yield = std::time::Instant::now();
        loop {
            let held = !self.backlog.is_empty();
            let mut gave_output = false;
            tokio::select! {
                _ = tick.tick(), if held => self.drain(),
                () = tokio::time::sleep_until(self.next_catch_up().unwrap_or_else(tokio::time::Instant::now)),
                    if self.next_catch_up().is_some() =>
                {
                    self.catch_up_due();
                }
                () = tokio::time::sleep_until(self.release_at.unwrap_or_else(tokio::time::Instant::now)),
                    if self.release_at.is_some() =>
                {
                    self.release_at = None;
                    tokio::task::spawn_blocking(platform::release_free_memory);
                }
                c = self.control.recv() => match c {
                    Some(c) => self.on_control(c).await,
                    None => break,
                },
                Some((session, serial, e)) = self.streams.recv() => {
                    self.on_stream(session, serial, e).await
                }
                e = self.events.recv() => {
                    gave_output = true;
                    // Every event already waiting is handled in this turn,
                    // up to EVENT_BATCH, so the output they carry reaches
                    // each worker as one batch.
                    let mut next = e;
                    let mut handled = 0;
                    loop {
                        match next {
                            Some(ConnEvent::Notification(n)) => {
                                self.on_notification(self.primary, n).await;
                            }
                            Some(ConnEvent::LateOutcome { .. } | ConnEvent::Unrequested(_)) => {}
                            Some(ConnEvent::Read { read, decoded }) => {
                                self.read_at = Some((read, decoded));
                            }
                            // The connection is gone: stop, which stops the
                            // workers and ends every subscription as
                            // connection lost.
                            Some(ConnEvent::Closed { .. }) | None => {
                                self.staged.clear();
                                self.closed();
                                return;
                            }
                        }
                        handled += 1;
                        if handled == EVENT_BATCH {
                            break;
                        }
                        match self.events.try_recv() {
                            Ok(e) => next = Some(e),
                            Err(_) => break,
                        }
                    }
                }
            }
            self.flush_staged();
            // Under steady output this loop always has events waiting and
            // would keep its runtime thread for as long as the runtime
            // lets it, with the connection's reader doing the same on
            // another. Whatever else is due (a keystroke on its way to
            // tmux, a reply this loop just sent) then waits for both, so
            // this loop steps aside once it has run for GIVE_WAY.
            if gave_output && since_yield.elapsed() >= GIVE_WAY {
                tokio::task::yield_now().await;
                since_yield = std::time::Instant::now();
            }
        }
    }

    /// Hand this turn's staged output to the workers: one batch per pane.
    /// Output staged before the pane was re-attached or restarted is
    /// already part of the newer capture, and is dropped here as the
    /// backlog is dropped.
    fn flush_staged(&mut self) {
        if self.staged.is_empty() {
            return;
        }
        let panes: Vec<TmuxPaneId> = self.staged.keys().copied().collect();
        for pane in panes {
            self.flush_pane(pane);
        }
    }

    fn flush_pane(&mut self, pane: TmuxPaneId) {
        let Some(s) = self.staged.remove(&pane) else {
            return;
        };
        let current = matches!(self.flows.get(&pane), Some(Flow::Live { generation }) if *generation == s.generation)
            && self.attaches.get(&pane).copied().unwrap_or_default() == s.attach;
        if !current || s.records.is_empty() {
            return;
        }
        if !self.backlog.contains_key(&pane) {
            match self.worker(pane).try_reserve(s.records.len()) {
                Ok(slot) => {
                    slot.send(WorkerMsg::Apply {
                        pane,
                        generation: s.generation,
                        attach: s.attach,
                        records: s.records,
                    });
                    return;
                }
                Err(crate::worker::LaneError::Gone) => return,
                Err(crate::worker::LaneError::Full) => {}
            }
        }
        // No room: held, in order, behind anything already held (output is
        // staged only while nothing is held, so nothing held is newer).
        let (queue, bytes) = self.backlog.entry(pane).or_default();
        for (record, at) in s.records {
            *bytes += held_cost(&record);
            queue.push_back((record, at));
        }
        let held = *bytes;
        if held > backlog_limit() {
            self.outran(pane, s.generation);
        }
    }

    fn closed(&mut self) {
        if let Ok(mut stale) = self.stale.lock() {
            stale.clear();
        }
        for flow in self.flows.values_mut() {
            *flow = Flow::Failed {
                generation: flow.generation(),
                reason: "the tmux control connection ended".into(),
            };
        }
        // End every subscription now. A tmux server started again on the
        // same socket numbers its panes from zero, so nothing may stay
        // attached to this connection's mirrors under those ids.
        for w in &self.workers {
            let _ = w.urgent(WorkerMsg::Lost);
        }
        self.changed();
    }

    async fn on_control(&mut self, c: Control) {
        match c {
            Control::Sync {
                tmux,
                panes,
                placement,
                done,
            } => {
                self.tmux = Some(tmux);
                if let Some(placement) = placement
                    && self.sessions.is_some()
                {
                    self.homes = placement.homes.into_iter().collect();
                    self.update_clients(&placement.sessions);
                }
                let wanted: HashMap<TmuxPaneId, PaneGeneration> = panes.into_iter().collect();
                let stale: Vec<TmuxPaneId> = self
                    .flows
                    .iter()
                    .filter(|(p, f)| wanted.get(p) != Some(&f.generation()))
                    .map(|(p, _)| *p)
                    .collect();
                for p in stale {
                    self.stop(p).await;
                }
                for (p, g) in &wanted {
                    if !self.flows.contains_key(p) {
                        self.start(*p, *g);
                    }
                }
                // Pane ids are never reused on a server: forget gone ones.
                for m in self.muted.values_mut() {
                    m.retain(|p| wanted.contains_key(p));
                }
                self.homes.retain(|p, _| wanted.contains_key(p));
                self.rehome();
                let _ = done.send(());
            }
            Control::ClientUp {
                session,
                serial,
                conn,
            } => {
                if self.clients.get(&session).map(Client::serial) != Some(serial) {
                    // Dropped meanwhile: its session went.
                    return;
                }
                match conn {
                    Ok(conn) => {
                        self.clients.insert(session, Client::Up { serial, conn });
                        self.rehome();
                    }
                    Err(reason) => {
                        // Visible as Failed; the next sync tries again.
                        self.clients.remove(&session);
                        let stuck: Vec<TmuxPaneId> = self
                            .waiting
                            .iter()
                            .filter(|p| self.wanted(**p) == session)
                            .copied()
                            .collect();
                        for p in stuck {
                            self.waiting.remove(&p);
                            if let Some(flow) = self.flows.get_mut(&p) {
                                *flow = Flow::Failed {
                                    generation: flow.generation(),
                                    reason: reason.clone(),
                                };
                            }
                        }
                        // Their state changed; no re-read, which would only
                        // try the same attach again at once.
                    }
                }
            }
            Control::Phase1 {
                pane,
                generation,
                attach,
                result,
            } => {
                if self
                    .flows
                    .get(&pane)
                    .is_some_and(|f| f.generation() == generation)
                    && self.attaches.get(&pane) == Some(&attach)
                {
                    match result {
                        Ok(true) => {}
                        Ok(false) => {
                            self.flows.remove(&pane);
                            self.attached(pane);
                        }
                        Err(reason) => {
                            self.attach_failed(pane, generation, reason);
                            self.attached(pane);
                        }
                    }
                }
            }
            Control::Phase2 {
                pane,
                generation,
                attach,
                result,
            } => {
                // A result for an earlier attach (the pane moved to another
                // client meanwhile) belongs to nothing now.
                let fresh = self.attaches.get(&pane) == Some(&attach);
                let current = self
                    .flows
                    .get_mut(&pane)
                    .filter(|f| fresh && f.generation() == generation);
                match (current, result) {
                    (Some(Flow::Buffering { captured, .. }), Ok(c)) => *captured = Some(c),
                    (Some(_), Err(reason)) => {
                        self.attach_failed(pane, generation, reason);
                        self.attached(pane);
                    }
                    _ => {}
                }
                self.try_finish(pane).await;
            }
            Control::Cool { pane, reply } => {
                let r = match self.flows.get(&pane) {
                    Some(Flow::Cold { .. }) => Ok(()),
                    // A stale pane goes Cold as a live one does; tmux keeps
                    // running it either way.
                    Some(Flow::Live { generation } | Flow::Stale { generation, .. }) => {
                        let generation = *generation;
                        let (tx, rx) = tokio::sync::oneshot::channel();
                        match self
                            .worker(pane)
                            .urgent(WorkerMsg::Retire { pane, reply: tx })
                        {
                            Err(_) => Err("the mirror workers have stopped".to_owned()),
                            Ok(()) => match rx.await {
                                Ok(Ok(())) => {
                                    // Output still queued for the old mirror is
                                    // stale from here on.
                                    *self.attaches.entry(pane).or_default() += 1;
                                    self.backlog.remove(&pane);
                                    self.flows.insert(pane, Flow::Cold { generation });
                                    self.set_stale(pane, false);
                                    self.set_cold(pane, true);
                                    self.release_at =
                                        Some(tokio::time::Instant::now() + RELEASE_AFTER);
                                    self.changed();
                                    Ok(())
                                }
                                Ok(Err(why)) => Err(why),
                                Err(_) => Err("the mirror workers have stopped".to_owned()),
                            },
                        }
                    }
                    Some(_) => Err(format!("pane %{} is attaching; try again", pane.0)),
                    None => Err(format!("pane %{} is not mirrored", pane.0)),
                };
                let _ = reply.send(r);
            }
            Control::Warm { pane, reply } => {
                let woke = match self.flows.get(&pane) {
                    Some(Flow::Cold { generation }) => {
                        let generation = *generation;
                        self.set_cold(pane, false);
                        self.start(pane, generation);
                        self.changed();
                        true
                    }
                    // Something wants its content now: catch it up early.
                    Some(Flow::Stale { generation, .. }) => {
                        let generation = *generation;
                        self.catch_up(pane, generation);
                        true
                    }
                    _ => false,
                };
                let _ = reply.send(woke);
            }
            Control::Input { pane, at } => {
                if perf::on() {
                    self.inputs.insert(pane, at);
                }
            }
            Control::Client { sessions, reply } => {
                let found = if sessions.contains(&self.primary) {
                    Some((self.conn.clone(), true))
                } else {
                    sessions
                        .iter()
                        .find_map(|s| self.conn_of(*s).cloned())
                        .map(|c| (c, false))
                };
                let _ = reply.send(found);
            }
            Control::Queues { reply } => {
                let _ = reply.send(crate::RouterQueues {
                    events: self.events.len() + self.streams.len(),
                    backlog_panes: self.backlog.len(),
                    backlog_bytes: self.backlog.values().map(|(_, b)| *b).sum(),
                    attaching: self.attaching.len(),
                    attach_queue: self.queued.len(),
                });
            }
            Control::States { reply } => {
                let _ = reply.send(
                    self.flows
                        .iter()
                        .map(|(p, f)| {
                            let s = match f {
                                Flow::Pausing { .. } | Flow::Buffering { .. } => {
                                    MirrorState::Attaching
                                }
                                Flow::Live { .. } => MirrorState::Live,
                                Flow::Failed { reason, .. } => MirrorState::Failed(reason.clone()),
                                Flow::Cold { .. } => MirrorState::Cold,
                                Flow::Stale { .. } => MirrorState::Stale,
                                Flow::Queued { .. } => MirrorState::Attaching,
                            };
                            (*p, f.generation(), s)
                        })
                        .collect(),
                );
            }
        }
    }

    /// Attach a pane now, or queue it when `MAX_ATTACHES` are in progress.
    fn start(&mut self, pane: TmuxPaneId, generation: PaneGeneration) {
        // Whatever replaces a stale flow ends it.
        self.set_stale(pane, false);
        if !self.attaching.contains(&pane) && self.attaching.len() >= MAX_ATTACHES {
            self.backlog.remove(&pane);
            self.flows.insert(pane, Flow::Queued { generation });
            self.queued.push_back((pane, generation));
            return;
        }
        self.attaching.insert(pane);
        self.attach(pane, generation);
    }

    /// An attach ended (live, failed, gone, or stopped): give the next
    /// queued pane its turn.
    fn attached(&mut self, pane: TmuxPaneId) {
        self.attaching.remove(&pane);
        while self.attaching.len() < MAX_ATTACHES {
            let Some((p, g)) = self.queued.pop_front() else {
                break;
            };
            if matches!(self.flows.get(&p), Some(Flow::Queued { generation }) if *generation == g) {
                self.attaching.insert(p);
                self.attach(p, g);
            }
        }
    }

    fn attach(&mut self, pane: TmuxPaneId, generation: PaneGeneration) {
        let Some((source, conn)) = self.source_for(pane) else {
            // Its session's client is not attached yet.
            self.attaching.remove(&pane);
            self.backlog.remove(&pane);
            self.leave_source(pane);
            self.flows.insert(pane, Flow::Queued { generation });
            self.waiting.insert(pane);
            return;
        };
        let attach = {
            let a = self.attaches.entry(pane).or_default();
            *a += 1;
            *a
        };
        // Held output belongs to the old attach; the capture covers it.
        self.backlog.remove(&pane);
        if self.sources.get(&pane) != Some(&source) {
            self.leave_source(pane);
        }
        self.flows.insert(pane, Flow::Pausing { generation });
        self.sources.insert(pane, source);
        self.waiting.remove(&pane);
        // Submitted in order on the source: output on, then the pause.
        self.unmute(source, pane);
        let refuse = match &mut self.fail_reattach {
            Some((p, left)) if *p == pane && attach > 1 && *left > 0 => {
                *left -= 1;
                true
            }
            _ => false,
        };
        let phase1 = (!refuse).then(|| conn.submit(phase1_batch(pid(pane))));
        let back = self.to_self.clone();
        tokio::spawn(async move {
            let result = match phase1 {
                Some(phase1) => match phase1.await {
                    Ok(r) => Ok(phase1_found(pid(pane), &r)),
                    Err(e) => Err(format!("pausing for capture: {e}")),
                },
                None => Err("pausing for capture: refused for a test".into()),
            };
            let _ = back
                .send(Control::Phase1 {
                    pane,
                    generation,
                    attach,
                    result,
                })
                .await;
        });
    }

    /// The session whose client should carry a pane: the lowest session id
    /// holding its window, or the main connection's session.
    fn wanted(&self, pane: TmuxPaneId) -> u32 {
        self.homes
            .get(&pane)
            .and_then(|h| h.first().copied())
            .unwrap_or(self.primary)
    }

    fn conn_of(&self, session: u32) -> Option<&Connection> {
        match self.clients.get(&session) {
            Some(Client::Up { conn, .. }) => Some(conn),
            _ => None,
        }
    }

    /// The client a pane should be attached through, if it is up.
    fn source_for(&self, pane: TmuxPaneId) -> Option<(u32, Connection)> {
        let want = self.wanted(pane);
        self.conn_of(want).map(|c| (want, c.clone()))
    }

    fn is_source(&self, pane: TmuxPaneId, session: u32) -> bool {
        self.sources.get(&pane) == Some(&session)
    }

    /// Turn a pane's output back on for a client that had it off.
    fn unmute(&mut self, session: u32, pane: TmuxPaneId) {
        if self
            .muted
            .get_mut(&session)
            .is_some_and(|m| m.remove(&pane))
            && let Some(conn) = self.conn_of(session)
        {
            tokio::spawn(conn.submit(pane_output_command(pid(pane), true)));
        }
    }

    /// The pane stops reading its current source: never leave it paused
    /// there (a paused pane would not pause again, and so never report
    /// `%pause`, if the pane came back to that client).
    fn leave_source(&mut self, pane: TmuxPaneId) {
        if let Some(old) = self.sources.remove(&pane)
            && let Some(conn) = self.conn_of(old)
        {
            tokio::spawn(conn.submit(resume_command(pid(pane))));
        }
    }

    /// A pane whose client is gone waits for its next one; its mirror is
    /// attached again from a capture then.
    fn park(&mut self, pane: TmuxPaneId, generation: PaneGeneration) {
        self.set_stale(pane, false);
        *self.attaches.entry(pane).or_default() += 1;
        self.backlog.remove(&pane);
        self.leave_source(pane);
        self.flows.insert(pane, Flow::Queued { generation });
        self.waiting.insert(pane);
        if self.attaching.contains(&pane) {
            self.attached(pane);
        }
    }

    /// Keep or make a control client for exactly these sessions (the main
    /// connection's is never dropped here: it ends with its session).
    fn update_clients(&mut self, sessions: &BTreeSet<u32>) {
        let gone: Vec<u32> = self
            .clients
            .keys()
            .filter(|s| **s != self.primary && !sessions.contains(s))
            .copied()
            .collect();
        for s in gone {
            self.drop_client(s);
        }
        for s in sessions {
            if !self.clients.contains_key(s) {
                self.spawn_client(*s);
            }
        }
    }

    /// Forget a client (dropping the last handle ends its tmux client).
    /// Panes it carried lose their source; [`Router::rehome`] moves them.
    fn drop_client(&mut self, session: u32) {
        self.clients.remove(&session);
        self.muted.remove(&session);
        self.sources.retain(|_, s| *s != session);
    }

    fn spawn_client(&mut self, session: u32) {
        let Some(sc) = &self.sessions else { return };
        self.next_serial += 1;
        let serial = self.next_serial;
        self.clients.insert(session, Client::Starting { serial });
        let mut config = sc.connection.clone();
        config.session = format!("${session}");
        config.new_session_args = None;
        let tx = self.streams_tx.clone();
        let back = self.to_self.clone();
        tokio::spawn(async move {
            let conn = match Connection::spawn(config).await {
                Ok((conn, mut events)) => {
                    // Events must flow for responses to arrive.
                    tokio::spawn(async move {
                        while let Some(e) = events.recv().await {
                            let last = matches!(e, ConnEvent::Closed { .. });
                            if tx.send((session, serial, e)).await.is_err() || last {
                                return;
                            }
                        }
                        let _ = tx
                            .send((session, serial, ConnEvent::Closed { error: None }))
                            .await;
                    });
                    // As on the main connection: layouts with floating
                    // panes, and pane process changes for this session.
                    tokio::spawn(
                        conn.submit(TmuxCommand::new("refresh-client").opt("-f", "new-layouts")),
                    );
                    tokio::spawn(conn.submit(pid_subscription()));
                    Ok(conn)
                }
                Err(e) => Err(format!(
                    "cannot attach a control client to tmux session ${session}: {e}"
                )),
            };
            let _ = back
                .send(Control::ClientUp {
                    session,
                    serial,
                    conn,
                })
                .await;
        });
    }

    /// Give every mirrored pane the source it should have: a pane whose
    /// lowest session changed is attached again through that session's
    /// client (or waits for it), and every other client turns its output
    /// off. Each byte then arrives once, and tmux's flow control still
    /// works: tmux keeps reading a pane while any client that was never
    /// told about it is attached, so a busy pane would outrun its source
    /// unless every other client has it off.
    fn rehome(&mut self) {
        if self.sessions.is_none() {
            return;
        }
        let clients: Vec<u32> = self
            .clients
            .iter()
            .filter(|(_, c)| matches!(c, Client::Up { .. }))
            .map(|(s, _)| *s)
            .collect();
        let panes: Vec<(TmuxPaneId, PaneGeneration)> = self
            .flows
            .iter()
            .map(|(p, f)| (*p, f.generation()))
            .collect();
        let mut mute: HashMap<u32, Vec<TmuxPaneId>> = HashMap::new();
        for (p, g) in panes {
            let want = self.wanted(p);
            let up = self.conn_of(want).is_some();
            let moved = self.sources.get(&p) != Some(&want);
            match self.flows.get(&p) {
                // No mirror to rebuild, but the source must keep taking the
                // pane's output, or tmux could stop reading the pane.
                Some(Flow::Cold { .. }) => {
                    if moved && up {
                        self.leave_source(p);
                        self.unmute(want, p);
                        self.sources.insert(p, want);
                    }
                }
                Some(Flow::Queued { .. }) => {
                    if up && self.waiting.remove(&p) {
                        self.start(p, g);
                    }
                }
                Some(_) if moved => {
                    if up {
                        self.start(p, g);
                    } else {
                        self.park(p, g);
                    }
                }
                _ => {}
            }
            let Some(source) = self.sources.get(&p).copied() else {
                continue;
            };
            for s in &clients {
                if *s != source && self.muted.entry(*s).or_default().insert(p) {
                    mute.entry(*s).or_default().push(p);
                }
            }
        }
        for (s, panes) in mute {
            if let Some(conn) = self.conn_of(s) {
                let batch = panes.iter().fold(Batch::new(), |b, p| {
                    b.push(pane_output_command(pid(*p), false))
                });
                tokio::spawn(conn.submit(batch));
            }
        }
    }

    /// An event from a session's client.
    async fn on_stream(&mut self, session: u32, serial: u64, e: ConnEvent) {
        if self.clients.get(&session).map(Client::serial) != Some(serial) {
            return;
        }
        match e {
            ConnEvent::Notification(n) => self.on_notification(session, n).await,
            ConnEvent::Read { read, decoded } => self.read_at = Some((read, decoded)),
            ConnEvent::LateOutcome { .. } | ConnEvent::Unrequested(_) => {}
            // Its session was killed, or the client failed: its panes move
            // to another client, and the owner re-reads tmux.
            ConnEvent::Closed { .. } => {
                self.drop_client(session);
                self.rehome();
                self.changed();
            }
        }
    }

    async fn stop(&mut self, pane: TmuxPaneId) {
        self.refused.remove(&pane);
        match self.flows.remove(&pane) {
            Some(Flow::Live { .. }) | Some(Flow::Failed { .. }) => {
                let _ = self.worker(pane).urgent(WorkerMsg::Drop { pane });
            }
            Some(Flow::Pausing { .. } | Flow::Buffering { .. }) => {
                // Never leave a pane paused for its client.
                self.leave_source(pane);
            }
            Some(Flow::Cold { .. }) => self.set_cold(pane, false),
            Some(Flow::Stale { .. }) => {
                self.set_stale(pane, false);
                let _ = self.worker(pane).urgent(WorkerMsg::Drop { pane });
                // Never leave a pane paused for its client.
                self.leave_source(pane);
            }
            Some(Flow::Queued { .. }) => {}
            None => {}
        }
        self.sizes.remove(&pane);
        self.sources.remove(&pane);
        self.waiting.remove(&pane);
        self.attaches.remove(&pane);
        if self.attaching.contains(&pane) {
            self.attached(pane);
        }
        self.backlog.remove(&pane);
    }

    /// Offer held output to the workers again, oldest first per pane.
    fn drain(&mut self) {
        let panes: Vec<TmuxPaneId> = self.backlog.keys().copied().collect();
        for pane in panes {
            self.drain_pane(pane);
        }
    }

    /// Hand as much of one pane's held output to its worker as its lane
    /// has room for, oldest first.
    fn drain_pane(&mut self, pane: TmuxPaneId) {
        let Some(Flow::Live { generation }) = self.flows.get(&pane) else {
            self.backlog.remove(&pane);
            return;
        };
        let generation = *generation;
        let attach = self.attaches.get(&pane).copied().unwrap_or_default();
        let worker = &self.workers[worker_of(pane, self.workers.len())];
        let Some((queue, bytes)) = self.backlog.get_mut(&pane) else {
            return;
        };
        while !queue.is_empty() {
            // Oldest first, in batches, while the lane has room.
            let mut count = 0;
            let mut size = 0;
            for (record, _) in queue.iter() {
                if count == BATCH_RECORDS || size >= BATCH_BYTES {
                    break;
                }
                count += 1;
                size += held_cost(record);
            }
            match worker.try_reserve(count) {
                Ok(slot) => {
                    let records: Vec<_> = queue.drain(..count).collect();
                    *bytes -= size;
                    slot.send(WorkerMsg::Apply {
                        pane,
                        generation,
                        attach,
                        records,
                    });
                }
                Err(crate::worker::LaneError::Full) => break,
                Err(crate::worker::LaneError::Gone) => queue.clear(),
            }
        }
        if queue.is_empty() {
            self.backlog.remove(&pane);
        }
    }

    async fn try_finish(&mut self, pane: TmuxPaneId) {
        let ready = matches!(
            self.flows.get(&pane),
            Some(Flow::Buffering {
                continued: true,
                captured: Some(_),
                ..
            })
        );
        if !ready {
            return;
        }
        let Some(Flow::Buffering {
            generation,
            records,
            captured: Some(captured),
            ..
        }) = self.flows.remove(&pane)
        else {
            return;
        };
        let Some(tmux) = self.tmux.clone() else {
            return;
        };
        let (state, captures) = *captured;
        let size = state.size();
        let mut final_size = (size.cols, size.rows);
        for r in &records {
            if let Record::Resize { cols, rows } = r {
                final_size = (*cols, *rows);
            }
        }
        self.sizes.insert(pane, final_size);
        let msg = WorkerMsg::Init {
            pane: PaneKey { tmux, pane },
            epoch: self.epoch,
            generation,
            state: Box::new(state),
            captures: Box::new(captures),
            continuation: records,
            attach: self.attaches.get(&pane).copied().unwrap_or_default(),
        };
        // Ahead of output still queued from an earlier attach, which the
        // worker then drops as stale.
        let _ = self.worker(pane).urgent(msg);
        self.flows.insert(pane, Flow::Live { generation });
        if self.reattaching.remove(&pane) {
            self.live_since.insert(pane, tokio::time::Instant::now());
        }
        self.refused.remove(&pane);
        self.attached(pane);
    }

    async fn record(&mut self, pane: TmuxPaneId, record: Record) {
        // Diagnostics: when this record was decoded, for the owner to time
        // its route; nothing while they are off.
        let at = if perf::on() {
            self.read_at.map(|(_, decoded)| decoded)
        } else {
            self.read_at = None;
            if !self.inputs.is_empty() {
                self.inputs.clear();
            }
            None
        };
        match self.flows.get_mut(&pane) {
            Some(Flow::Buffering { records, .. }) => records.push(record),
            Some(Flow::Live { generation }) => {
                let generation = *generation;
                let attach = self.attaches.get(&pane).copied().unwrap_or_default();
                // Never wait on one pane: the router reads every pane's
                // output. Output the worker has no room for is held, in
                // order; held output beyond BACKLOG_BYTES means the pane
                // outran its mirror, so it is rebuilt from a fresh capture
                // (output from here to its %pause is part of that capture).
                if !self.backlog.contains_key(&pane) {
                    let cost = held_cost(&record);
                    let s = self.staged.entry(pane).or_insert_with(|| Staged {
                        generation,
                        attach,
                        records: Vec::new(),
                        bytes: 0,
                    });
                    if s.generation != generation || s.attach != attach {
                        // Staged before a re-attach: part of the capture.
                        *s = Staged {
                            generation,
                            attach,
                            records: Vec::new(),
                            bytes: 0,
                        };
                    }
                    s.bytes += join_or_push(&mut s.records, record, at, cost);
                    if s.records.len() >= BATCH_RECORDS || s.bytes >= BATCH_BYTES {
                        self.flush_pane(pane);
                    }
                    return;
                }
                let (queue, bytes) = self.backlog.entry(pane).or_default();
                *bytes += held_cost(&record);
                queue.push_back((record, at));
                // Behind what is held, in order; whatever the lane has room
                // for goes now, so a pane that was held once (a look took
                // its worker for a moment) catches up at its worker's pace
                // instead of waiting for the next tick.
                self.drain_pane(pane);
                let held = self.backlog.get(&pane).map_or(0, |(_, b)| *b);
                if held > backlog_limit() {
                    self.outran(pane, generation);
                }
            }
            Some(Flow::Cold { .. }) => {
                perf::count(perf::Counter::ColdDroppedBytes, record_size(&record) as u64);
            }
            // Stale: sent before the pause took effect; the catch-up's
            // capture covers it.
            // Pausing: already in the coming capture. Failed or unmirrored:
            // nothing to keep.
            _ => {}
        }
    }

    /// A notification from the client of session `from`. Pane output,
    /// pauses and sizes count only from the pane's source.
    async fn on_notification(&mut self, from: u32, n: Notification) {
        if affects_structure(&n) {
            self.changed();
        }
        match n {
            Notification::Output { pane, data }
            | Notification::ExtendedOutput { pane, data, .. } => {
                let p = TmuxPaneId(pane.0);
                if !self.is_source(p, from) {
                    return;
                }
                if !self.inputs.is_empty()
                    && let Some(sent) = self.inputs.remove(&p)
                    && let Some((read, _)) = self.read_at
                    && perf::on()
                {
                    perf::record(perf::Stage::Tmux, read.saturating_duration_since(sent));
                }
                self.record(p, Record::Bytes(data)).await;
            }
            Notification::Pause { pane } => {
                let p = TmuxPaneId(pane.0);
                if !self.is_source(p, from) {
                    return;
                }
                if let Some(Flow::Pausing { generation }) = self.flows.get(&p)
                    && let Some(conn) = self.conn_of(from).cloned()
                {
                    let generation = *generation;
                    let attach = self.attaches.get(&p).copied().unwrap_or_default();
                    self.flows.insert(
                        p,
                        Flow::Buffering {
                            generation,
                            records: Vec::new(),
                            continued: false,
                            captured: None,
                        },
                    );
                    let phase2 = conn.submit(phase2_batch(pane));
                    let back = self.to_self.clone();
                    tokio::spawn(async move {
                        let result = match phase2.await {
                            Ok(r) => parse_captures(&r).map(Box::new).map_err(|e| e.to_string()),
                            Err(e) => {
                                // Whatever ran, make sure the pane resumes.
                                let _ = conn.execute(resume_command(pane)).await;
                                Err(match e {
                                    CommandError::Failed { .. } => {
                                        format!(
                                            "capture failed: {}",
                                            tmux_backend::ops::failure_message(&e)
                                        )
                                    }
                                    other => format!("capture: {other}"),
                                })
                            }
                        };
                        let _ = back
                            .send(Control::Phase2 {
                                pane: p,
                                generation,
                                attach,
                                result,
                            })
                            .await;
                    });
                }
            }
            Notification::Continue { pane } => {
                let p = TmuxPaneId(pane.0);
                if !self.is_source(p, from) {
                    return;
                }
                if let Some(Flow::Buffering { continued, .. }) = self.flows.get_mut(&p) {
                    *continued = true;
                }
                self.try_finish(p).await;
            }
            Notification::LayoutChange { visible_layout, .. } => {
                if let WindowLayout::Tiled(node) = parse_layout(&visible_layout) {
                    for (p, rect) in node.panes() {
                        if !self.is_source(p, from) {
                            continue;
                        }
                        let size = (rect.cols, rect.rows);
                        let known = self.sizes.get(&p).copied();
                        let buffering = matches!(self.flows.get(&p), Some(Flow::Buffering { .. }));
                        if buffering || known.is_some_and(|k| k != size) {
                            self.sizes.insert(p, size);
                            self.record(
                                p,
                                Record::Resize {
                                    cols: size.0,
                                    rows: size.1,
                                },
                            )
                            .await;
                        }
                    }
                }
            }
            Notification::SubscriptionChanged { name, .. } if name == PID_SUBSCRIPTION => {
                self.changed()
            }
            // Server-wide: every client reports it; the main one is enough.
            Notification::PasteBufferChanged { name } if from == self.primary => {
                if let Some(tx) = &self.buffers {
                    tx.send_modify(|(n, last)| {
                        *n += 1;
                        *last = name;
                    });
                }
            }
            _ => {}
        }
    }
}

/// Memory a held record costs: its slot in the pane's queue plus the
/// allocation holding its bytes, as the journal counts it.
/// Stage `record` after `records`, a pane's output of this turn; returns
/// the memory it adds. tmux hands output over about a kilobyte at a time:
/// output that follows on from the pane's last staged output joins it, up
/// to `JOIN_BYTES`, so a burst is one record to parse, publish and journal
/// instead of dozens. The bytes and their order are the same; a resize
/// between two pieces of output keeps them apart.
fn join_or_push(
    records: &mut Vec<(Record, Option<std::time::Instant>)>,
    record: Record,
    at: Option<std::time::Instant>,
    cost: usize,
) -> usize {
    if let (Record::Bytes(more), Some((Record::Bytes(last), last_at))) =
        (&record, records.last_mut())
        && *last_at == at
        && last.len() + more.len() <= JOIN_BYTES
    {
        last.extend_from_slice(more);
        return more.len();
    }
    records.push((record, at));
    cost
}

fn held_cost(r: &Record) -> usize {
    std::mem::size_of::<(Record, Option<std::time::Instant>)>() + crate::journal::heap_size(r)
}

fn record_size(r: &Record) -> usize {
    match r {
        Record::Bytes(b) => b.len(),
        Record::Resize { .. } => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::{JOIN_BYTES, Record, join_or_push};

    /// A burst of output becomes few records holding the same bytes in the
    /// same order; a resize, and the size limit, keep records apart.
    #[test]
    fn output_in_a_row_joins_into_one_record_and_keeps_its_order() {
        let mut staged = Vec::new();
        let mut held = 0;
        for piece in [&b"one "[..], b"two ", b"three"] {
            held += join_or_push(&mut staged, Record::Bytes(piece.to_vec()), None, 100);
        }
        assert_eq!(staged.len(), 1);
        assert!(matches!(&staged[0].0, Record::Bytes(b) if b == b"one two three"));
        // The first cost what a record costs, the rest only their bytes.
        assert_eq!(held, 100 + 4 + 5);

        // Output after a resize is drawn at the new size: never joined to
        // what came before it.
        join_or_push(&mut staged, Record::Resize { cols: 80, rows: 24 }, None, 0);
        join_or_push(&mut staged, Record::Bytes(b"after".to_vec()), None, 100);
        join_or_push(&mut staged, Record::Bytes(b" it".to_vec()), None, 100);
        assert_eq!(staged.len(), 3);
        assert!(matches!(&staged[2].0, Record::Bytes(b) if b == b"after it"));

        // Records read at different times (diagnostics) stay apart, and no
        // record grows past the limit.
        let later = Some(std::time::Instant::now());
        join_or_push(&mut staged, Record::Bytes(b"x".to_vec()), later, 100);
        assert_eq!(staged.len(), 4);
        let mut big = Vec::new();
        let kib = vec![b'k'; 1024];
        for _ in 0..40 {
            join_or_push(&mut big, Record::Bytes(kib.clone()), None, 100);
        }
        assert_eq!(big.len(), 10, "40 KiB in records of at most 4");
        let all: Vec<u8> = big
            .iter()
            .flat_map(|(r, _)| match r {
                Record::Bytes(b) => b.clone(),
                Record::Resize { .. } => Vec::new(),
            })
            .collect();
        assert_eq!(all.len(), 40 * 1024);
        assert!(
            big.iter()
                .all(|(r, _)| matches!(r, Record::Bytes(b) if b.len() <= JOIN_BYTES))
        );
    }
}
