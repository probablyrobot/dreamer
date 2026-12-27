//! One client connection: handshake, a reader that runs requests
//! concurrently, a writer that owns the outbox (priority frames before bulk
//! chunks), and the terminal subscriptions pushed on this connection.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::time::Duration;

use api::{RpcError, code};
use prost::Message as _;
use tokio::io::AsyncWriteExt;
use tokio::net::UnixStream;
use tokio::net::unix::OwnedWriteHalf;
use tokio::sync::{Mutex, mpsc};
use tokio::task::JoinHandle;
use wire::io::{Reader, server_handshake};
use wire::{Kind, Limits, Outbox, WireError, welcome};

use crate::log;
use crate::service::{DaemonService, State};

/// Records a subscriber may have in flight before it counts as lagging.
const SUBSCRIBER_QUEUE: usize = 4096;
/// Frames waiting for the connection's writer.
const CONNECTION_QUEUE: usize = 256;
/// Forward data waiting for the writer, on the lane it takes last.
const FORWARD_LANE: usize = 8;
/// Limits of one pushed batch.
const BATCH_RECORDS: usize = 512;
const BATCH_BYTES: usize = 256 << 10;
/// At most one screen frame per subscription in this time.
pub const FRAME_INTERVAL: Duration = Duration::from_millis(8);

/// Queue sizes; `DREAMER_TEST_SMALL_QUEUES` shrinks them so tests reach
/// back-pressure the same way on every platform.
fn queues() -> (usize, usize) {
    if std::env::var_os("DREAMER_TEST_SMALL_QUEUES").is_some() {
        (16, 4)
    } else {
        (SUBSCRIBER_QUEUE, CONNECTION_QUEUE)
    }
}

/// `DREAMER_TEST_LOSE_FEEDS` names a file: while it exists, every pane
/// subscription is granted and then ended as "the daemon lost tmux"
/// before its checkpoint, so tests can make a view give up catching up
/// and see it follow again once the file is gone.
fn loses_feeds() -> bool {
    std::env::var_os("DREAMER_TEST_LOSE_FEEDS").is_some_and(|f| std::path::Path::new(&f).exists())
}

pub const TOPIC_RECORDS: &str = api::topic::TERMINAL_RECORDS;
pub const TOPIC_END: &str = api::topic::TERMINAL_END;
pub const TOPIC_CHECKPOINT: &str = api::topic::TERMINAL_CHECKPOINT;
pub const TOPIC_FRAME: &str = api::topic::TERMINAL_FRAME;
pub const TOPIC_FEED: &str = api::topic::TERMINAL_FEED;
pub const TOPIC_EFFECTS: &str = api::topic::TERMINAL_EFFECTS;
pub const TOPIC_TOPOLOGY: &str = api::topic::TMUX_TOPOLOGY;
pub const TOPIC_EVENTS: &str = api::topic::EVENTS_BATCH;
pub const TOPIC_MESSAGES: &str = api::topic::MESSAGES_DELIVER;
pub const TOPIC_TAPS: &str = api::topic::TAPS_DATA;
pub const TOPIC_SESSIONS: &str = api::topic::AGENT_SESSIONS_EVENTS;
pub const TOPIC_APP_INPUT: &str = api::topic::APPS_INPUT;

/// Connection ids, for the broker; unique within a daemon.
static CONNECTIONS: AtomicU64 = AtomicU64::new(0);

enum Out {
    Frame(Kind, Vec<u8>),
    Bulk(Vec<u8>),
    /// Bulk data whose sender is told once its last chunk is written.
    Acked(Vec<u8>, tokio::sync::oneshot::Sender<()>),
}

/// A subscription's last bulk message (a checkpoint or a screen frame)
/// until it is written.
type Pending = Option<tokio::sync::oneshot::Receiver<()>>;

/// What a client asks of a subscription's feed, handled by the
/// subscription's own task.
enum FeedCtl {
    /// `terminal.set_feed`, answered by the task so the reply falls
    /// exactly between the two feeds.
    Switch { request: u64, frames: bool },
    /// `terminal.hold_feed`: hold on the stream, or release.
    Hold(bool),
}

#[derive(Clone)]
struct Conn {
    out: mpsc::Sender<Out>,
    subs: Arc<Mutex<HashMap<u64, JoinHandle<()>>>>,
    /// Clients that asked to size windows through this connection: they
    /// give up ownership when it closes.
    sizers: Arc<Mutex<std::collections::HashSet<u64>>>,
    /// The `tmux.watch` task, once this connection asked for one.
    watch: Arc<Mutex<Option<JoinHandle<()>>>>,
    next_sub: Arc<AtomicU64>,
    /// Where `terminal.set_feed` reaches each terminal subscription.
    feeds: Arc<Mutex<HashMap<u64, mpsc::Sender<FeedCtl>>>>,
    /// The client agreed to the `terminal.frames` feature.
    frames: bool,
    /// The negotiated frame limit: a reply larger than this is refused
    /// with an error instead of being dropped.
    max_frame: u32,
    events: Arc<AtomicU64>,
    /// What this connection may do: the owner grant for the user's own
    /// clients, a narrow one after an app registers.
    grant: Arc<std::sync::Mutex<crate::grants::Grant>>,
    /// The connecting process, from the socket's peer credentials.
    peer_pid: Option<u32>,
    id: u64,
    /// Who this connection is when it is not the user: a registered app
    /// or a supervised extension.
    identity: Arc<std::sync::Mutex<Option<crate::messages::Identity>>>,
    /// The message rate limit.
    bucket: Arc<std::sync::Mutex<crate::messages::Bucket>>,
    /// Streams to this host's loopback ports, for a coordinator.
    streams: Arc<crate::forward::Streams>,
    /// For a coordinator: the connections of its own whose calls it
    /// forwards under their grants (`grants.call`), each with the id it
    /// has here, so the panes one of them creates stay its own.
    delegates: Arc<std::sync::Mutex<HashMap<u64, u64>>>,
}

impl Conn {
    /// This connection as a message sender and recipient.
    fn who(&self) -> crate::messages::Who {
        let owner = self.grant.lock().is_ok_and(|g| g.0.owner);
        match self.identity.lock().ok().and_then(|r| r.clone()) {
            Some(i) => crate::messages::Who {
                conn: self.id,
                instance: i.instance,
                app_id: i.app_id,
                pane: i.pane,
                owner,
            },
            None => crate::messages::Who {
                conn: self.id,
                instance: format!("owner:{}", self.id),
                app_id: None,
                pane: None,
                owner,
            },
        }
    }
}

impl Conn {
    async fn event(&self, topic: &str, payload: Vec<u8>) -> bool {
        let e = wire::Event {
            topic: topic.to_owned(),
            sequence: self.events.fetch_add(1, Ordering::Relaxed),
            payload,
        };
        self.out
            .send(Out::Frame(Kind::Event, e.encode_to_vec()))
            .await
            .is_ok()
    }
}

pub async fn connection(stream: UnixStream, state: Arc<State>) {
    let peer_pid = stream
        .peer_cred()
        .ok()
        .and_then(|c| c.pid())
        .and_then(|p| u32::try_from(p).ok());
    // The socket is owner-only: whoever connects is the user.
    connection_as(stream, state, peer_pid, crate::grants::Grant::owner(), None).await;
}

/// Run [`connection_as`] as its own task. A plain function, so a method
/// that starts a connection (a script loading) does not make the
/// connection's future part of its own type.
pub fn spawn_connection(
    stream: UnixStream,
    state: Arc<State>,
    peer_pid: Option<u32>,
    grant: crate::grants::Grant,
    identity: Option<crate::messages::Identity>,
) {
    tokio::spawn(connection_as(stream, state, peer_pid, grant, identity));
}

/// A connection whose peer process and starting grant the daemon already
/// knows: the JSON-RPC endpoint and supervised extensions reach the
/// service this way, over an in-process socket.
pub async fn connection_as(
    stream: UnixStream,
    state: Arc<State>,
    peer_pid: Option<u32>,
    grant: crate::grants::Grant,
    identity: Option<crate::messages::Identity>,
) {
    let (r, mut w) = stream.into_split();
    let me = &state.identity;
    let mut reader = Reader::new(r, me.limits);
    let accepted = tokio::time::timeout(
        Duration::from_secs(5),
        server_handshake(&mut reader, &mut w, me, |n| {
            welcome(
                me,
                n,
                &state.instance,
                state.epoch,
                &crate::host_name(),
                "default",
            )
        }),
    )
    .await;
    let (hello, negotiated) = match accepted {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => {
            log::warn(format!("refused a client: {e}"));
            return;
        }
        Err(_) => {
            log::warn("a client did not complete the handshake in time");
            return;
        }
    };
    state.clients.fetch_add(1, Ordering::Relaxed);
    let (out, out_rx) = mpsc::channel(queues().1);
    let (lane, lane_rx) = mpsc::channel(FORWARD_LANE);
    let writer = tokio::spawn(write_loop(w, out_rx, lane_rx, negotiated.limits));
    let conn = Conn {
        out,
        subs: Arc::default(),
        watch: Arc::default(),
        sizers: Arc::default(),
        next_sub: Arc::new(AtomicU64::new(1)),
        feeds: Arc::default(),
        frames: negotiated
            .features
            .iter()
            .any(|f| f == wire::feature::TERMINAL_FRAMES),
        max_frame: negotiated.limits.max_frame,
        grant: Arc::new(std::sync::Mutex::new(grant)),
        peer_pid,
        events: Arc::new(AtomicU64::new(1)),
        id: CONNECTIONS.fetch_add(1, Ordering::Relaxed) + 1,
        identity: Arc::new(std::sync::Mutex::new(identity)),
        bucket: Arc::default(),
        streams: Arc::new(crate::forward::Streams::new(lane, state.outbound.clone())),
        delegates: Arc::default(),
    };
    let service = DaemonService(state.clone());
    loop {
        let (kind, payload) = match reader.next_frame().await {
            Ok(f) => f,
            Err(WireError::Closed) => break,
            Err(e) => {
                log::warn(format!("{} client (pid {}): {e}", hello.role, hello.pid));
                break;
            }
        };
        match kind {
            Kind::Request => {
                let req = match wire::Request::decode(payload.as_slice()) {
                    Ok(r) => r,
                    Err(e) => {
                        log::warn(format!("undecodable request: {e}"));
                        break;
                    }
                };
                let (service, conn, state) = (service.clone(), conn.clone(), state.clone());
                tokio::spawn(async move {
                    // The grant decides first, before anything is acted on.
                    if let Some(refused) = refuse(&state, &conn, &req) {
                        let _ = conn
                            .out
                            .send(Out::Frame(Kind::Response, refused.encode_to_vec()))
                            .await;
                        return;
                    }
                    // Then the act level: acting on panes this connection
                    // did not create may wait here for the user's approval.
                    if let Err(e) = act_level(&state, &conn, &req).await {
                        let _ = conn
                            .out
                            .send(Out::Frame(
                                Kind::Response,
                                failure(req.id, e).encode_to_vec(),
                            ))
                            .await;
                        return;
                    }
                    if req.method.starts_with("forward.") {
                        let response = forward(&conn, &req).await;
                        let _ = conn
                            .out
                            .send(Out::Frame(Kind::Response, response.encode_to_vec()))
                            .await;
                        return;
                    }
                    if req.method.starts_with("agent.sessions.") {
                        // Sends its own response, and for a follow the stream.
                        agent_sessions(&state, &conn, req).await;
                        return;
                    }
                    if req.method == api::method::APPS_REGISTER {
                        let response = register(&state, &conn, &req).await;
                        let _ = conn
                            .out
                            .send(Out::Frame(Kind::Response, response.encode_to_vec()))
                            .await;
                        return;
                    }
                    if req.method == api::method::GRANTS_NARROW {
                        let response = match api::Grant::decode(req.payload.as_slice()) {
                            Err(e) => {
                                failure(req.id, RpcError::new(code::INVALID_PARAMS, e.to_string()))
                            }
                            Ok(wanted) => {
                                let mut g = match conn.grant.lock() {
                                    Ok(g) => g,
                                    Err(_) => return,
                                };
                                match crate::grants::within(&g.0, &wanted) {
                                    Ok(()) => {
                                        *g = crate::grants::Grant(wanted.clone());
                                        ok(req.id, wanted.encode_to_vec())
                                    }
                                    Err(why) => {
                                        failure(req.id, RpcError::new(code::FORBIDDEN, why))
                                    }
                                }
                            }
                        };
                        let _ = conn
                            .out
                            .send(Out::Frame(Kind::Response, response.encode_to_vec()))
                            .await;
                        return;
                    }
                    if req.method == api::method::APPS_CALL {
                        let response = app_call(&state, &service, &conn, &req).await;
                        let _ = conn
                            .out
                            .send(Out::Frame(
                                Kind::Response,
                                fit(response, conn.max_frame).encode_to_vec(),
                            ))
                            .await;
                        return;
                    }
                    if req.method == api::method::GRANTS_CALL {
                        let response = granted_call(&state, &service, &conn, &req).await;
                        let _ = conn
                            .out
                            .send(Out::Frame(
                                Kind::Response,
                                fit(response, conn.max_frame).encode_to_vec(),
                            ))
                            .await;
                        return;
                    }
                    if req.method == api::method::APPS_PUBLISH {
                        let response = match api::AppViewPublish::decode(req.payload.as_slice()) {
                            Err(e) => {
                                failure(req.id, RpcError::new(code::INVALID_PARAMS, e.to_string()))
                            }
                            Ok(p) => match state.apps.publish(conn.id, p.view) {
                                Ok(()) => ok(req.id, api::Empty {}.encode_to_vec()),
                                Err(e) => failure(req.id, e),
                            },
                        };
                        let _ = conn
                            .out
                            .send(Out::Frame(Kind::Response, response.encode_to_vec()))
                            .await;
                        return;
                    }
                    if req.method == api::method::APPS_PUBLISH_TREE {
                        let response = match api::AppTreePublish::decode(req.payload.as_slice()) {
                            Err(e) => {
                                failure(req.id, RpcError::new(code::INVALID_PARAMS, e.to_string()))
                            }
                            Ok(p) => match state.apps.publish_tree(conn.id, &p, &|pane| {
                                may_read_pane(&state, &conn, pane)
                            }) {
                                Ok(()) => ok(req.id, api::Empty {}.encode_to_vec()),
                                Err(e) => failure(req.id, e),
                            },
                        };
                        let _ = conn
                            .out
                            .send(Out::Frame(Kind::Response, response.encode_to_vec()))
                            .await;
                        return;
                    }
                    if req.method == api::method::GRANTS_CURRENT {
                        let g = conn.grant.lock().map(|g| g.0.clone()).unwrap_or_default();
                        let _ = conn
                            .out
                            .send(Out::Frame(
                                Kind::Response,
                                ok(req.id, g.encode_to_vec()).encode_to_vec(),
                            ))
                            .await;
                        return;
                    }
                    let shutdown = req.method == api::method::DAEMON_SHUTDOWN;
                    if req.method == api::method::TERMINAL_SUBSCRIBE {
                        // Sends its own response, then the stream.
                        subscribe(&service, &conn, req).await;
                        return;
                    }
                    if req.method == api::method::TERMINAL_SET_FEED {
                        // The subscription's task answers.
                        if let Some(r) = set_feed(&conn, &req).await {
                            let _ = conn
                                .out
                                .send(Out::Frame(Kind::Response, r.encode_to_vec()))
                                .await;
                        }
                        return;
                    }
                    if req.method == api::method::TERMINAL_HOLD_FEED {
                        let r = hold_feed(&conn, &req).await;
                        let _ = conn
                            .out
                            .send(Out::Frame(Kind::Response, r.encode_to_vec()))
                            .await;
                        return;
                    }
                    if req.method == api::method::HOSTS_SUBSCRIBE {
                        host_subscribe(&state, &conn, req).await;
                        return;
                    }
                    if req.method == api::method::MESSAGES_SUBSCRIBE {
                        messages_subscribe(&state, &conn, req).await;
                        return;
                    }
                    if let Some(response) = messages(&state, &conn, &req).await {
                        let _ = conn
                            .out
                            .send(Out::Frame(
                                Kind::Response,
                                fit(response, conn.max_frame).encode_to_vec(),
                            ))
                            .await;
                        return;
                    }
                    if req.method == api::method::EVENTS_SUBSCRIBE {
                        events_subscribe(&state, &conn, req).await;
                        return;
                    }
                    if req.method == api::method::TAPS_SUBSCRIBE {
                        taps_subscribe(&service, &conn, req).await;
                        return;
                    }
                    if req.method == api::method::HOSTS_WATCH {
                        host_watch(&state, &conn, req).await;
                        return;
                    }
                    let watch = req.method == api::method::TMUX_WATCH;
                    if req.method == api::method::TMUX_SIZE_WINDOW
                        && let Ok(p) = api::SizeWindow::decode(req.payload.as_slice())
                    {
                        conn.sizers.lock().await.insert(p.client);
                    }
                    let response = if req.method == api::method::TERMINAL_UNSUBSCRIBE
                        || req.method == api::method::EVENTS_UNSUBSCRIBE
                        || req.method == api::method::MESSAGES_UNSUBSCRIBE
                        || req.method == api::method::TAPS_UNSUBSCRIBE
                    {
                        unsubscribe(&conn, req).await
                    } else {
                        let grant = conn.grant.lock().ok().map(|g| g.clone());
                        match grant {
                            Some(grant) => answer_as(&service, conn.id, grant, req).await,
                            None => return,
                        }
                    };
                    let response = fit(response, conn.max_frame);
                    if watch && response.error_code.is_none() {
                        follow_topology(&state, &conn, &response).await;
                    }
                    let _ = conn
                        .out
                        .send(Out::Frame(Kind::Response, response.encode_to_vec()))
                        .await;
                    if shutdown && state.shutting_down.load(Ordering::SeqCst) {
                        // Let the writer flush the reply before stopping.
                        tokio::time::sleep(Duration::from_millis(50)).await;
                        state.shutdown.notify_one();
                    }
                });
            }
            Kind::Ping => {
                let _ = conn.out.send(Out::Frame(Kind::Pong, Vec::new())).await;
            }
            Kind::Goodbye => break,
            other => {
                log::warn(format!("unexpected {other:?} frame from a client"));
                break;
            }
        }
    }
    for (_, task) in conn.subs.lock().await.drain() {
        task.abort();
    }
    if let Some(task) = conn.watch.lock().await.take() {
        task.abort();
    }
    state.leases.drop_conn(conn.id);
    state.approvals.drop_conn(conn.id);
    // What a coordinator's connections held here ends with its link.
    let delegates: Vec<u64> = conn
        .delegates
        .lock()
        .map(|d| d.values().copied().collect())
        .unwrap_or_default();
    for id in delegates {
        state.leases.drop_conn(id);
        state.approvals.drop_conn(id);
    }
    state.hosts.forwards.drop_conn(conn.id);
    conn.streams.close_all();
    state.captures.drop_conn(conn.id);
    // An app host that left: its panes keep their last view, as stale.
    if state.apps.closed(conn.id)
        && let Some(ep) = state.endpoint.lock().await.as_ref()
    {
        crate::service::publish_topology(&state, ep);
    }
    let sizers: Vec<u64> = conn.sizers.lock().await.drain().collect();
    crate::service::release_sizing(&state, &sizers).await;
    drop(conn);
    drop(service);
    let _ = writer.await;
    state.clients.fetch_sub(1, Ordering::Relaxed);
}

/// Owns the socket's write half: priority frames first, bulk data in
/// chunks between them. Forward data (`lane`) is taken only when nothing
/// else waits, so it never delays terminal records or replies by more
/// than the one chunk being written.
async fn write_loop(
    mut w: OwnedWriteHalf,
    mut rx: mpsc::Receiver<Out>,
    mut lane: mpsc::Receiver<Vec<u8>>,
    limits: Limits,
) {
    let mut outbox = Outbox::new(limits);
    // Senders waiting for their bulk message (by its number) to be out.
    type Acks = std::collections::VecDeque<(u64, tokio::sync::oneshot::Sender<()>)>;
    let mut acks = Acks::new();
    let push = |outbox: &mut Outbox, acks: &mut Acks, msg: Out| match msg {
        Out::Frame(kind, payload) => outbox.push_priority(kind, &payload),
        Out::Bulk(data) => outbox.push_bulk(data),
        Out::Acked(data, ack) => {
            outbox.push_bulk(data)?;
            acks.push_back((outbox.bulk_queued(), ack));
            Ok(())
        }
    };
    let release = |outbox: &Outbox, acks: &mut Acks| {
        while acks.front().is_some_and(|(n, _)| *n <= outbox.bulk_done()) {
            if let Some((_, ack)) = acks.pop_front() {
                let _ = ack.send(());
            }
        }
    };
    let mut lane_open = true;
    loop {
        let msg = if outbox.is_empty() {
            tokio::select! {
                biased;
                m = rx.recv() => match m {
                    Some(m) => Some(m),
                    None => break,
                },
                b = lane.recv(), if lane_open => {
                    lane_open = b.is_some();
                    b.map(Out::Bulk)
                }
            }
        } else {
            rx.try_recv().ok()
        };
        if let Some(m) = msg
            && let Err(e) = push(&mut outbox, &mut acks, m)
        {
            log::warn(format!("dropping a client that does not read: {e}"));
            return;
        }
        if let Some(frame) = outbox.next_frame() {
            if w.write_all(&frame).await.is_err() {
                return;
            }
            release(&outbox, &mut acks);
        }
    }
    while let Some(frame) = outbox.next_frame() {
        if w.write_all(&frame).await.is_err() {
            return;
        }
        release(&outbox, &mut acks);
    }
    let _ = w.flush().await;
}

/// Answer `req` for connection `conn` holding `grant`: the service sees
/// who is calling, and for a caller other than the owner its grant.
async fn answer_as(
    service: &DaemonService,
    conn: u64,
    grant: crate::grants::Grant,
    req: wire::Request,
) -> wire::Response {
    let caller = crate::leases::Caller {
        conn,
        owner: grant.0.owner,
        level: grant.0.level,
    };
    crate::leases::CALLER
        .scope(
            caller,
            crate::grants::CALLER.scope(Arc::new(grant), answer(service, req)),
        )
        .await
}

pub async fn answer(service: &DaemonService, req: wire::Request) -> wire::Response {
    let request = match api::Request::decode(&req.method, &req.payload) {
        Ok(r) => r,
        Err(e) => return failure(req.id, e.into()),
    };
    match api::dispatch(service, request).await {
        Ok(response) => wire::Response {
            id: req.id,
            payload: response.encode(),
            error_code: None,
            error_message: String::new(),
        },
        Err(e) => failure(req.id, e),
    }
}

/// `forward.*`: streams to this host's loopback ports, for the
/// coordinator's connection. The owner grant only, whatever a narrow
/// grant lists.
async fn forward(conn: &Conn, req: &wire::Request) -> wire::Response {
    if !conn.grant.lock().is_ok_and(|g| g.0.owner) {
        return failure(
            req.id,
            RpcError::new(
                code::FORBIDDEN,
                format!(
                    "`{}` is the coordinator's: the owner grant only",
                    req.method
                ),
            ),
        );
    }
    let request = match api::Request::decode(&req.method, &req.payload) {
        Ok(r) => r,
        Err(e) => return failure(req.id, e.into()),
    };
    let s = &conn.streams;
    let result = match request {
        api::Request::ForwardOpen(p) => s.open(p).await.map(|r| r.encode_to_vec()),
        api::Request::ForwardWrite(p) => s.write(p).await.map(|r| r.encode_to_vec()),
        api::Request::ForwardAck(p) => s.ack(p).map(|r| r.encode_to_vec()),
        api::Request::ForwardClose(p) => s.close(p).map(|r| r.encode_to_vec()),
        _ => Err(RpcError::new(
            code::METHOD_NOT_FOUND,
            "no such forward method",
        )),
    };
    match result {
        Ok(payload) => ok(req.id, payload),
        Err(e) => failure(req.id, e),
    }
}

/// The connection's grant refuses this request: the error reply to send.
/// A request that does not decode is left to the method's own handling,
/// which reports it; it acts on nothing.
fn refuse(state: &State, conn: &Conn, req: &wire::Request) -> Option<wire::Response> {
    let grant = conn.grant.lock().ok()?.clone();
    if grant.0.owner {
        return None;
    }
    // The user starts apps and hands out grants. An agent at `own` or
    // `elsewhere` may too, for a grant within its own, and may watch and
    // capture the app panes it launched; an app's grant can never include
    // any of that, whatever it lists.
    // A view pane's program reads its own view and types into it, and
    // calls nothing else, whatever its grant lists.
    if let Some((instance, view)) = state.apps.holder_of(conn.id) {
        let own = match api::Request::decode(&req.method, &req.payload) {
            Ok(api::Request::AppsTree(q)) => q.instance == instance && q.view == view,
            Ok(api::Request::AppsInput(i)) => i.instance == instance && i.view == view,
            _ => false,
        };
        return (!own).then(|| {
            failure(
                req.id,
                RpcError::new(
                    code::FORBIDDEN,
                    format!(
                        "a view pane reads and types into its own view ({instance}/{view}) only"
                    ),
                ),
            )
        });
    }
    if [
        api::method::APPS_LAUNCH,
        api::method::APPS_TREE,
        api::method::APPS_CAPTURE,
    ]
    .contains(&req.method.as_str())
        && let Err(e) = agent_apps(state, conn, &grant, req)
    {
        return Some(failure(req.id, e));
    }
    // Pages run in the user's desktop: an agent acting at `own` or
    // `elsewhere` may open one or load another address in one (under the
    // approvals below), an app never.
    if [api::method::WEB_OPEN, api::method::WEB_NAVIGATE].contains(&req.method.as_str())
        && grant.0.level < api::ActLevel::Own as i32
    {
        return Some(failure(
            req.id,
            RpcError::new(
                code::FORBIDDEN,
                format!(
                    "only the user's own clients and agents acting at own or elsewhere may call {}",
                    req.method
                ),
            ),
        ));
    }
    // A registered app host publishes its own view whatever its grant
    // lists; the registry refuses any other connection.
    if req.method == api::method::APPS_PUBLISH || req.method == api::method::APPS_PUBLISH_TREE {
        return None;
    }
    // Likewise for starting and stopping extensions and scripts, which
    // hands out their grants.
    // Approvals are the user's to answer: an agent never approves itself.
    if [
        api::method::SCRIPTS_LOAD,
        api::method::SCRIPTS_RELOAD,
        api::method::SCRIPTS_STOP,
        api::method::SCRIPTS_SOURCE,
        // Only the user approves what arrived with the environment.
        api::method::ENV_HELD,
        api::method::ENV_APPROVE,
        api::method::ENV_REVOKE,
        // The environment is the user's: only their own clients save,
        // restore, or read what changed in it.
        api::method::ENV_STATUS,
        api::method::ENV_INIT,
        api::method::ENV_SAVE,
        api::method::ENV_LOG,
        api::method::ENV_RESTORE,
        api::method::APPROVALS_LIST,
        api::method::APPROVALS_ANSWER,
        // A harness in a pane is the user's, started with the user's
        // authority.
        api::method::AGENTS_OPEN,
        // App panes are the user's to see and type into.
        api::method::APPS_VIEW,
        api::method::APPS_INPUT,
        // Images of app panes are the user's desktop's to make.
        api::method::APPS_CAPTURE_WAIT,
        api::method::APPS_CAPTURE_DONE,
        // The desktop drawing a page reports its state, and whether it
        // can draw pages at all.
        api::method::WEB_STATE,
        api::method::WEB_COMPONENT,
        // An app's page calls through the user's desktop.
        api::method::APPS_CALL,
        // A coordinator forwards its connections' calls with their
        // grants; a narrow grant never carries another.
        api::method::GRANTS_CALL,
    ]
    .contains(&req.method.as_str())
    {
        return Some(failure(
            req.id,
            RpcError::new(
                code::FORBIDDEN,
                format!("only the user's own clients may call {}", req.method),
            ),
        ));
    }
    if req.method.starts_with("filters.") {
        return match app_filters(state, &grant, req) {
            Err(e) => Some(failure(req.id, e)),
            // An app lists only the filters it may manage.
            Ok(Some(list)) => Some(wire::Response {
                id: req.id,
                payload: api::Response::FiltersList(list).encode(),
                error_code: None,
                error_message: String::new(),
            }),
            Ok(None) => None,
        };
    }
    if req.method == api::method::EXTENSIONS_RESTART {
        return Some(failure(
            req.id,
            RpcError::new(
                code::FORBIDDEN,
                "only the user's own clients restart extensions",
            ),
        ));
    }
    if !grant.method_allowed(&req.method) {
        return Some(failure(
            req.id,
            RpcError::new(
                code::FORBIDDEN,
                format!("`{}` is not in this connection's grant", req.method),
            ),
        ));
    }
    let request = api::Request::decode(&req.method, &req.payload).ok()?;
    // Panes this connection created are in its scope too.
    grant
        .check_owning(&req.method, &request, |p| state.approvals.owns(conn.id, p))
        .err()
        .map(|e| failure(req.id, e))
}

/// Whether a connection that is not the owner may launch an app, or read
/// the view tree of or capture an app pane. Only an agent's grant at `own`
/// or `elsewhere` with the method in it may, and never a registered app
/// (whose grant has no level). A launch hands out a grant, which must be
/// within the agent's own and at its level at most; the tree and images
/// are of the app panes it launched. The ordinary checks (pane scope, act
/// level, approvals) still follow.
fn agent_apps(
    state: &State,
    conn: &Conn,
    grant: &crate::grants::Grant,
    req: &wire::Request,
) -> Result<(), RpcError> {
    let no = |why: String| Err(RpcError::new(code::FORBIDDEN, why));
    if grant.0.level < api::ActLevel::Own as i32 {
        return no(if req.method == api::method::APPS_LAUNCH {
            "only the user's own clients and agents acting at own or elsewhere launch apps".into()
        } else {
            format!(
                "only the user's own clients, and agents for the app panes they launched, may call {}",
                req.method
            )
        });
    }
    if !grant.method_allowed(&req.method) {
        return no(format!(
            "`{}` is not in this connection's grant",
            req.method
        ));
    }
    let Ok(request) = api::Request::decode(&req.method, &req.payload) else {
        // Left to the method, which reports it; it acts on nothing.
        return Ok(());
    };
    let pane = match &request {
        api::Request::AppsLaunch(p) => {
            let mut wanted = p.grant.clone().unwrap_or_default();
            if wanted.level == api::ActLevel::Unspecified as i32 {
                wanted.level = grant.0.level;
            }
            // Likewise the hosts: an app's grant that names none takes
            // the agent's.
            if wanted.hosts.is_none() {
                wanted.hosts = grant.0.hosts.clone();
            }
            return crate::grants::within(&grant.0, &wanted)
                .or_else(|why| no(format!("the app's grant: {why}")));
        }
        api::Request::AppsTree(p) => p.pane,
        api::Request::AppsCapture(p) => p.pane,
        _ => return Ok(()),
    };
    if state.approvals.owns(conn.id, pane) {
        Ok(())
    } else {
        no(format!(
            "pane %{pane} is not an app this connection launched; {} is for those",
            req.method
        ))
    }
}

/// The act level of the connection's grant, for a request that acts on
/// panes (see approvals.rs). A request that does not decode acts on
/// nothing.
async fn act_level(state: &State, conn: &Conn, req: &wire::Request) -> Result<(), RpcError> {
    let Some(grant) = conn.grant.lock().ok().map(|g| g.0.clone()) else {
        return Ok(());
    };
    if grant.owner || grant.level == api::ActLevel::Unspecified as i32 {
        return Ok(());
    }
    let Ok(request) = api::Request::decode(&req.method, &req.payload) else {
        return Ok(());
    };
    let requester = conn.who().instance;
    crate::approvals::gate(state, conn.id, &requester, &grant, &req.method, &request).await
}

/// Whether the connection's grant lets it read pane `pane`'s content, as
/// `terminal.read` would: what an app's `terminal` node may show.
fn may_read_pane(state: &State, conn: &Conn, pane: u32) -> bool {
    let Some(grant) = conn.grant.lock().ok().map(|g| g.clone()) else {
        return false;
    };
    let read = api::Request::TerminalRead(api::ReadParams {
        pane,
        history: None,
        endpoint: None,
    });
    grant
        .check_owning(api::method::TERMINAL_READ, &read, |p| {
            state.approvals.owns(conn.id, p)
        })
        .is_ok()
}

/// What an app may do with filters (a filter pane). Only with
/// `filters.manage` in its grant, and content read (`terminal.query`,
/// `terminal.read`, or `taps.subscribe`):
/// - install a filter that only reads: on panes within the app's own, with
///   a grant of at most `taps.subscribe` on them, and no output that acts
///   (`topic`, `recipient`, `input`); it may record events and decorate;
/// - pause, resume, or remove such a filter, never one the user installed;
/// - list those filters (answered here: `Some`).
fn app_filters(
    state: &State,
    grant: &crate::grants::Grant,
    req: &wire::Request,
) -> Result<Option<api::FilterList>, RpcError> {
    let no = |why: String| Err(RpcError::new(code::FORBIDDEN, why));
    if !grant.method_allowed(api::MANAGE_FILTERS) {
        return no(format!(
            "`{}` needs `{}` in this connection's grant",
            req.method,
            api::MANAGE_FILTERS
        ));
    }
    let reads = [
        api::method::TERMINAL_QUERY,
        api::method::TERMINAL_READ,
        api::method::TAPS_SUBSCRIBE,
    ];
    if !reads.iter().any(|m| grant.method_allowed(m)) {
        return no("managing filters needs content read (`terminal.query`) too".into());
    }
    let allowed = api::Grant {
        owner: false,
        methods: vec![api::method::TAPS_SUBSCRIBE.into()],
        panes: grant.0.panes.clone(),
        all_panes: grant.0.all_panes,
        expires_unix_ms: grant.0.expires_unix_ms,
        level: 0,
        hosts: None,
    };
    let bad = |e: String| RpcError::new(code::INVALID_PARAMS, e);
    match api::Request::decode(&req.method, &req.payload).map_err(|e| bad(e.to_string()))? {
        api::Request::FiltersList(_) => Ok(Some(state.filters.list_for_app(&allowed))),
        api::Request::FiltersInstall(spec) => {
            if spec.topic.is_some() || spec.recipient.is_some() || spec.input.is_some() {
                return no(
                    "an app's filter only reads: it may record events and decorate, \
                     not publish, send, or type"
                        .into(),
                );
            }
            let g = spec.grant.clone().unwrap_or_default();
            let wanted = api::Grant {
                owner: false,
                methods: g.methods,
                panes: g.panes,
                all_panes: g.all_panes,
                // An app's filter ends with the app's grant.
                expires_unix_ms: grant.0.expires_unix_ms,
                level: 0,
                hosts: None,
            };
            let watched = api::Grant {
                panes: spec.panes.clone(),
                all_panes: spec.every_pane,
                ..allowed.clone()
            };
            crate::grants::within(&allowed, &wanted)
                .and_then(|()| crate::grants::within(&allowed, &watched))
                .map(|()| None)
                .or_else(no)
        }
        api::Request::FiltersPause(r)
        | api::Request::FiltersResume(r)
        | api::Request::FiltersRemove(r) => state
            .filters
            .app_may_manage(&r.name, &allowed)
            .map(|()| None)
            .or_else(no),
        _ => no(format!(
            "`{}` is not in this connection's grant",
            req.method
        )),
    }
}

/// What a desktop asks for the app in pane `pane` (a request's
/// `for_pane`), checked against that app's grant as if the app asked:
/// `method`, the panes `request` names, the grant's expiry, and `also`
/// (with the app as the caller).
fn app_may(
    state: &State,
    pane: u32,
    method: &str,
    request: &api::Request,
    also: impl FnOnce(&crate::sessions::Caller) -> Result<(), RpcError>,
) -> Result<(), RpcError> {
    let (instance, grant) = state.apps.app_of(pane)?;
    let in_app = |e: RpcError| {
        RpcError::new(
            e.code,
            format!("for the app in pane %{pane}: {}", e.message),
        )
    };
    crate::grants::Grant(grant.clone())
        .check_owning(method, request, |_| false)
        .map_err(in_app)?;
    also(&crate::sessions::Caller { instance, grant }).map_err(in_app)
}

/// Whether a web page's bridge may call `method`: a request answered
/// once, not a stream, nor what only an app host or the connection itself
/// asks (registering, publishing, narrowing, messages, sessions).
fn bridged(method: &str) -> bool {
    use api::method as m;
    let streams = [
        m::TERMINAL_SUBSCRIBE,
        m::TERMINAL_UNSUBSCRIBE,
        m::TERMINAL_SET_FEED,
        m::TERMINAL_HOLD_FEED,
        m::EVENTS_SUBSCRIBE,
        m::EVENTS_UNSUBSCRIBE,
        m::TAPS_SUBSCRIBE,
        m::TAPS_UNSUBSCRIBE,
        m::HOSTS_SUBSCRIBE,
        m::HOSTS_WATCH,
        m::TMUX_WATCH,
        m::TMUX_SIZE_WINDOW,
    ];
    let own = [
        m::APPS_REGISTER,
        m::APPS_PUBLISH,
        m::APPS_PUBLISH_TREE,
        m::APPS_CALL,
        m::GRANTS_NARROW,
        m::GRANTS_CURRENT,
        m::GRANTS_CALL,
        m::DAEMON_SHUTDOWN,
    ];
    !streams.contains(&method)
        && !own.contains(&method)
        && !method.starts_with("messages.")
        && !method.starts_with("agent.sessions.")
}

/// `apps.call`: a call an app's web page makes through its bridge, passed
/// on by the user's desktop. It runs as the app: with its host's
/// connection id (the panes the app created are its own) and identity,
/// and through the same checks as a request on that connection (the
/// app's grant, its act level), never with the desktop's own authority.
async fn app_call(
    state: &Arc<State>,
    service: &DaemonService,
    conn: &Conn,
    req: &wire::Request,
) -> wire::Response {
    let fail = |code: i32, why: String| failure(req.id, RpcError::new(code, why));
    let p = match api::AppCall::decode(req.payload.as_slice()) {
        Ok(p) => p,
        Err(e) => return fail(code::INVALID_PARAMS, e.to_string()),
    };
    if !bridged(&p.method) {
        return fail(
            code::FORBIDDEN,
            format!("`{}` is not available to a web page", p.method),
        );
    }
    let app = match state.apps.caller(p.pane) {
        Ok(a) => a,
        Err(e) => return failure(req.id, e),
    };
    let params = if p.params.trim().is_empty() {
        serde_json::json!({})
    } else {
        match serde_json::from_str(&p.params) {
            Ok(v) => v,
            Err(e) => return fail(code::INVALID_PARAMS, format!("params: {e}")),
        }
    };
    let request = match api::Request::from_json(&p.method, params) {
        Ok(r) => r,
        Err(e) => return failure(req.id, e.into()),
    };
    let inner = wire::Request {
        id: req.id,
        method: p.method.clone(),
        payload: request.encode(),
        deadline_ms: req.deadline_ms,
    };
    let grant = crate::grants::Grant(app.grant);
    let as_app = Conn {
        grant: Arc::new(std::sync::Mutex::new(grant.clone())),
        id: app.conn,
        identity: Arc::new(std::sync::Mutex::new(Some(crate::messages::Identity {
            instance: app.instance,
            app_id: Some(app.app_id),
            pane: Some(p.pane),
        }))),
        ..conn.clone()
    };
    if let Some(refused) = refuse(state, &as_app, &inner) {
        return refused;
    }
    if let Err(e) = act_level(state, &as_app, &inner).await {
        return failure(req.id, e);
    }
    let response = answer_as(service, as_app.id, grant, inner).await;
    if response.error_code.is_some() {
        return response;
    }
    match api::Response::decode(&p.method, &response.payload) {
        Ok(r) => ok(
            req.id,
            api::AppCallResult {
                result: r.to_json().to_string(),
            }
            .encode_to_vec(),
        ),
        Err(e) => failure(req.id, e.into()),
    }
}

/// `grants.call`: a call a coordinator forwards for one of its own
/// connections that does not hold the owner grant. It runs under that
/// connection's grant, through the same checks as a request on a local
/// connection holding it (the methods, the act level and its approvals,
/// the panes that caller created here), never with the coordinator's own
/// authority.
async fn granted_call(
    state: &Arc<State>,
    service: &DaemonService,
    conn: &Conn,
    req: &wire::Request,
) -> wire::Response {
    let fail = |code: i32, why: String| failure(req.id, RpcError::new(code, why));
    if !conn.grant.lock().is_ok_and(|g| g.0.owner) {
        return fail(
            code::FORBIDDEN,
            format!("only the user's own clients may call {}", req.method),
        );
    }
    let p = match api::GrantedCall::decode(req.payload.as_slice()) {
        Ok(p) => p,
        Err(e) => return fail(code::INVALID_PARAMS, e.to_string()),
    };
    // Without a grant nothing is allowed. The owner's calls are not sent
    // this way, and this never becomes a way to hold the owner grant.
    let mut grant = p.grant.unwrap_or_default();
    if grant.owner {
        return fail(
            code::INVALID_PARAMS,
            "a granted call carries a narrow grant; the owner calls the method itself".into(),
        );
    }
    // Nothing is forwarded on from here.
    grant.hosts = Some(api::HostScope::default());
    if !bridged(&p.method) || !crate::hosts::forwardable(&p.method) {
        return fail(
            code::FORBIDDEN,
            format!(
                "`{}` is not called under another connection's grant",
                p.method
            ),
        );
    }
    let Ok(id) = conn.delegates.lock().map(|mut d| {
        *d.entry(p.caller)
            .or_insert_with(|| CONNECTIONS.fetch_add(1, Ordering::Relaxed) + 1)
    }) else {
        return fail(
            code::INTERNAL,
            "the coordinator's callers are not known".into(),
        );
    };
    let inner = wire::Request {
        id: req.id,
        method: p.method,
        payload: p.payload,
        deadline_ms: req.deadline_ms,
    };
    let grant = crate::grants::Grant(grant);
    let as_caller = Conn {
        grant: Arc::new(std::sync::Mutex::new(grant.clone())),
        id,
        identity: Arc::new(std::sync::Mutex::new(Some(crate::messages::Identity {
            instance: format!("coordinator:{}/{}", conn.id, p.caller),
            app_id: None,
            pane: None,
        }))),
        ..conn.clone()
    };
    if let Some(refused) = refuse(state, &as_caller, &inner) {
        return refused;
    }
    if let Err(e) = act_level(state, &as_caller, &inner).await {
        return failure(req.id, e);
    }
    let response = answer_as(service, id, grant, inner).await;
    if response.error_code.is_some() {
        return response;
    }
    ok(
        req.id,
        api::HostReply {
            payload: response.payload,
        }
        .encode_to_vec(),
    )
}

/// `apps.register`: check the ticket and that this connection's process
/// runs in the launch's pane, then hold the app's grant from now on.
async fn register(state: &Arc<State>, conn: &Conn, req: &wire::Request) -> wire::Response {
    let p = match api::RegisterApp::decode(req.payload.as_slice()) {
        Ok(p) => p,
        Err(e) => return failure(req.id, RpcError::new(code::INVALID_PARAMS, e.to_string())),
    };
    // A view pane's program, or a pane app, taking its pane back after a
    // restart.
    if p.resume {
        return match crate::record::resume(state, &p.launch_id, conn.peer_pid).await {
            // The grant it was launched with, and no other.
            Ok(crate::record::Resumed::App(a)) => {
                let r = api::Registration {
                    instance: a.instance,
                    app_id: a.app_id,
                    pane: a.pane,
                    grant: Some(a.grant),
                };
                host(state, conn, &p.launch_id, &r, false).await;
                ok(req.id, r.encode_to_vec())
            }
            Ok(crate::record::Resumed::Holder(h)) => {
                let grant = api::Grant {
                    panes: vec![u32::MAX],
                    ..api::Grant::default()
                };
                if let Ok(mut g) = conn.grant.lock() {
                    *g = crate::grants::Grant(grant.clone());
                }
                state.apps.hold(conn.id, &h.instance, &h.view);
                let shows = format!("{}/{}", h.instance, h.view);
                if let Ok(mut me) = conn.identity.lock() {
                    *me = Some(crate::messages::Identity {
                        instance: shows.clone(),
                        app_id: None,
                        pane: Some(h.pane),
                    });
                }
                ok(
                    req.id,
                    api::Registration {
                        instance: shows.clone(),
                        app_id: shows,
                        pane: h.pane,
                        grant: Some(grant),
                    }
                    .encode_to_vec(),
                )
            }
            Err(e) => failure(req.id, e),
        };
    }
    // A process an agent session's harness started takes the session's
    // grant.
    if p.launch_id.starts_with("session:") {
        return match state
            .sessions
            .register(&p.launch_id, &p.ticket, conn.peer_pid)
            .await
        {
            Ok(r) => {
                if let (Ok(mut g), Some(narrow)) = (conn.grant.lock(), r.grant.clone()) {
                    *g = crate::grants::Grant(narrow);
                }
                if let Ok(mut me) = conn.identity.lock() {
                    *me = Some(crate::messages::Identity {
                        instance: r.instance.clone(),
                        app_id: Some(r.app_id.clone()),
                        pane: None,
                    });
                }
                ok(req.id, r.encode_to_vec())
            }
            Err(e) => failure(req.id, e),
        };
    }
    let state2 = state.clone();
    let pane_pid = |pane: u32| async move {
        let guard = state2.endpoint.lock().await;
        let ep = guard.as_ref()?;
        tmux_backend::ops::pane_pid(&ep.conn, domain::TmuxPaneId(pane))
            .await
            .ok()
    };
    match state.apps.register(&p, conn.peer_pid, pane_pid).await {
        Ok((r, kind)) => {
            if let (Ok(mut g), Some(narrow)) = (conn.grant.lock(), r.grant.clone()) {
                *g = crate::grants::Grant(narrow);
            }
            // A view pane's program: it reads its view and types into it,
            // and hosts nothing.
            if let crate::apps::Registered::Holder(instance, view, root) = &kind {
                state.apps.hold(conn.id, instance, view);
                // Kept, so it can take its pane back after a restart.
                state.record.held(
                    &p.launch_id,
                    crate::record::Holder {
                        pane: r.pane,
                        pid: *root,
                        instance: instance.clone(),
                        view: view.clone(),
                    },
                );
                if let Ok(mut me) = conn.identity.lock() {
                    *me = Some(crate::messages::Identity {
                        instance: r.instance.clone(),
                        app_id: None,
                        pane: Some(r.pane),
                    });
                }
                return ok(req.id, r.encode_to_vec());
            }
            // Kept, so a pane app can take its pane back after a restart.
            if let (crate::apps::Registered::Pane(root), Some(peer)) = (&kind, conn.peer_pid) {
                state.record.hosted(
                    &p.launch_id,
                    crate::record::PaneApp {
                        pane: r.pane,
                        pid: *root,
                        peer,
                        instance: r.instance.clone(),
                        app_id: r.app_id.clone(),
                        grant: r.grant.clone().unwrap_or_default(),
                    },
                );
            }
            let headless = kind == crate::apps::Registered::Instance;
            host(state, conn, &p.launch_id, &r, headless).await;
            ok(req.id, r.encode_to_vec())
        }
        Err(e) => failure(req.id, e),
    }
}

/// The connection is an app's host from now on, as registration `r` says:
/// it holds the app's grant, keys for the app come to it, and watchers see
/// its pane marked. `headless` is an instance with no pane.
async fn host(
    state: &Arc<State>,
    conn: &Conn,
    launch_id: &str,
    r: &api::Registration,
    headless: bool,
) {
    let granted = r.grant.clone().unwrap_or_default();
    if let Ok(mut g) = conn.grant.lock() {
        *g = crate::grants::Grant(granted.clone());
    }
    if !headless {
        state.events.app(launch_id, r.pane);
    }
    if let Ok(mut me) = conn.identity.lock() {
        *me = Some(crate::messages::Identity {
            instance: r.instance.clone(),
            app_id: Some(r.app_id.clone()),
            pane: (!headless).then_some(r.pane),
        });
    }
    let key = if headless {
        crate::apps::Host::Instance(r.instance.clone())
    } else {
        crate::apps::Host::Pane(r.pane)
    };
    let mut keys = state
        .apps
        .host(key, &r.instance, &r.app_id, &granted, conn.id);
    let (to, pane) = (conn.clone(), r.pane);
    tokio::spawn(async move {
        while let Some(mut input) = keys.recv().await {
            input.pane = pane;
            if !to.event(TOPIC_APP_INPUT, input.encode_to_vec()).await {
                return;
            }
        }
    });
    if let Some(ep) = state.endpoint.lock().await.as_ref() {
        crate::service::publish_topology(state, ep);
    }
}

/// `agent.sessions.*`, answered here because they need the caller: its
/// grant bounds a new session's, and a narrow caller sees only the
/// sessions it created. `agent.sessions.events` with `follow` replies, then
/// pushes `agent.sessions.events` until it is unsubscribed or the session
/// closes.
async fn agent_sessions(state: &Arc<State>, conn: &Conn, req: wire::Request) {
    use api::Request as R;
    let send = |r: wire::Response| async {
        let _ = conn
            .out
            .send(Out::Frame(
                Kind::Response,
                fit(r, conn.max_frame).encode_to_vec(),
            ))
            .await;
    };
    let request = match api::Request::decode(&req.method, &req.payload) {
        Ok(r) => r,
        Err(e) => return send(failure(req.id, e.into())).await,
    };
    let caller = crate::sessions::Caller {
        instance: conn.who().instance,
        grant: conn.grant.lock().map(|g| g.0.clone()).unwrap_or_default(),
    };
    let sessions = &state.sessions;
    // A desktop drawing an app's bound transcript reads and answers for
    // that app: the app's grant must allow it too.
    let for_app = match &request {
        R::AgentSessionsEvents(q) => q.for_pane.map(|p| (p, q.session.clone())),
        R::AgentSessionsApprove(a) | R::AgentSessionsDeny(a) => {
            a.for_pane.map(|p| (p, a.session.clone()))
        }
        _ => None,
    };
    if let Some((pane, session)) = for_app
        && let Err(e) = app_may(state, pane, &req.method, &request, |caller| {
            sessions.get(caller, &session).map(|_| ())
        })
    {
        return send(failure(req.id, e)).await;
    }
    let one = |r: Result<api::AgentSession, RpcError>| match r {
        Ok(s) => ok(req.id, s.encode_to_vec()),
        Err(e) => failure(req.id, e),
    };
    let response = match request {
        R::AgentSessionsCreate(p) => one(sessions.create(&caller, p).await),
        R::AgentSessionsSend(p) => one(sessions.send(&caller, p, &state.memory).await),
        R::AgentSessionsCancel(p) => one(sessions.cancel(&caller, p).await),
        R::AgentSessionsApprove(p) => one(sessions.answer(&caller, p, true).await),
        R::AgentSessionsDeny(p) => one(sessions.answer(&caller, p, false).await),
        R::AgentSessionsResume(p) => one(sessions.resume(&caller, p).await),
        R::AgentSessionsClose(p) => one(sessions.close(&caller, p).await),
        R::AgentSessionsList(_) => ok(req.id, sessions.list(&caller).encode_to_vec()),
        R::AgentSessionsEvents(q) => {
            let s = match sessions.get(&caller, &q.session) {
                Ok(s) => s,
                Err(e) => return send(failure(req.id, e)).await,
            };
            let after = q.after.unwrap_or(0);
            if !q.follow {
                let (events, more) = s.read(after, crate::sessions::limit(&q));
                let r = api::AgentSessionEvents {
                    session: q.session,
                    subscription: None,
                    events,
                    more,
                };
                return send(ok(req.id, r.encode_to_vec())).await;
            }
            let id = conn.next_sub.fetch_add(1, Ordering::Relaxed);
            // Subscribed before the transcript is read, so nothing falls
            // between the two.
            let mut live = s.subscribe();
            let (go, ready) = tokio::sync::oneshot::channel::<()>();
            let task_conn = conn.clone();
            let session = q.session.clone();
            let task = tokio::spawn(async move {
                if ready.await.is_err() {
                    return;
                }
                let push = |events: Vec<api::AgentSessionEvent>| {
                    let c = task_conn.clone();
                    let session = session.clone();
                    async move {
                        let b = api::AgentSessionEvents {
                            session,
                            subscription: Some(id),
                            events,
                            more: false,
                        };
                        c.event(TOPIC_SESSIONS, b.encode_to_vec()).await
                    }
                };
                let closed = |e: &api::AgentSessionEvent| {
                    matches!(&e.kind, Some(api::agent_session_event::Kind::Status(st))
                        if st.state == api::AgentSessionState::Closed as i32)
                };
                let mut last = after;
                let mut ended = false;
                // The transcript first, then live events; after falling
                // behind, the transcript again from where this left off.
                'stream: loop {
                    loop {
                        let (events, more) = s.read(last, 512);
                        if let Some(e) = events.last() {
                            last = e.seq;
                        }
                        ended |= events.iter().any(closed);
                        if !events.is_empty() && !push(events).await {
                            return;
                        }
                        if !more {
                            break;
                        }
                    }
                    if ended {
                        break;
                    }
                    loop {
                        let first = match live.recv().await {
                            Ok(e) => e,
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                                continue 'stream;
                            }
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                                break 'stream;
                            }
                        };
                        let mut batch = vec![first];
                        while batch.len() < 512 {
                            match live.try_recv() {
                                Ok(e) => batch.push(e),
                                Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => {
                                    continue 'stream;
                                }
                                Err(_) => break,
                            }
                        }
                        batch.retain(|e| e.seq > last);
                        let Some(e) = batch.last() else { continue };
                        if e.seq != last + batch.len() as u64 {
                            // A gap: read it from the transcript.
                            continue 'stream;
                        }
                        last = e.seq;
                        ended = batch.iter().any(closed);
                        if !push(batch).await {
                            return;
                        }
                        if ended {
                            break 'stream;
                        }
                    }
                }
                let end = api::SubscriptionEnd {
                    subscription: id,
                    reason: api::EndReason::Unspecified as i32,
                    detail: Some("the agent session closed".into()),
                };
                task_conn.event(TOPIC_END, end.encode_to_vec()).await;
                task_conn.subs.lock().await.remove(&id);
            });
            conn.subs.lock().await.insert(id, task);
            let r = api::AgentSessionEvents {
                session: q.session,
                subscription: Some(id),
                events: Vec::new(),
                more: false,
            };
            send(ok(req.id, r.encode_to_vec())).await;
            let _ = go.send(());
            return;
        }
        _ => failure(
            req.id,
            RpcError::new(
                code::METHOD_NOT_FOUND,
                format!("unknown method {}", req.method),
            ),
        ),
    };
    send(response).await;
}

/// A reply that would not fit in one frame becomes an error saying so.
/// Sending it would fail in the writer and end the connection, leaving
/// the caller waiting.
fn fit(r: wire::Response, max_frame: u32) -> wire::Response {
    let len = r.encoded_len();
    if len + wire::HEADER_LEN <= max_frame as usize {
        return r;
    }
    failure(
        r.id,
        RpcError::new(
            code::PRECONDITION,
            format!(
                "the result is {len} bytes, more than the {max_frame}-byte frame limit; \
                 ask for less (for example, fewer history lines)"
            ),
        ),
    )
}

fn failure(id: u64, e: RpcError) -> wire::Response {
    wire::Response {
        id,
        payload: Vec::new(),
        error_code: Some(e.code),
        error_message: e.message,
    }
}

fn ok(id: u64, payload: Vec<u8>) -> wire::Response {
    wire::Response {
        id,
        payload,
        error_code: None,
        error_message: String::new(),
    }
}

/// After a `tmux.watch` reply, push every newer topology as a
/// `tmux.topology` event: never an older one, and only the newest when the
/// client reads slowly. One watcher per connection.
async fn follow_topology(state: &Arc<State>, conn: &Conn, reply: &wire::Response) {
    follow(conn, state.topology.subscribe(), reply).await;
}

/// Push every topology newer than the one in `reply` from `rx`.
async fn follow(
    conn: &Conn,
    mut rx: tokio::sync::watch::Receiver<Option<Arc<api::TopologyUpdate>>>,
    reply: &wire::Response,
) {
    let sent = api::TopologyUpdate::decode(reply.payload.as_slice()).map_or(0, |u| u.revision);
    let mut slot = conn.watch.lock().await;
    if slot.is_some() {
        return;
    }
    let conn = conn.clone();
    *slot = Some(tokio::spawn(async move {
        let mut last = sent;
        loop {
            let next = rx.borrow_and_update().clone();
            if let Some(u) = next.filter(|u| u.revision > last) {
                last = u.revision;
                if !conn.event(TOPIC_TOPOLOGY, u.encode_to_vec()).await {
                    return;
                }
            }
            if rx.changed().await.is_err() {
                return;
            }
        }
    }));
}

/// `hosts.watch`: the host's topology, then its changes as `tmux.topology`
/// events, across reconnects.
async fn host_watch(state: &Arc<State>, conn: &Conn, req: wire::Request) {
    let response = match api::HostRef::decode(req.payload.as_slice()) {
        Err(e) => failure(req.id, RpcError::new(code::INVALID_PARAMS, e.to_string())),
        Ok(p) => match state.hosts.watch(&p.name).await {
            Err(e) => failure(req.id, e),
            Ok((first, rx)) => {
                let r = ok(req.id, first.encode_to_vec());
                follow(conn, rx, &r).await;
                r
            }
        },
    };
    let _ = conn
        .out
        .send(Out::Frame(Kind::Response, response.encode_to_vec()))
        .await;
}

/// `hosts.subscribe`: a relayed subscription under this connection's own
/// id, ended like any other with `terminal.unsubscribe`.
async fn host_subscribe(state: &Arc<State>, conn: &Conn, req: wire::Request) {
    let id = req.id;
    let send = |r: wire::Response| async move {
        let _ = conn
            .out
            .send(Out::Frame(Kind::Response, r.encode_to_vec()))
            .await;
    };
    let p = match api::HostSubscribe::decode(req.payload.as_slice()) {
        Ok(p) => p,
        Err(e) => {
            return send(failure(
                id,
                RpcError::new(code::INVALID_PARAMS, e.to_string()),
            ))
            .await;
        }
    };
    let frames = p
        .subscribe
        .as_ref()
        .is_some_and(|s| s.feed == api::TerminalFeed::Frames as i32);
    if frames && !conn.frames {
        return send(failure(id, no_frames())).await;
    }
    let mut relay = match state.hosts.subscribe(p).await {
        Ok(r) => r,
        Err(e) => return send(failure(id, e)).await,
    };
    let local = conn.next_sub.fetch_add(1, Ordering::Relaxed);
    let mut reply = relay.subscription.clone();
    reply.id = local;
    let (go, wait) = tokio::sync::oneshot::channel::<()>();
    let (ctl_tx, mut ctl) = mpsc::channel::<FeedCtl>(4);
    let c = conn.clone();
    let task = tokio::spawn(async move {
        let _ = wait.await;
        // The last checkpoint or frame passed on, until it is written: a
        // switch is answered only after it, as on a local subscription.
        let mut pending: Pending = None;
        loop {
            let item = tokio::select! {
                biased;
                Some(f) = ctl.recv() => {
                    let to = match f {
                        FeedCtl::Switch { request, frames } => {
                            crate::hosts::RelayCtl::Switch { request, frames }
                        }
                        FeedCtl::Hold(hold) => crate::hosts::RelayCtl::Hold(hold),
                    };
                    if relay.switch.send(to).await.is_err() {
                        return;
                    }
                    continue;
                }
                () = written(&mut pending), if pending.is_some() => {
                    pending = None;
                    continue;
                }
                item = relay.items.recv() => match item {
                    Some(item) => item,
                    None => return,
                },
            };
            let sent = match item {
                crate::hosts::RelayItem::Records(mut b) => {
                    b.subscription = local;
                    c.event(TOPIC_RECORDS, b.encode_to_vec()).await
                }
                crate::hosts::RelayItem::Checkpoint(mut d) => {
                    d.subscription = local;
                    let bulk = wire::Bulk {
                        stream: local,
                        topic: TOPIC_CHECKPOINT.into(),
                        data: d.encode_to_vec(),
                    };
                    pending = Some(send_acked(&c, bulk.encode_to_vec()).await);
                    true
                }
                crate::hosts::RelayItem::Frame(mut f) => {
                    f.subscription = local;
                    let bulk = wire::Bulk {
                        stream: local,
                        topic: TOPIC_FRAME.into(),
                        data: f.encode_to_vec(),
                    };
                    pending = Some(send_acked(&c, bulk.encode_to_vec()).await);
                    true
                }
                crate::hosts::RelayItem::Switched { request, result } => {
                    if let Some(p) = pending.take() {
                        let _ = p.await;
                    }
                    match (request, result) {
                        (Some(request), result) => {
                            let r = match result {
                                Ok(mut s) => {
                                    s.subscription = local;
                                    ok(request, s.encode_to_vec())
                                }
                                Err(e) => failure(request, e),
                            };
                            c.out
                                .send(Out::Frame(Kind::Response, r.encode_to_vec()))
                                .await
                                .is_ok()
                        }
                        // The host switched on its own: a notice.
                        (None, Ok(mut s)) => {
                            s.subscription = local;
                            c.event(TOPIC_FEED, s.encode_to_vec()).await
                        }
                        (None, Err(_)) => true,
                    }
                }
                crate::hosts::RelayItem::Effects(mut b) => {
                    b.subscription = local;
                    c.event(TOPIC_EFFECTS, b.encode_to_vec()).await
                }
                crate::hosts::RelayItem::End(mut e) => {
                    e.subscription = local;
                    c.event(TOPIC_END, e.encode_to_vec()).await;
                    c.feeds.lock().await.remove(&local);
                    c.subs.lock().await.remove(&local);
                    return;
                }
            };
            if !sent {
                return;
            }
        }
    });
    conn.feeds.lock().await.insert(local, ctl_tx);
    conn.subs.lock().await.insert(local, task);
    send(ok(id, reply.encode_to_vec())).await;
    let _ = go.send(());
}

/// `messages.publish`, `messages.request`, and `messages.reply`, sent as
/// this connection; `None` for any other method.
async fn messages(state: &Arc<State>, conn: &Conn, req: &wire::Request) -> Option<wire::Response> {
    let broker = &state.broker;
    let bad =
        |e: prost::DecodeError| failure(req.id, RpcError::new(code::INVALID_PARAMS, e.to_string()));
    let result = match req.method.as_str() {
        api::method::MESSAGES_PUBLISH => {
            match api::MessagePublish::decode(req.payload.as_slice()) {
                Ok(p) => broker
                    .publish(&conn.who(), &conn.bucket, p)
                    .map(|r| r.encode_to_vec()),
                Err(e) => return Some(bad(e)),
            }
        }
        api::method::MESSAGES_REQUEST => {
            match api::MessageRequest::decode(req.payload.as_slice()) {
                Ok(p) => broker
                    .request(&conn.who(), &conn.bucket, p)
                    .await
                    .map(|r| r.encode_to_vec()),
                Err(e) => return Some(bad(e)),
            }
        }
        api::method::MESSAGES_REPLY => match api::MessageReply::decode(req.payload.as_slice()) {
            Ok(p) => broker
                .reply(&conn.who(), &conn.bucket, p)
                .map(|r| r.encode_to_vec()),
            Err(e) => return Some(bad(e)),
        },
        _ => return None,
    };
    Some(match result {
        Ok(payload) => ok(req.id, payload),
        Err(e) => failure(req.id, e),
    })
}

/// `messages.subscribe`: reply with this connection's recipient identity,
/// then push `messages.deliver` for each message. Messages arrive only as
/// these events: nothing is ever written to a pane.
async fn messages_subscribe(state: &Arc<State>, conn: &Conn, req: wire::Request) {
    let p = match api::MessageSubscribe::decode(req.payload.as_slice()) {
        Ok(p) => p,
        Err(e) => {
            let r = failure(req.id, RpcError::new(code::INVALID_PARAMS, e.to_string()));
            let _ = conn
                .out
                .send(Out::Frame(Kind::Response, r.encode_to_vec()))
                .await;
            return;
        }
    };
    let who = conn.who();
    let id = conn.next_sub.fetch_add(1, Ordering::Relaxed);
    let mut rx = state.broker.subscribe(&who, p.topics);
    let (go, ready) = tokio::sync::oneshot::channel::<()>();
    let task_conn = conn.clone();
    let task = tokio::spawn(async move {
        if ready.await.is_err() {
            return;
        }
        while let Some((envelope, missed)) = rx.recv().await {
            let d = api::MessageDelivery {
                subscription: id,
                envelope: Some(envelope),
                missed,
            };
            if !task_conn.event(TOPIC_MESSAGES, d.encode_to_vec()).await {
                return;
            }
        }
    });
    conn.subs.lock().await.insert(id, task);
    let r = api::MessageSubscription {
        id,
        instance: who.instance,
    };
    let _ = conn
        .out
        .send(Out::Frame(
            Kind::Response,
            ok(req.id, r.encode_to_vec()).encode_to_vec(),
        ))
        .await;
    let _ = go.send(());
}

impl crate::taps::Deliver for Conn {
    fn send(&self, d: api::TapData) -> impl std::future::Future<Output = bool> + Send {
        let c = self.clone();
        async move { c.event(TOPIC_TAPS, d.encode_to_vec()).await }
    }
}

/// `taps.subscribe`: reply with the panes followed, then push `taps.data`.
/// One task per pane; with `every_pane`, panes that appear later are
/// followed too.
async fn taps_subscribe(service: &DaemonService, conn: &Conn, req: wire::Request) {
    let reply = |r: wire::Response| {
        let conn = conn.clone();
        async move {
            let _ = conn
                .out
                .send(Out::Frame(Kind::Response, r.encode_to_vec()))
                .await;
        }
    };
    let p = match api::TapSubscribe::decode(req.payload.as_slice()) {
        Ok(p) => p,
        Err(e) => {
            return reply(failure(
                req.id,
                RpcError::new(code::INVALID_PARAMS, e.to_string()),
            ))
            .await;
        }
    };
    // A desktop drawing an app's bound log follows the tap for that app:
    // the app's grant must allow it too.
    if let Some(pane) = p.for_pane {
        let asked = api::Request::TapsSubscribe(api::TapSubscribe {
            for_pane: None,
            ..p.clone()
        });
        if let Err(e) = app_may(&service.0, pane, &req.method, &asked, |_| Ok(())) {
            return reply(failure(req.id, e)).await;
        }
    }
    let level = api::TapLevel::try_from(p.level).unwrap_or(api::TapLevel::Unspecified);
    if level == api::TapLevel::Unspecified {
        return reply(failure(
            req.id,
            RpcError::new(code::INVALID_PARAMS, "choose a level: raw, text, or meta"),
        ))
        .await;
    }
    let host = match service.mirror_host(None).await {
        Ok(h) => h,
        Err(e) => return reply(failure(req.id, e)).await,
    };
    let live = |host: &mirror::MirrorHost| {
        let host = host.clone();
        async move {
            host.status()
                .await
                .into_iter()
                .filter(|m| m.state == mirror::MirrorState::Live)
                .map(|m| m.pane.0)
                .collect::<Vec<u32>>()
        }
    };
    let panes = if p.every_pane {
        live(&host).await
    } else {
        let ids: Vec<domain::TmuxPaneId> = p.panes.iter().map(|&p| domain::TmuxPaneId(p)).collect();
        if !host.wait_live(&ids, Duration::from_secs(3)).await {
            return reply(failure(
                req.id,
                RpcError::new(code::NOT_FOUND, "a listed pane has no live mirror"),
            ))
            .await;
        }
        p.panes.clone()
    };
    let interval = Duration::from_millis(u64::from(p.interval_ms.unwrap_or(250).clamp(50, 10_000)));
    let id = conn.next_sub.fetch_add(1, Ordering::Relaxed);
    // Where each tap starts is taken before the reply, so nothing the panes
    // write after it is missed.
    let mut begun = Vec::with_capacity(panes.len());
    for &pane in &panes {
        begun.push((pane, crate::taps::begin(&host, pane, level).await));
    }
    let (go, ready) = tokio::sync::oneshot::channel::<()>();
    let (task_conn, every) = (conn.clone(), p.every_pane);
    let task = tokio::spawn(async move {
        if ready.await.is_err() {
            return;
        }
        let mut followed = std::collections::HashSet::new();
        let mut set = tokio::task::JoinSet::new();
        for (pane, begun) in begun {
            followed.insert(pane);
            set.spawn(crate::taps::follow(
                begun,
                host.clone(),
                task_conn.clone(),
                id,
                pane,
                level,
                interval,
            ));
        }
        if !every {
            while set.join_next().await.is_some() {}
            return;
        }
        // Every pane: pick up new ones as they appear.
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        loop {
            tick.tick().await;
            while set.try_join_next().is_some() {}
            for pane in live(&host).await {
                if followed.insert(pane) {
                    let begun = crate::taps::begin(&host, pane, level).await;
                    set.spawn(crate::taps::follow(
                        begun,
                        host.clone(),
                        task_conn.clone(),
                        id,
                        pane,
                        level,
                        interval,
                    ));
                }
            }
        }
    });
    conn.subs.lock().await.insert(id, task);
    reply(ok(
        req.id,
        api::TapSubscription { id, panes }.encode_to_vec(),
    ))
    .await;
    let _ = go.send(());
}

/// `events.subscribe`: reply with where the subscription starts, then
/// push `events.batch` until it ends. The task reads the log at the pace
/// the connection takes batches; the log never waits for it.
async fn events_subscribe(state: &Arc<State>, conn: &Conn, req: wire::Request) {
    use crate::events::{DEFAULT_QUOTA, Filter, start, step};
    let reply = |r: wire::Response| {
        let conn = conn.clone();
        async move {
            let _ = conn
                .out
                .send(Out::Frame(Kind::Response, r.encode_to_vec()))
                .await;
        }
    };
    let p = match api::EventSubscribe::decode(req.payload.as_slice()) {
        Ok(p) => p,
        Err(e) => {
            return reply(failure(
                req.id,
                RpcError::new(code::INVALID_PARAMS, e.to_string()),
            ))
            .await;
        }
    };
    let events = state.events.clone();
    // Subscribe to wake-ups before reading the start, so nothing recorded
    // in between is missed.
    let mut wake = events.watch();
    let (cursor, opening_gap) = start(&events, &state.instance, p.after, p.instance.as_deref());
    let id = conn.next_sub.fetch_add(1, Ordering::Relaxed);
    let (oldest, _) = events.bounds();
    let filter = Filter {
        kinds: p.kinds,
        panes: p.panes,
    };
    let quota = p.quota.unwrap_or(DEFAULT_QUOTA).max(1);
    let task_conn = conn.clone();
    // The reply goes out first, so no batch precedes it.
    let (go, ready) = tokio::sync::oneshot::channel::<()>();
    let mut subs = conn.subs.lock().await;
    let task = tokio::spawn(async move {
        let conn = task_conn;
        if ready.await.is_err() {
            return;
        }
        let mut cursor = cursor;
        let mut pending_gap = opening_gap;
        loop {
            let grant = conn.grant.lock().map(|g| g.0.clone()).unwrap_or_default();
            let (next, gap, batch) = step(&events, cursor, quota, &filter, &grant);
            let gap = match (pending_gap.take(), gap) {
                (Some(a), Some(b)) => Some(api::EventGap {
                    first: a.first.min(b.first),
                    last: a.last.max(b.last),
                    reason: a.reason,
                }),
                (a, b) => a.or(b),
            };
            let advanced = next != cursor;
            cursor = next;
            if gap.is_some() || !batch.is_empty() {
                let b = api::EventBatch {
                    subscription: id,
                    gap,
                    events: batch,
                    cursor,
                };
                if !conn.event(TOPIC_EVENTS, b.encode_to_vec()).await {
                    return;
                }
            }
            if advanced {
                // More may already be waiting.
                continue;
            }
            if wake.changed().await.is_err() {
                return;
            }
        }
    });
    subs.insert(id, task);
    drop(subs);
    let r = api::EventSubscription {
        id,
        instance: state.instance.clone(),
        cursor,
        oldest,
    };
    reply(ok(req.id, r.encode_to_vec())).await;
    let _ = go.send(());
}

async fn unsubscribe(conn: &Conn, req: wire::Request) -> wire::Response {
    let p = match api::Unsubscribe::decode(req.payload.as_slice()) {
        Ok(p) => p,
        Err(e) => return failure(req.id, RpcError::new(code::INVALID_PARAMS, e.to_string())),
    };
    conn.feeds.lock().await.remove(&p.subscription);
    match conn.subs.lock().await.remove(&p.subscription) {
        Some(task) => {
            task.abort();
            let end = api::SubscriptionEnd {
                subscription: p.subscription,
                reason: api::EndReason::Unsubscribed as i32,
                detail: None,
            };
            conn.event(TOPIC_END, end.encode_to_vec()).await;
            ok(req.id, api::Empty {}.encode_to_vec())
        }
        None => failure(
            req.id,
            RpcError::new(
                code::NOT_FOUND,
                format!("no subscription {}", p.subscription),
            ),
        ),
    }
}

fn to_api(seq: u64, r: &mirror::Record) -> api::TerminalRecord {
    match r {
        mirror::Record::Bytes(b) => api::TerminalRecord {
            sequence: seq,
            data: b.clone(),
            cols: None,
            rows: None,
        },
        mirror::Record::Resize { cols, rows } => api::TerminalRecord {
            sequence: seq,
            data: Vec::new(),
            cols: Some(u32::from(*cols)),
            rows: Some(u32::from(*rows)),
        },
    }
}

async fn subscribe(service: &DaemonService, conn: &Conn, req: wire::Request) {
    let id = req.id;
    let reply = |r: wire::Response| async move {
        let _ = conn
            .out
            .send(Out::Frame(Kind::Response, r.encode_to_vec()))
            .await;
    };
    let p = match api::TerminalSubscribe::decode(req.payload.as_slice()) {
        Ok(p) => p,
        Err(e) => {
            return reply(failure(
                id,
                RpcError::new(code::INVALID_PARAMS, e.to_string()),
            ))
            .await;
        }
    };
    let frames = p.feed == api::TerminalFeed::Frames as i32;
    if frames && !conn.frames {
        return reply(failure(id, no_frames())).await;
    }
    let host = match service.mirror_host(p.endpoint.as_deref()).await {
        Ok(h) => h,
        Err(e) => return reply(failure(id, e)).await,
    };
    let pane = domain::TmuxPaneId(p.pane);
    // Replay is only possible within the same connection epoch.
    let resume = match (p.resume_epoch, p.resume_generation, p.resume_sequence) {
        (Some(e), Some(g), Some(s)) if e == host.epoch().0 => Some((domain::PaneGeneration(g), s)),
        _ => None,
    };
    if !host.wait_live(&[pane], Duration::from_secs(3)).await {
        return reply(failure(
            id,
            RpcError::new(
                code::NOT_FOUND,
                format!("pane %{} has no live mirror", p.pane),
            ),
        ))
        .await;
    }
    let (tx, rx) = mpsc::channel(queues().0);
    let ended = Arc::new(AtomicU8::new(mirror::end::RUNNING));
    let stamp = Arc::new(perf::Stamp::default());
    let link = Arc::new(mirror::FrameLink::default());
    let sink = mirror::Sink {
        records: tx,
        client: p.client,
        ended: ended.clone(),
        stamp: Some(stamp.clone()),
        frames: Some(link.clone()),
    };
    let started = if frames {
        host.subscribe_frames(pane, sink).await
    } else {
        host.subscribe(pane, resume, sink).await
    };
    let started = match started {
        Ok(s) => s,
        Err(e) => return reply(failure(id, RpcError::new(code::UNAVAILABLE, e))).await,
    };
    let sub = conn.next_sub.fetch_add(1, Ordering::Relaxed);
    let (mode, sequence, bytes, pause_us, frame) = match &started.start {
        mirror::Start::Checkpoint {
            sequence,
            snapshot,
            pause,
        } => (
            api::SubscribeMode::Checkpoint,
            *sequence,
            snapshot.len() as u64,
            pause.as_micros() as u64,
            0,
        ),
        mirror::Start::Replay { after, .. } => (api::SubscribeMode::Replay, *after, 0, 0, 0),
        mirror::Start::Frames(f) => (api::SubscribeMode::Frames, f.sequence, 0, 0, f.number),
    };
    let s = api::Subscription {
        id: sub,
        pane: p.pane,
        epoch: started.epoch.0,
        generation: started.generation.0,
        mode: mode as i32,
        sequence,
        checkpoint_bytes: bytes,
        checkpoint_pause_us: pause_us,
        scrollback_lines: started.scrollback as u32,
        title: started.title.clone(),
        cwd: started.cwd.clone(),
        frame,
    };
    let head = crate::screen::Head {
        subscription: sub,
        pane: p.pane,
        epoch: started.epoch.0,
        generation: started.generation.0,
    };
    // Register the stream before replying, so an immediate unsubscribe
    // finds it; it waits for `go` so live records follow the reply and the
    // starting data, never precede them.
    let (go, wait) = tokio::sync::oneshot::channel::<Pending>();
    let (ctl_tx, ctl) = mpsc::channel(4);
    let automatic = p.automatic && conn.frames;
    let view = crate::feeds::register(crate::feeds::View {
        connection: conn.id,
        subscription: sub,
        pane: p.pane,
        ..Default::default()
    });
    view.frames.store(frames, Ordering::Relaxed);
    view.automatic.store(automatic, Ordering::Relaxed);
    let now = tokio::time::Instant::now();
    let task = tokio::spawn(stream(
        conn.clone(),
        wait,
        rx,
        ended,
        stamp,
        host,
        head,
        started.generation,
        Feed {
            link,
            ctl,
            frames,
            automatic,
            asked: frames,
            held: false,
            released: None,
            since: now,
            rate: crate::feeds::Rate::default(),
            policy: service.0.frames.clone(),
            view,
            tick: automatic.then(|| now + crate::feeds::current(&service.0.frames).tick()),
            ingested: 0,
        },
    ));
    conn.feeds.lock().await.insert(sub, ctl_tx);
    conn.subs.lock().await.insert(sub, task);
    reply(ok(id, s.encode_to_vec())).await;
    if loses_feeds() {
        // Granted, then lost before its starting data, as when the link
        // to tmux drops between the two.
        if let Some(task) = conn.subs.lock().await.remove(&sub) {
            task.abort();
        }
        conn.feeds.lock().await.remove(&sub);
        let end = api::SubscriptionEnd {
            subscription: sub,
            reason: api::EndReason::ConnectionLost as i32,
            detail: None,
        };
        conn.event(TOPIC_END, end.encode_to_vec()).await;
        return;
    }
    let pending = match started.start {
        mirror::Start::Checkpoint {
            sequence, snapshot, ..
        } => Some(send_checkpoint(conn, head, sequence, snapshot).await),
        mirror::Start::Replay { records, .. } => {
            for chunk in records.chunks(BATCH_RECORDS) {
                // Replayed records carry no effects: they already happened.
                let b = batch(
                    head,
                    chunk.iter().map(|(s, r)| to_api(*s, r)).collect(),
                    Vec::new(),
                );
                if perf::on() {
                    let bytes: usize = b.records.iter().map(|r| r.data.len()).sum();
                    perf::count(perf::Counter::TransferredBytes, bytes as u64);
                    perf::count(perf::Counter::TransferredBatches, 1);
                }
                conn.event(TOPIC_RECORDS, b.encode_to_vec()).await;
            }
            None
        }
        mirror::Start::Frames(f) => Some(send_frame(conn, head, &f).await),
    };
    let _ = go.send(pending);
}

fn no_frames() -> RpcError {
    RpcError::new(
        code::INVALID_REQUEST,
        format!(
            "screen frames need the `{}` feature, which this connection did not ask for",
            wire::feature::TERMINAL_FRAMES
        ),
    )
}

fn batch(
    head: crate::screen::Head,
    records: Vec<api::TerminalRecord>,
    effects: Vec<api::TerminalEffect>,
) -> api::RecordBatch {
    api::RecordBatch {
        subscription: head.subscription,
        pane: head.pane,
        epoch: head.epoch,
        generation: head.generation,
        records,
        effects,
    }
}

/// Queue bulk data, to learn when it has been written.
async fn send_acked(conn: &Conn, data: Vec<u8>) -> tokio::sync::oneshot::Receiver<()> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    // If the writer is gone the receiver resolves at once (sender dropped).
    let _ = conn.out.send(Out::Acked(data, tx)).await;
    rx
}

async fn send_checkpoint(
    conn: &Conn,
    head: crate::screen::Head,
    sequence: u64,
    snapshot: Vec<u8>,
) -> tokio::sync::oneshot::Receiver<()> {
    let data = api::CheckpointData {
        subscription: head.subscription,
        pane: head.pane,
        epoch: head.epoch,
        generation: head.generation,
        sequence,
        snapshot,
    };
    let bulk = wire::Bulk {
        stream: head.subscription,
        topic: TOPIC_CHECKPOINT.into(),
        data: data.encode_to_vec(),
    };
    send_acked(conn, bulk.encode_to_vec()).await
}

async fn send_frame(
    conn: &Conn,
    head: crate::screen::Head,
    f: &mirror::ScreenFrame,
) -> tokio::sync::oneshot::Receiver<()> {
    let bulk = wire::Bulk {
        stream: head.subscription,
        topic: TOPIC_FRAME.into(),
        data: crate::screen::encode(f, head).encode_to_vec(),
    };
    perf::count(perf::Counter::TransferredBytes, bulk.data.len() as u64);
    send_acked(conn, bulk.encode_to_vec()).await
}

/// `terminal.set_feed`: hand the switch to the subscription's task, which
/// replies. `Some` is a reply to send here instead.
async fn set_feed(conn: &Conn, req: &wire::Request) -> Option<wire::Response> {
    let p = match api::SetFeed::decode(req.payload.as_slice()) {
        Ok(p) => p,
        Err(e) => {
            return Some(failure(
                req.id,
                RpcError::new(code::INVALID_PARAMS, e.to_string()),
            ));
        }
    };
    let frames = p.feed == api::TerminalFeed::Frames as i32;
    if frames && !conn.frames {
        return Some(failure(req.id, no_frames()));
    }
    let ctl = conn.feeds.lock().await.get(&p.subscription).cloned();
    let sent = match ctl {
        Some(ctl) => ctl
            .send(FeedCtl::Switch {
                request: req.id,
                frames,
            })
            .await
            .is_ok(),
        None => false,
    };
    (!sent).then(|| {
        failure(
            req.id,
            RpcError::new(
                code::NOT_FOUND,
                format!("no terminal subscription {}", p.subscription),
            ),
        )
    })
}

/// `terminal.hold_feed`: hand the hold to the subscription's task.
async fn hold_feed(conn: &Conn, req: &wire::Request) -> wire::Response {
    let p = match api::HoldFeed::decode(req.payload.as_slice()) {
        Ok(p) => p,
        Err(e) => return failure(req.id, RpcError::new(code::INVALID_PARAMS, e.to_string())),
    };
    let ctl = conn.feeds.lock().await.get(&p.subscription).cloned();
    match ctl {
        Some(ctl) if ctl.send(FeedCtl::Hold(p.hold)).await.is_ok() => {
            ok(req.id, api::Empty {}.encode_to_vec())
        }
        _ => failure(
            req.id,
            RpcError::new(
                code::NOT_FOUND,
                format!("no terminal subscription {}", p.subscription),
            ),
        ),
    }
}

/// A view subscription's feed: how the owner reaches it for frames, the
/// client's requests, which feed it is on, and what decides when it
/// switches on its own (`crate::feeds`).
struct Feed {
    link: Arc<mirror::FrameLink>,
    ctl: mpsc::Receiver<FeedCtl>,
    frames: bool,
    /// The daemon switches it by the pane's output rate.
    automatic: bool,
    /// Not automatic: the feed the client asked for.
    asked: bool,
    /// Held on the stream by the client, and when it let go.
    held: bool,
    released: Option<tokio::time::Instant>,
    /// When it came to the feed it is on.
    since: tokio::time::Instant,
    rate: crate::feeds::Rate,
    policy: crate::feeds::Shared,
    view: Arc<crate::feeds::View>,
    /// When to look at the rate and the hold next, if there is a reason to.
    tick: Option<tokio::time::Instant>,
    /// The pane's output count at the last look.
    ingested: u64,
}

impl Feed {
    /// Held, or within the policy's hold of the release.
    fn holding(&mut self, p: &crate::feeds::Policy, now: tokio::time::Instant) -> bool {
        if let Some(r) = self.released
            && now >= r + p.hold
        {
            self.released = None;
        }
        self.held || self.released.is_some()
    }

    /// Where the subscription should be now: `Some(true)` frames,
    /// `Some(false)` the stream. Re-arms the next look.
    fn look(&mut self, now: tokio::time::Instant) -> Option<bool> {
        let p = crate::feeds::current(&self.policy);
        let held = self.holding(&p, now);
        let total = self.link.ingested.load(Ordering::Relaxed);
        let active = total != self.ingested;
        self.ingested = total;
        let mut rate = None;
        if self.automatic {
            self.rate.sample(now, total, p.dwell);
            rate = self.rate.over(p.dwell);
            self.view.rate.store(rate.unwrap_or(0), Ordering::Relaxed);
        }
        self.view.held.store(held, Ordering::Relaxed);
        let to = crate::feeds::decide(
            &p,
            crate::feeds::Where {
                on_frames: self.frames,
                since: self.since,
                held,
                automatic: self.automatic,
                asked: self.asked,
            },
            now,
            rate,
        );
        // Looked at again while output comes, while on frames (to see it
        // calm), and until a release's hold is over. A quiet pane on the
        // stream costs no wakeups: its next output arms this again.
        let again = (self.automatic && (self.frames || active || to.is_some()))
            || self.released.is_some()
            || (!self.automatic && !held && self.asked != self.frames);
        self.tick = again.then(|| now + p.tick());
        to
    }
}

/// Send the effects a subscription on frames has waiting: before the frame
/// that shows their records, or a switch away from frames.
async fn send_effects(conn: &Conn, head: crate::screen::Head, link: &mirror::FrameLink) -> bool {
    let effects = link.take_effects();
    if effects.is_empty() {
        return true;
    }
    let b = api::EffectBatch {
        subscription: head.subscription,
        pane: head.pane,
        epoch: head.epoch,
        generation: head.generation,
        effects: effects.into_iter().map(|(s, e)| effect(s, e)).collect(),
    };
    conn.event(TOPIC_EFFECTS, b.encode_to_vec()).await
}

fn effect(seq: u64, e: mirror::Effect) -> api::TerminalEffect {
    api::TerminalEffect {
        id: e.id,
        sequence: seq,
        bells: e.bells,
        title: e.title,
        cwd: e.cwd,
        clipboard: e.clipboard,
    }
}

/// Command steps (shell integration) are for collectors; an effect with
/// nothing else is not sent to views.
fn shown(e: &mirror::Effect) -> bool {
    e.shown()
}

/// Send one batch: `first` and whatever else is queued, within the batch
/// limits. `false` when the connection is gone.
async fn forward_batch(
    conn: &Conn,
    head: crate::screen::Head,
    stamp: &perf::Stamp,
    rx: &mut mpsc::Receiver<mirror::Live>,
    first: mirror::Live,
) -> bool {
    let (seq, r, fx) = first;
    let mut records = vec![to_api(seq, &r)];
    let mut effects: Vec<api::TerminalEffect> = fx
        .filter(shown)
        .map(|e| effect(seq, e))
        .into_iter()
        .collect();
    let mut bytes = records[0].data.len();
    while records.len() < BATCH_RECORDS && bytes < BATCH_BYTES {
        match rx.try_recv() {
            Ok((seq, r, fx)) => {
                let r = to_api(seq, &r);
                bytes += r.data.len();
                records.push(r);
                effects.extend(fx.filter(shown).map(|e| effect(seq, e)));
            }
            Err(_) => break,
        }
    }
    if !conn
        .event(TOPIC_RECORDS, batch(head, records, effects).encode_to_vec())
        .await
    {
        return false;
    }
    // Diagnostics: from the oldest record of the batch being published
    // to the batch reaching the connection's writer.
    if let Some(d) = stamp.take() {
        perf::record(perf::Stage::Transfer, d);
    }
    perf::count(perf::Counter::TransferredBytes, bytes as u64);
    perf::count(perf::Counter::TransferredBatches, 1);
    true
}

/// Wait for a pending bulk message to be written; forever when none is.
async fn written(pending: &mut Pending) {
    match pending.as_mut() {
        Some(rx) => {
            let _ = rx.await;
        }
        None => std::future::pending().await,
    }
}

/// Wait until `at`; forever when there is no time set.
async fn until(at: Option<tokio::time::Instant>) {
    match at {
        Some(t) => tokio::time::sleep_until(t).await,
        None => std::future::pending().await,
    }
}

/// Forward a subscriber's records as batches, or on frames its screen
/// frames, until its stream ends, then say why. A client that does not
/// read makes this task wait, the subscriber queue fill, and the owner end
/// the subscription as lagged. On frames, the next frame is built only
/// once the previous one has been written, from the screen as it is then,
/// and at most one per [`FRAME_INTERVAL`]: screen states in between are
/// never sent. Effects are never skipped: they go out before the frame
/// that shows their records. The task also switches the feed when the
/// client asks, or on its own when the policy says (`crate::feeds`).
#[allow(clippy::too_many_arguments)]
async fn stream(
    conn: Conn,
    go: tokio::sync::oneshot::Receiver<Pending>,
    mut rx: mpsc::Receiver<mirror::Live>,
    ended: Arc<AtomicU8>,
    stamp: Arc<perf::Stamp>,
    host: mirror::MirrorHost,
    head: crate::screen::Head,
    generation: domain::PaneGeneration,
    mut feed: Feed,
) {
    let mut pending = go.await.ok().flatten();
    let pane = domain::TmuxPaneId(head.pane);
    let mut last_frame = tokio::time::Instant::now();
    let link = feed.link.clone();
    loop {
        tokio::select! {
            biased;
            Some(c) = feed.ctl.recv() => {
                let now = tokio::time::Instant::now();
                let (request, frames) = match c {
                    FeedCtl::Switch { request, frames } => {
                        // Asked for: the daemon no longer switches it.
                        feed.automatic = false;
                        feed.asked = frames;
                        feed.view.automatic.store(false, Ordering::Relaxed);
                        feed.view.rate.store(0, Ordering::Relaxed);
                        (Some(request), frames)
                    }
                    FeedCtl::Hold(true) => {
                        feed.held = true;
                        feed.released = None;
                        feed.view.held.store(true, Ordering::Relaxed);
                        if !feed.frames {
                            continue;
                        }
                        (None, false)
                    }
                    FeedCtl::Hold(false) => {
                        if feed.held {
                            feed.held = false;
                            feed.released = Some(now);
                            feed.tick = Some(now + crate::feeds::current(&feed.policy).tick());
                        }
                        continue;
                    }
                };
                if !switch(&conn, &host, head, &stamp, &mut rx, &mut feed, &mut pending, request, frames).await {
                    return;
                }
                last_frame = tokio::time::Instant::now();
            }
            () = written(&mut pending), if pending.is_some() => pending = None,
            () = until(feed.tick), if feed.tick.is_some() && pending.is_none() => {
                if let Some(frames) = feed.look(tokio::time::Instant::now()) {
                    if !switch(&conn, &host, head, &stamp, &mut rx, &mut feed, &mut pending, None, frames).await {
                        return;
                    }
                    last_frame = tokio::time::Instant::now();
                }
            }
            // The screen changed, or a playing image animation's next
            // frame is due.
            () = async {
                tokio::select! {
                    () = link.changed.notified() => {}
                    () = until(link.animation_due().map(Into::into)) => {}
                }
            }, if feed.frames && pending.is_none() => {
                // A frame that may show a keystroke's echo goes at once;
                // others at most one per interval.
                if !host.typed_since(pane, last_frame.into_std()) {
                    tokio::time::sleep_until(last_frame + FRAME_INTERVAL).await;
                }
                match host.frame(pane, link.clone()).await {
                    Ok(f) => {
                        // Every effect of the records in the frame was kept
                        // before it was built.
                        if !send_effects(&conn, head, &link).await {
                            return;
                        }
                        if let Some(f) = f {
                            pending = Some(send_frame(&conn, head, &f).await);
                            last_frame = tokio::time::Instant::now();
                        }
                    }
                    Err(e) => log::warn(format!("pane %{}: no screen frame: {e}", head.pane)),
                }
            }
            item = rx.recv() => match item {
                Some(first) => {
                    if !forward_batch(&conn, head, &stamp, &mut rx, first).await {
                        return;
                    }
                    if feed.automatic && feed.tick.is_none() {
                        let p = crate::feeds::current(&feed.policy);
                        feed.tick = Some(tokio::time::Instant::now() + p.tick());
                    }
                }
                None => break,
            },
        }
    }
    // What effects are left still belong to the client.
    send_effects(&conn, head, &link).await;
    let reason = match ended.load(Ordering::SeqCst) {
        mirror::end::LAGGED => api::EndReason::Lagged,
        mirror::end::CONNECTION_LOST => api::EndReason::ConnectionLost,
        mirror::end::REATTACHED => api::EndReason::Reattached,
        _ => {
            // The mirror went away: a new generation means a respawn.
            let respawned = host
                .status()
                .await
                .iter()
                .any(|s| s.pane.0 == head.pane && s.generation != generation);
            if respawned {
                api::EndReason::Respawned
            } else {
                api::EndReason::PaneClosed
            }
        }
    };
    let end = api::SubscriptionEnd {
        subscription: head.subscription,
        reason: reason as i32,
        detail: None,
    };
    conn.event(TOPIC_END, end.encode_to_vec()).await;
    conn.feeds.lock().await.remove(&head.subscription);
    conn.subs.lock().await.remove(&head.subscription);
}

/// Switch feeds between two records and answer the request, or, with no
/// request, tell the client in a `terminal.feed` notice at the same place
/// a reply would be. Nothing of the previous feed follows the answer: its
/// last bulk message is written first, the effects of records on frames go
/// before it, and records the owner sent before the switch go before it.
#[allow(clippy::too_many_arguments)]
async fn switch(
    conn: &Conn,
    host: &mirror::MirrorHost,
    head: crate::screen::Head,
    stamp: &perf::Stamp,
    rx: &mut mpsc::Receiver<mirror::Live>,
    feed: &mut Feed,
    pending: &mut Pending,
    request: Option<u64>,
    frames: bool,
) -> bool {
    if let Some(p) = pending.take() {
        let _ = p.await;
    }
    let pane = domain::TmuxPaneId(head.pane);
    let switched = host.set_feed(pane, feed.link.clone(), frames).await;
    match &switched {
        Ok(mirror::Switched::Frames(_)) => {
            // Every record still queued is at or before the frame.
            while let Ok(first) = rx.try_recv() {
                if !forward_batch(conn, head, stamp, rx, first).await {
                    return false;
                }
            }
        }
        Ok(mirror::Switched::Stream { .. }) => {
            // The effects of every record up to the checkpoint.
            if !send_effects(conn, head, &feed.link).await {
                return false;
            }
        }
        Err(_) => {}
    }
    let answer = |mode: api::SubscribeMode, sequence: u64, frame: u64| api::FeedSwitch {
        subscription: head.subscription,
        mode: mode as i32,
        sequence,
        frame,
        automatic: request.is_none(),
    };
    let respond = |s: api::FeedSwitch| async move {
        match request {
            Some(id) => conn
                .out
                .send(Out::Frame(
                    Kind::Response,
                    ok(id, s.encode_to_vec()).encode_to_vec(),
                ))
                .await
                .is_ok(),
            None => conn.event(TOPIC_FEED, s.encode_to_vec()).await,
        }
    };
    let now = tokio::time::Instant::now();
    match switched {
        Err(e) => match request {
            Some(id) => conn
                .out
                .send(Out::Frame(
                    Kind::Response,
                    failure(id, RpcError::new(code::UNAVAILABLE, e)).encode_to_vec(),
                ))
                .await
                .is_ok(),
            None => {
                log::warn(format!("pane %{}: feed not switched: {e}", head.pane));
                // Not again at once.
                feed.since = now;
                true
            }
        },
        Ok(mirror::Switched::Frames(f)) => {
            if !respond(answer(api::SubscribeMode::Frames, f.sequence, f.number)).await {
                return false;
            }
            *pending = Some(send_frame(conn, head, &f).await);
            feed.frames = true;
            feed.since = now;
            feed.view.switched(true);
            true
        }
        Ok(mirror::Switched::Stream { sequence, snapshot }) => {
            if !respond(answer(api::SubscribeMode::Checkpoint, sequence, 0)).await {
                return false;
            }
            *pending = Some(send_checkpoint(conn, head, sequence, snapshot).await);
            feed.frames = false;
            feed.since = now;
            feed.view.switched(false);
            true
        }
    }
}
