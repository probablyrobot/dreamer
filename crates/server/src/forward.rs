//! Forwards (`web.forward`) and proxies (`web.proxy`): a remote host's
//! pages, reached from a port on this machine's loopback through the SSH
//! connection the coordinator already holds. No new SSH connection, and
//! nothing listens on any network: this file is the only product code
//! that touches TCP. It binds only the loopback, and connects only to
//! the loopback or, on the host, to an address its `remote.outbound`
//! setting permitted (`cargo xtask policy` checks both).
//!
//! - **The coordinator** ([`Forwards`]): `hosts.forward` binds an
//!   ephemeral port on 127.0.0.1 for one port of the host's loopback.
//!   `hosts.proxy` binds one that speaks HTTP proxy, for any address the
//!   host may reach; every request there must carry the proxy's secret.
//!   Each connection accepted becomes a stream on the host's link
//!   (`forward.open`). Holds are counted per listener: it, and every
//!   connection through it, closes with the last hold, and a client
//!   connection's holds go when it closes.
//! - **The host** ([`Streams`]): `forward.open` connects, for the
//!   coordinator's connection, to its own loopback port or to the name it
//!   is given, resolved here and checked against `remote.outbound`; its
//!   streams close with that connection.
//!
//! Flow control. Data from the host's port is read only within the credit
//! the coordinator gives (`forward.ack`) as it passes data on, at most
//! [`WINDOW`] bytes per stream, and travels as bulk records on a lane the
//! connection's writer takes only when nothing else waits, so terminal
//! records and replies never queue behind it. Data to the host's port
//! goes one `forward.write` at a time per stream, answered once queued
//! (at most [`QUEUED`] chunks per stream).

use std::collections::HashMap;
use std::future::Future;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use api::{RpcError, code};
use client::Client;
use prost::Message as _;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, mpsc};
use tokio::task::{AbortHandle, JoinHandle, JoinSet};
use workspace_config::outbound::Outbound;

/// Bytes of a stream's incoming data that may be on the way at once. One
/// stream carries about this much per round trip of the link, so it
/// bounds a single download: 128 KiB, the first value, held one to about
/// 10 MiB/s at 10 ms where plain SSH carried 30 to 40. A host with the
/// smaller value caps the credit it is given, so mixed versions work.
pub const WINDOW: u32 = 2 << 20;
/// The most one read or one `forward.write` carries.
pub const CHUNK: usize = 16 << 10;
/// Chunks queued per stream for the host's port.
pub const QUEUED: usize = 8;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ---- the host's side --------------------------------------------------

/// Stream ids, unique within this daemon.
static STREAM_IDS: AtomicU64 = AtomicU64::new(0);

struct Stream {
    credit: Arc<Semaphore>,
    to_port: mpsc::Sender<(Vec<u8>, bool)>,
    tasks: [AbortHandle; 2],
}

/// `remote.outbound` as last read, shared with every connection.
pub type OutboundRule = Arc<std::sync::RwLock<Outbound>>;

/// How long a connection to a name may take.
const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

/// One connection's streams from this host: to its loopback ports, and
/// to what `remote.outbound` permits.
pub struct Streams {
    /// The connection's lowest lane: encoded `Bulk` records.
    lane: mpsc::Sender<Vec<u8>>,
    open: Mutex<HashMap<u64, Stream>>,
    outbound: OutboundRule,
}

fn gone(stream: u64) -> RpcError {
    RpcError::new(code::NOT_FOUND, format!("no forward stream {stream}"))
}

impl Streams {
    pub fn new(lane: mpsc::Sender<Vec<u8>>, outbound: OutboundRule) -> Streams {
        Streams {
            lane,
            open: Mutex::default(),
            outbound,
        }
    }

    /// Connect to `port` on this host's loopback (127.0.0.1, else ::1),
    /// or with a `host` to that name, as `remote.outbound` allows.
    pub async fn open(&self, p: api::ForwardOpen) -> Result<api::ForwardStream, RpcError> {
        let port = u16::try_from(p.port)
            .ok()
            .filter(|p| *p != 0)
            .ok_or_else(|| RpcError::new(code::INVALID_PARAMS, "a port from 1 to 65535"))?;
        let tcp = match p.host.as_deref() {
            Some(name) => self.connect_named(name, port).await?,
            None => match TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await {
                Ok(s) => s,
                Err(e4) => TcpStream::connect((Ipv6Addr::LOCALHOST, port))
                    .await
                    .map_err(|_| {
                        RpcError::new(
                            code::UNAVAILABLE,
                            format!("nothing answers on port {port} of this host's loopback: {e4}"),
                        )
                    })?,
            },
        };
        let _ = tcp.set_nodelay(true);
        let id = STREAM_IDS.fetch_add(1, Ordering::Relaxed) + 1;
        let (rd, wr) = tcp.into_split();
        let credit = Arc::new(Semaphore::new(0));
        let (to_port, rx) = mpsc::channel(QUEUED);
        let read = tokio::spawn(from_port(id, rd, credit.clone(), self.lane.clone()));
        let write = tokio::spawn(into_port(wr, rx));
        lock(&self.open).insert(
            id,
            Stream {
                credit,
                to_port,
                tasks: [read.abort_handle(), write.abort_handle()],
            },
        );
        Ok(api::ForwardStream { stream: id })
    }

    /// Resolve `name` here and connect to the first of its addresses that
    /// `remote.outbound` permits and that answers. The rule is asked about
    /// each resolved address, so a name cannot lead where it would refuse.
    async fn connect_named(&self, name: &str, port: u16) -> Result<TcpStream, RpcError> {
        let name = name
            .strip_prefix('[')
            .and_then(|n| n.strip_suffix(']'))
            .unwrap_or(name);
        let rule = self
            .outbound
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let found: Vec<SocketAddr> = tokio::net::lookup_host((name, port))
            .await
            .map_err(|e| {
                RpcError::new(
                    code::UNAVAILABLE,
                    format!("this host cannot find `{name}`: {e}"),
                )
            })?
            .collect();
        let mut last = None;
        let mut any = false;
        for addr in found {
            if !rule.permits(name, addr.ip(), port) {
                continue;
            }
            any = true;
            let permitted = addr;
            match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(permitted)).await {
                Ok(Ok(tcp)) => return Ok(tcp),
                Ok(Err(e)) => last = Some(e.to_string()),
                Err(_) => last = Some("timed out".to_owned()),
            }
        }
        if !any {
            return Err(RpcError::new(
                code::FORBIDDEN,
                format!(
                    "this host's remote.outbound ({}) does not allow {name}:{port}",
                    rule.describe()
                ),
            ));
        }
        Err(RpcError::new(
            code::UNAVAILABLE,
            format!(
                "{name}:{port} did not answer this host: {}",
                last.unwrap_or_default()
            ),
        ))
    }

    /// Queue bytes for the port; waits while [`QUEUED`] chunks are waiting.
    pub async fn write(&self, p: api::ForwardData) -> Result<api::Empty, RpcError> {
        if p.data.len() > CHUNK {
            return Err(RpcError::new(
                code::INVALID_PARAMS,
                format!("at most {CHUNK} bytes per forward.write"),
            ));
        }
        let tx = lock(&self.open)
            .get(&p.stream)
            .map(|s| s.to_port.clone())
            .ok_or_else(|| gone(p.stream))?;
        tx.send((p.data, p.eof))
            .await
            .map_err(|_| RpcError::new(code::UNAVAILABLE, "the port closed the connection"))?;
        Ok(api::Empty {})
    }

    /// More credit for the stream's incoming data, never beyond [`WINDOW`].
    pub fn ack(&self, p: api::ForwardAck) -> Result<api::Empty, RpcError> {
        let open = lock(&self.open);
        let s = open.get(&p.stream).ok_or_else(|| gone(p.stream))?;
        let room = (WINDOW as usize).saturating_sub(s.credit.available_permits());
        s.credit.add_permits((p.bytes as usize).min(room));
        Ok(api::Empty {})
    }

    pub fn close(&self, p: api::ForwardStream) -> Result<api::Empty, RpcError> {
        let s = lock(&self.open)
            .remove(&p.stream)
            .ok_or_else(|| gone(p.stream))?;
        s.tasks.iter().for_each(AbortHandle::abort);
        Ok(api::Empty {})
    }

    /// The connection closed: every stream goes with it.
    pub fn close_all(&self) {
        for (_, s) in lock(&self.open).drain() {
            s.tasks.iter().for_each(AbortHandle::abort);
        }
    }
}

impl Drop for Streams {
    fn drop(&mut self) {
        self.close_all();
    }
}

/// Encode `d` as a `forward.data` bulk record and put it on the lane.
async fn send(lane: &mpsc::Sender<Vec<u8>>, d: api::ForwardData) -> bool {
    let bulk = wire::Bulk {
        stream: d.stream,
        topic: api::topic::FORWARD_DATA.into(),
        data: d.encode_to_vec(),
    };
    lane.send(bulk.encode_to_vec()).await.is_ok()
}

/// Read the port within the coordinator's credit, until it ends.
async fn from_port(
    stream: u64,
    mut rd: OwnedReadHalf,
    credit: Arc<Semaphore>,
    lane: mpsc::Sender<Vec<u8>>,
) {
    let mut buf = vec![0u8; CHUNK];
    let error = loop {
        let Ok(first) = credit.acquire().await else {
            return;
        };
        first.forget();
        let extra = credit.available_permits().min(CHUNK - 1);
        if let Ok(p) = credit.try_acquire_many(extra as u32) {
            p.forget();
        }
        let n = 1 + extra;
        match rd.read(&mut buf[..n]).await {
            Ok(0) => break None,
            Ok(k) => {
                credit.add_permits(n - k);
                let d = api::ForwardData {
                    stream,
                    data: buf[..k].to_vec(),
                    ..api::ForwardData::default()
                };
                if !send(&lane, d).await {
                    return;
                }
            }
            Err(e) => break Some(e.to_string()),
        }
    };
    let end = api::ForwardData {
        stream,
        eof: true,
        error,
        ..api::ForwardData::default()
    };
    let _ = send(&lane, end).await;
}

/// Write what the coordinator sends into the port; `eof` ends its input.
async fn into_port(mut wr: OwnedWriteHalf, mut rx: mpsc::Receiver<(Vec<u8>, bool)>) {
    while let Some((data, eof)) = rx.recv().await {
        if wr.write_all(&data).await.is_err() {
            return;
        }
        if eof {
            let _ = wr.shutdown().await;
            return;
        }
    }
}

// ---- the coordinator's side -------------------------------------------

/// A stream opened on a host's link: its data arrives on `data`, routed
/// there by the link's reader (and closed when the link ends).
pub struct Link {
    pub client: Arc<Client>,
    pub stream: u64,
    pub data: mpsc::UnboundedReceiver<api::ForwardData>,
}

/// Where on the host a stream goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// A port on the host's own loopback.
    Loopback(u16),
    /// A name or address the host resolves, and a port.
    Named(String, u16),
}

/// Why a stream could not be opened: the host refused the target
/// (`remote.outbound`), or it could not be reached.
#[derive(Debug)]
pub struct OpenError {
    pub refused: bool,
    pub why: String,
}

/// Opens a stream to a target on the host's current link.
pub type Opener = Arc<
    dyn Fn(Target) -> Pin<Box<dyn Future<Output = Result<Link, OpenError>> + Send>> + Send + Sync,
>;

/// The key of a host's proxy among its listeners: no forward has port 0.
const PROXY: u16 = 0;

/// The user name a proxy's requests give with its secret.
pub const PROXY_USER: &str = "dreamer";

struct Listener {
    local_port: u16,
    holds: usize,
    task: JoinHandle<()>,
    /// A proxy's secret.
    secret: Option<Arc<str>>,
}

struct Hold {
    key: (String, u16),
    conn: u64,
}

#[derive(Default)]
struct Holds {
    next: u64,
    listeners: HashMap<(String, u16), Listener>,
    holds: HashMap<u64, Hold>,
}

impl Holds {
    /// A new hold of the listener at `key`: its id, the local port, and a
    /// proxy's secret.
    fn add(&mut self, key: (String, u16), conn: u64) -> (u64, u32, Option<Arc<str>>) {
        let l = self
            .listeners
            .get_mut(&key)
            .expect("a listener for the hold");
        l.holds += 1;
        let (local_port, secret) = (u32::from(l.local_port), l.secret.clone());
        self.next += 1;
        self.holds.insert(self.next, Hold { key, conn });
        (self.next, local_port, secret)
    }

    /// Drop hold `id`. With the last hold of a port its listener task is
    /// aborted and returned: the port is closed once that task has ended.
    fn remove(&mut self, id: u64) -> Option<JoinHandle<()>> {
        let h = self.holds.remove(&id)?;
        let l = self.listeners.get_mut(&h.key)?;
        l.holds -= 1;
        if l.holds > 0 {
            return None;
        }
        let l = self.listeners.remove(&h.key)?;
        l.task.abort();
        crate::log::info(match h.key.1 {
            PROXY => format!(
                "proxy: closed 127.0.0.1:{} through `{}`",
                l.local_port, h.key.0
            ),
            port => format!(
                "forward: closed 127.0.0.1:{} to `{}` port {port}",
                l.local_port, h.key.0
            ),
        });
        Some(l.task)
    }
}

/// The coordinator's forwards: loopback listeners, by host and port.
#[derive(Default)]
pub struct Forwards {
    inner: Mutex<Holds>,
}

impl std::fmt::Debug for Forwards {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Forwards").finish_non_exhaustive()
    }
}

impl Forwards {
    /// Hold a forward to `port` on host `name` for connection `conn`,
    /// starting its listener if it has none.
    pub async fn hold(
        &self,
        name: &str,
        port: u16,
        conn: u64,
        open: Opener,
    ) -> Result<api::HostForwarded, RpcError> {
        let (forward, local_port, _) = self.listen(name, port, conn, open).await?;
        Ok(api::HostForwarded {
            forward,
            local_port,
        })
    }

    /// Hold the proxy through host `name` for connection `conn`, starting
    /// its listener (and making its secret) if it has none.
    pub async fn hold_proxy(
        &self,
        name: &str,
        conn: u64,
        open: Opener,
    ) -> Result<api::HostProxied, RpcError> {
        let (forward, local_port, secret) = self.listen(name, PROXY, conn, open).await?;
        Ok(api::HostProxied {
            forward,
            local_port,
            user: PROXY_USER.to_owned(),
            secret: secret.map(|s| s.to_string()).unwrap_or_default(),
        })
    }

    async fn listen(
        &self,
        name: &str,
        port: u16,
        conn: u64,
        open: Opener,
    ) -> Result<(u64, u32, Option<Arc<str>>), RpcError> {
        let key = (name.to_owned(), port);
        {
            let mut h = lock(&self.inner);
            if h.listeners.contains_key(&key) {
                return Ok(h.add(key, conn));
            }
        }
        let secret = match port {
            PROXY => Some(Arc::<str>::from(new_secret()?)),
            _ => None,
        };
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|e| RpcError::new(code::INTERNAL, format!("no loopback port: {e}")))?;
        let local_port = listener
            .local_addr()
            .map_err(|e| RpcError::new(code::INTERNAL, e.to_string()))?
            .port();
        let mut h = lock(&self.inner);
        // Another hold may have started one meanwhile: share it.
        if !h.listeners.contains_key(&key) {
            crate::log::info(match port {
                PROXY => format!("proxy: 127.0.0.1:{local_port} through `{name}`"),
                _ => format!("forward: 127.0.0.1:{local_port} to `{name}` port {port}"),
            });
            let task = tokio::spawn(accept(listener, open, port, secret.clone()));
            h.listeners.insert(
                key.clone(),
                Listener {
                    local_port,
                    holds: 0,
                    task,
                    secret,
                },
            );
        }
        Ok(h.add(key, conn))
    }

    /// Give up hold `id` of connection `conn`. Returns once the port is
    /// closed, when this was its last hold.
    pub async fn release(&self, id: u64, conn: u64) -> Result<(), RpcError> {
        let closing = {
            let mut h = lock(&self.inner);
            if h.holds.get(&id).is_none_or(|x| x.conn != conn) {
                return Err(RpcError::new(
                    code::NOT_FOUND,
                    format!("this connection holds no forward {id}"),
                ));
            }
            h.remove(id)
        };
        if let Some(task) = closing {
            // Aborted: ends with a cancellation error once the listener
            // is dropped.
            let _ = task.await;
        }
        Ok(())
    }

    /// Connection `conn` closed: its holds go.
    pub fn drop_conn(&self, conn: u64) {
        let mut h = lock(&self.inner);
        let ids: Vec<u64> = h
            .holds
            .iter()
            .filter(|(_, x)| x.conn == conn)
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            h.remove(id);
        }
    }
}

/// Accept on the listener until its last hold goes (the task is aborted,
/// and with it every connection through it).
async fn accept(listener: TcpListener, open: Opener, port: u16, secret: Option<Arc<str>>) {
    // What a proxy's requests must say in `Proxy-Authorization`.
    let expected =
        secret.map(|s| format!("Basic {}", base64(format!("{PROXY_USER}:{s}").as_bytes())));
    let mut pipes = JoinSet::new();
    loop {
        tokio::select! {
            a = listener.accept() => match a {
                Ok((tcp, _)) => {
                    let open = open.clone();
                    let expected = expected.clone();
                    pipes.spawn(async move {
                        match expected {
                            Some(expected) => proxied(tcp, open, &expected).await,
                            None => match open(Target::Loopback(port)).await {
                                Ok(link) => pipe(tcp, link, Vec::new()).await,
                                Err(e) => crate::log::warn(format!("forward: {}", e.why)),
                            },
                        }
                    });
                }
                Err(_) => tokio::time::sleep(std::time::Duration::from_millis(50)).await,
            },
            Some(_) = pipes.join_next(), if !pipes.is_empty() => {}
        }
    }
}

async fn call(client: &Client, r: api::Request) -> bool {
    client.call(r).await.is_ok()
}

/// A stream's other end, closed on the host however the pipe ends (also
/// when it is aborted with its listener), and the task sending to it.
struct Open {
    client: Arc<Client>,
    stream: u64,
    up: Option<JoinHandle<()>>,
}

impl Drop for Open {
    fn drop(&mut self) {
        if let Some(up) = &self.up {
            up.abort();
        }
        let (client, stream) = (self.client.clone(), self.stream);
        tokio::spawn(async move {
            call(
                &client,
                api::Request::ForwardClose(api::ForwardStream { stream }),
            )
            .await
        });
    }
}

/// A random secret for a proxy: 32 bytes from the system, as hex. There
/// is no fallback: without them there is no proxy.
fn new_secret() -> Result<String, RpcError> {
    use std::io::Read as _;
    let mut b = [0u8; 32];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .map_err(|e| RpcError::new(code::INTERNAL, format!("no random bytes for a proxy: {e}")))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// Standard base64, padded.
fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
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
    out
}

/// Whether two strings are equal, in time that depends only on their
/// lengths.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// The most a proxy request's head may be.
const HEAD_MAX: usize = 16 << 10;
/// How long a proxy request's head may take to arrive.
const HEAD_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// A proxy request's head, parsed: where it goes, and what to send there
/// first.
#[derive(Debug, PartialEq, Eq)]
enum Asked {
    /// `CONNECT host:port`: a tunnel; `first` is what followed the head.
    Tunnel {
        host: String,
        port: u16,
        first: Vec<u8>,
    },
    /// `GET http://host/path`: the request, rewritten for the origin.
    Plain {
        host: String,
        port: u16,
        first: Vec<u8>,
    },
}

/// Parse a proxy request's head (`head` ends with the blank line; `rest`
/// is what was read after it). `Err` is the status line to answer with.
fn parse_head(head: &str, rest: &[u8], expected: &str) -> Result<Asked, &'static str> {
    const BAD: &str = "400 Bad Request";
    let mut lines = head.split("\r\n");
    let mut request = lines.next().unwrap_or_default().split(' ');
    let (Some(method), Some(target), Some(version), None) = (
        request.next(),
        request.next(),
        request.next(),
        request.next(),
    ) else {
        return Err(BAD);
    };
    if !version.starts_with("HTTP/1.") {
        return Err(BAD);
    }
    let headers: Vec<(&str, &str)> = lines
        .filter(|l| !l.is_empty())
        .map(|l| l.split_once(':').map(|(n, v)| (n.trim(), v.trim())))
        .collect::<Option<_>>()
        .ok_or(BAD)?;
    let authorized = headers
        .iter()
        .any(|(n, v)| n.eq_ignore_ascii_case("proxy-authorization") && same(v, expected));
    if !authorized {
        return Err("407 Proxy Authentication Required");
    }
    let split = |authority: &str, default: Option<u16>| -> Option<(String, u16)> {
        // `[v6]:port`, `host:port`, or `host`.
        let (host, port) = match authority.strip_prefix('[') {
            Some(v6) => {
                let (host, after) = v6.split_once(']')?;
                (host, after.strip_prefix(':'))
            }
            None => match authority.rsplit_once(':') {
                Some((h, p)) => (h, Some(p)),
                None => (authority, None),
            },
        };
        let port = match port {
            Some(p) => p.parse::<u16>().ok().filter(|p| *p != 0)?,
            None => default?,
        };
        (!host.is_empty()).then(|| (host.to_owned(), port))
    };
    if method.eq_ignore_ascii_case("CONNECT") {
        let (host, port) = split(target, None).ok_or(BAD)?;
        return Ok(Asked::Tunnel {
            host,
            port,
            first: rest.to_vec(),
        });
    }
    // Absolute-form, for plain http only: the origin gets origin-form,
    // without the proxy's own headers, and is asked to close after this
    // response, so the next request (perhaps for another site) comes on a
    // new connection and is checked again.
    let after = target
        .get(..7)
        .filter(|s| s.eq_ignore_ascii_case("http://"))
        .map(|_| &target[7..])
        .ok_or(BAD)?;
    let (authority, path) = match after.find(['/', '?']) {
        Some(at) => (&after[..at], &after[at..]),
        None => (after, "/"),
    };
    let authority = authority.rsplit_once('@').map_or(authority, |(_, a)| a);
    let (host, port) = split(authority, Some(80)).ok_or(BAD)?;
    let slash = if path.starts_with('?') { "/" } else { "" };
    let mut first = format!("{method} {slash}{path} {version}\r\n");
    for (n, v) in headers {
        let hop = [
            "proxy-authorization",
            "proxy-connection",
            "connection",
            "keep-alive",
        ]
        .iter()
        .any(|h| n.eq_ignore_ascii_case(h));
        if !hop {
            first.push_str(&format!("{n}: {v}\r\n"));
        }
    }
    first.push_str("Connection: close\r\n\r\n");
    let mut first = first.into_bytes();
    first.extend_from_slice(rest);
    Ok(Asked::Plain { host, port, first })
}

/// Answer a proxy request that goes no further.
async fn refuse(tcp: &mut TcpStream, status: &str, why: &str) {
    let challenge = if status.starts_with("407") {
        "Proxy-Authenticate: Basic realm=\"dreamer\"\r\n"
    } else {
        ""
    };
    let body = format!("{why}\n");
    let _ = tcp
        .write_all(
            format!(
                "HTTP/1.1 {status}\r\n{challenge}Content-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .as_bytes(),
        )
        .await;
    let _ = tcp.shutdown().await;
}

/// One connection to a host's proxy: read the request's head, require the
/// secret, open the stream on the host, and carry the rest.
async fn proxied(mut tcp: TcpStream, open: Opener, expected: &str) {
    let mut buf = Vec::with_capacity(1024);
    let read = async {
        let mut chunk = [0u8; 2048];
        loop {
            if let Some(at) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                return Some(at + 4);
            }
            if buf.len() >= HEAD_MAX {
                return None;
            }
            match tcp.read(&mut chunk).await {
                Ok(0) | Err(_) => return None,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
            }
        }
    };
    let Ok(Some(end)) = tokio::time::timeout(HEAD_TIMEOUT, read).await else {
        return;
    };
    let Ok(head) = std::str::from_utf8(&buf[..end]) else {
        return refuse(&mut tcp, "400 Bad Request", "the request did not read").await;
    };
    let asked = match parse_head(head, &buf[end..], expected) {
        Ok(a) => a,
        Err(status) => {
            let why = if status.starts_with("407") {
                "this proxy is for Dreamer's own pages"
            } else {
                "the request did not read as a proxy request"
            };
            return refuse(&mut tcp, status, why).await;
        }
    };
    let (host, port, first, tunnel) = match asked {
        Asked::Tunnel { host, port, first } => (host, port, first, true),
        Asked::Plain { host, port, first } => (host, port, first, false),
    };
    match open(Target::Named(host, port)).await {
        Ok(link) => {
            if tunnel
                && tcp
                    .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                    .await
                    .is_err()
            {
                return;
            }
            pipe(tcp, link, first).await;
        }
        Err(e) if e.refused => refuse(&mut tcp, "403 Forbidden", &e.why).await,
        Err(e) => refuse(&mut tcp, "502 Bad Gateway", &e.why).await,
    }
}

/// Carry one local connection over its stream until both directions end,
/// or either side fails. `first` goes to the host before anything read.
async fn pipe(tcp: TcpStream, link: Link, first: Vec<u8>) {
    let Link {
        client,
        stream,
        mut data,
    } = link;
    let mut open = Open {
        client: client.clone(),
        stream,
        up: None,
    };
    let ack = |bytes: u32| api::Request::ForwardAck(api::ForwardAck { stream, bytes });
    if !call(&client, ack(WINDOW)).await {
        return;
    }
    let _ = tcp.set_nodelay(true);
    let (mut rd, mut wr) = tcp.into_split();
    let up_client = client.clone();
    let up = open.up.insert(tokio::spawn(async move {
        for part in first.chunks(CHUNK) {
            let w = api::ForwardData {
                stream,
                data: part.to_vec(),
                eof: false,
                error: None,
            };
            if !call(&up_client, api::Request::ForwardWrite(w)).await {
                return;
            }
        }
        let mut buf = vec![0u8; CHUNK];
        loop {
            let (data, eof) = match rd.read(&mut buf).await {
                Ok(0) | Err(_) => (Vec::new(), true),
                Ok(n) => (buf[..n].to_vec(), false),
            };
            let w = api::ForwardData {
                stream,
                data,
                eof,
                error: None,
            };
            if !call(&up_client, api::Request::ForwardWrite(w)).await || eof {
                return;
            }
        }
    }));
    let mut owed = 0u32;
    let finished = loop {
        let Some(d) = data.recv().await else {
            break false;
        };
        if !d.data.is_empty() {
            if wr.write_all(&d.data).await.is_err() {
                break false;
            }
            owed += d.data.len() as u32;
            if owed >= WINDOW / 4 {
                let (c, r) = (client.clone(), ack(owed));
                tokio::spawn(async move { call(&c, r).await });
                owed = 0;
            }
        }
        if d.eof {
            let _ = wr.shutdown().await;
            break true;
        }
    };
    if finished {
        let _ = up.await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXPECTED: &str = "Basic ZHJlYW1lcjpzM2NyZXQ=";

    #[test]
    fn base64_is_the_standard_one() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"dreamer:s3cret"), &EXPECTED[6..]);
    }

    #[test]
    fn a_request_without_the_secret_is_challenged_whatever_it_asks() {
        for head in [
            "CONNECT example.org:443 HTTP/1.1\r\nHost: example.org:443\r\n\r\n",
            "CONNECT example.org:443 HTTP/1.1\r\nProxy-Authorization: Basic ZHJlYW1lcjp3cm9uZw==\r\n\r\n",
            "GET http://example.org/ HTTP/1.1\r\nProxy-Authorization: Bearer x\r\n\r\n",
        ] {
            assert_eq!(
                parse_head(head, b"", EXPECTED),
                Err("407 Proxy Authentication Required"),
                "{head}"
            );
        }
        assert!(same("abc", "abc") && !same("abc", "abd") && !same("abc", "abcd"));
    }

    #[test]
    fn connect_names_the_tunnel_and_keeps_what_followed() {
        let head =
            format!("CONNECT [fd00::7]:8443 HTTP/1.1\r\nproxy-authorization: {EXPECTED}\r\n\r\n");
        assert_eq!(
            parse_head(&head, b"\x16\x03", EXPECTED),
            Ok(Asked::Tunnel {
                host: "fd00::7".into(),
                port: 8443,
                first: vec![0x16, 0x03],
            })
        );
        for bad in [
            "CONNECT example.org HTTP/1.1",
            "CONNECT :443 HTTP/1.1",
            "CONNECT a:0 HTTP/1.1",
            "CONNECT a:1 HTTP/2",
        ] {
            let head = format!("{bad}\r\nProxy-Authorization: {EXPECTED}\r\n\r\n");
            assert_eq!(
                parse_head(&head, b"", EXPECTED),
                Err("400 Bad Request"),
                "{bad}"
            );
        }
    }

    #[test]
    fn a_plain_request_is_rewritten_for_the_origin_without_the_proxys_headers() {
        let head = format!(
            "POST http://user@wiki.corp.example:8080/a/b?c=d HTTP/1.1\r\nHost: wiki.corp.example:8080\r\nProxy-Authorization: {EXPECTED}\r\nProxy-Connection: keep-alive\r\nConnection: keep-alive\r\nContent-Length: 2\r\n\r\n"
        );
        let Ok(Asked::Plain { host, port, first }) = parse_head(&head, b"hi", EXPECTED) else {
            panic!("not a plain request");
        };
        assert_eq!((host.as_str(), port), ("wiki.corp.example", 8080));
        assert_eq!(
            String::from_utf8(first).expect("text"),
            "POST /a/b?c=d HTTP/1.1\r\nHost: wiki.corp.example:8080\r\nContent-Length: 2\r\nConnection: close\r\n\r\nhi"
        );
        // No path, and a query with no path.
        for (target, line) in [
            ("http://example.org", "GET / HTTP/1.1"),
            ("HTTP://example.org?x=1", "GET /?x=1 HTTP/1.1"),
        ] {
            let head = format!("GET {target} HTTP/1.1\r\nProxy-Authorization: {EXPECTED}\r\n\r\n");
            let Ok(Asked::Plain { host, port, first }) = parse_head(&head, b"", EXPECTED) else {
                panic!("{target}");
            };
            assert_eq!((host.as_str(), port), ("example.org", 80));
            assert!(
                String::from_utf8(first).expect("text").starts_with(line),
                "{target}"
            );
        }
        // Origin-form and other schemes are not proxy requests.
        for target in ["/index.html", "ftp://example.org/", "https://example.org/"] {
            let head = format!("GET {target} HTTP/1.1\r\nProxy-Authorization: {EXPECTED}\r\n\r\n");
            assert_eq!(
                parse_head(&head, b"", EXPECTED),
                Err("400 Bad Request"),
                "{target}"
            );
        }
    }
}
