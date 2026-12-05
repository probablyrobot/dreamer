//! How the page of a web pane in a connected host's session is reached,
//! and the hold that keeps it reachable: the proxy through the host
//! (`hosts.proxy`) when the host's profile says its pages load through
//! it, otherwise a forward to the page's port on the host's loopback
//! (`hosts.forward`), otherwise nothing. A hold is the connection it was
//! made on, kept by this value's own thread; dropping the value closes
//! that connection, and the daemon closes the listener once nothing holds
//! it.

use std::path::PathBuf;

use api::{Request, Response};

/// What keeps a route. Drop it to let go.
#[derive(Debug)]
pub struct Held {
    _stop: async_channel::Sender<()>,
}

/// How a page in a host's session loads.
#[derive(Clone, PartialEq, Eq)]
pub enum Route {
    /// Every request through the host: the proxy's port on this machine's
    /// 127.0.0.1, and the user and secret each request needs.
    Proxy {
        port: u16,
        user: String,
        secret: String,
    },
    /// The page's port on the host's loopback, at this port on this
    /// machine's 127.0.0.1.
    Port(u16),
    /// From this machine.
    Direct,
}

impl std::fmt::Debug for Route {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // Never the secret.
            Route::Proxy { port, .. } => write!(f, "Proxy({port})"),
            Route::Port(p) => write!(f, "Port({p})"),
            Route::Direct => f.write_str("Direct"),
        }
    }
}

/// Find out how a page in host `host`'s session loads, asking the daemon
/// at `socket`, and hold what it needs. `port` is the page's port when it
/// is on the host's loopback. The receiver gets the route, or why there is
/// none: the page must not load then.
pub fn hold(
    socket: PathBuf,
    host: String,
    port: Option<u16>,
) -> std::io::Result<(Held, async_channel::Receiver<Result<Route, String>>)> {
    let (stop, stopped) = async_channel::bounded::<()>(1);
    let (tx, rx) = async_channel::bounded(1);
    std::thread::Builder::new()
        .name("dreamer-forward".into())
        .spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                let _ = tx.try_send(Err("no runtime".into()));
                return;
            };
            rt.block_on(async move {
                let c = match client::Client::connect(&socket, "gui").await {
                    Ok(c) => c,
                    Err(e) => {
                        let _ = tx.try_send(Err(e.to_string()));
                        return;
                    }
                };
                let got = route(&c, host, port).await;
                let held = !matches!(got, Ok(Route::Direct) | Err(_));
                let _ = tx.try_send(got);
                if held {
                    // Held until the value goes.
                    let _ = stopped.recv().await;
                }
            });
        })?;
    Ok((Held { _stop: stop }, rx))
}

async fn route(c: &client::Client, host: String, port: Option<u16>) -> Result<Route, String> {
    // The daemon says whether the host's pages load through it: asked
    // each time, never assumed, so a page of such a host is never loaded
    // from this machine.
    let through = match c.call(Request::HostsList(api::Empty {})).await {
        Ok(Response::HostsList(l)) => l
            .hosts
            .iter()
            .find(|h| h.name == host)
            .map(|h| h.pages_through_host)
            .ok_or_else(|| format!("the daemon knows no host named `{host}`"))?,
        Ok(_) => return Err("a reply to another method".into()),
        Err(e) => return Err(e.to_string()),
    };
    if through {
        return match c
            .call(Request::HostsProxy(api::HostProxy { name: host }))
            .await
        {
            Ok(Response::HostsProxy(p)) => Ok(Route::Proxy {
                port: u16::try_from(p.local_port).map_err(|e| e.to_string())?,
                user: p.user,
                secret: p.secret,
            }),
            Ok(_) => Err("a reply to another method".into()),
            Err(e) => Err(e.to_string()),
        };
    }
    let Some(port) = port else {
        return Ok(Route::Direct);
    };
    let asked = Request::HostsForward(api::HostForward {
        name: host,
        port: u32::from(port),
    });
    match c.call(asked).await {
        Ok(Response::HostsForward(f)) => u16::try_from(f.local_port)
            .map(Route::Port)
            .map_err(|e| e.to_string()),
        Ok(_) => Err("a reply to another method".into()),
        Err(e) => Err(e.to_string()),
    }
}
