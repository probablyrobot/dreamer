//! What a connection may do: its grant, checked by the daemon
//! before every request. The user's own clients hold the owner grant;
//! registered pane apps hold a narrow one. Nothing a client sends (and no
//! terminal output, manifest, or model response) can widen a grant: only
//! the daemon assigns them.

use api::{Request, RpcError, code};

/// What a request touches, for the pane scope.
#[derive(Debug, PartialEq, Eq)]
enum Targets {
    /// Only metadata, or the caller's own state.
    Nothing,
    /// These panes.
    Panes(Vec<u32>),
    /// Every pane, a window or session, another host, or the daemon itself.
    Everything,
}

fn targets(r: &Request) -> Targets {
    use api::action::Kind;
    match r {
        Request::TerminalRead(p) => Targets::Panes(vec![p.pane]),
        Request::TerminalSubscribe(p) => Targets::Panes(vec![p.pane]),
        Request::TerminalInput(p) => Targets::Panes(vec![p.pane]),
        Request::TerminalSetTier(p) => Targets::Panes(vec![p.pane]),
        Request::TerminalWatch(p) => Targets::Panes(vec![p.pane]),
        Request::TerminalRun(p) => match p.split {
            Some(pane) => Targets::Panes(vec![pane]),
            // A run without a pane to split gets a window of its own.
            None => Targets::Everything,
        },
        Request::LeasesAcquire(p) => Targets::Panes(vec![p.pane]),
        Request::TerminalQuery(p) if p.panes.is_empty() || !p.hosts.is_empty() => {
            Targets::Everything
        }
        Request::TerminalQuery(p) => Targets::Panes(p.panes.clone()),
        Request::DecorationsList(p) => Targets::Panes(vec![p.pane]),
        // Command lines can hold anything: every process needs every pane.
        Request::ProcessesList(p) if p.panes.is_empty() => Targets::Everything,
        Request::AgentsRuns(_) => Targets::Everything,
        Request::ProcessesList(p) => Targets::Panes(p.panes.clone()),
        // A job gets a window of its own; cancelling signals a process.
        Request::JobsStart(_) | Request::JobsCancel(_) => Targets::Everything,
        // An app beside a pane splits it; else it gets a window of its own.
        Request::AppsLaunch(p) => match p.split {
            Some(pane) => Targets::Panes(vec![pane]),
            None => Targets::Everything,
        },
        // A page beside a pane splits it; else it gets a window of its own.
        Request::WebOpen(p) => match p.pane.or(p.into) {
            Some(pane) => Targets::Panes(vec![pane]),
            None => Targets::Everything,
        },
        Request::WebNavigate(p) => Targets::Panes(vec![p.pane]),
        Request::WebRead(p) => Targets::Panes(vec![p.pane]),
        Request::WebUsage(p) => Targets::Panes(vec![p.pane]),
        Request::WebScreenshot(p) => Targets::Panes(vec![p.pane]),
        Request::WebClick(p) => Targets::Panes(vec![p.pane]),
        Request::WebType(p) => Targets::Panes(vec![p.pane]),
        Request::AppsTree(p) => Targets::Panes(vec![p.pane]),
        // A view pane beside a pane splits it; else it gets a window.
        Request::AppsOpenView(p) => match p.beside {
            Some(pane) => Targets::Panes(vec![pane]),
            None => Targets::Everything,
        },
        Request::AppsCapture(p) => Targets::Panes(vec![p.pane]),
        // A collector reads its panes for as long as it runs; one that
        // names only listed panes needs those, any other every pane.
        Request::CollectCreate(p) => match &p.from {
            Some(f)
                if !f.all
                    && f.session.is_none()
                    && f.window.is_none()
                    && f.command.is_none()
                    && !f.panes.is_empty() =>
            {
                Targets::Panes(f.panes.clone())
            }
            _ => Targets::Everything,
        },
        // A query that names panes returns rows from those panes only, so
        // it needs just them. Any other may return rows from every pane a
        // collector covers.
        Request::CollectQuery(q) if !q.panes.is_empty() => Targets::Panes(q.panes.clone()),
        Request::CollectList(_) | Request::CollectQuery(_) | Request::CollectStop(_) => {
            Targets::Everything
        }
        Request::TapsSubscribe(p) if p.every_pane => Targets::Everything,
        Request::TapsSubscribe(p) => Targets::Panes(p.panes.clone()),
        Request::ActionsSubmit(s) => match s.action.as_ref().and_then(|a| a.kind.as_ref()) {
            Some(Kind::SplitPane(a)) => Targets::Panes(vec![a.pane]),
            Some(Kind::ResizePane(a)) => Targets::Panes(vec![a.pane]),
            Some(Kind::SelectPane(a)) => Targets::Panes(vec![a.pane]),
            Some(Kind::ZoomPane(a)) => Targets::Panes(vec![a.pane]),
            Some(Kind::SendInput(a)) => Targets::Panes(vec![a.pane]),
            Some(Kind::SendKeys(a)) => Targets::Panes(vec![a.pane]),
            Some(Kind::KillPane(a)) => Targets::Panes(vec![a.pane]),
            // Windows and sessions hold panes beyond any pane scope.
            _ => Targets::Everything,
        },
        // A prefix binding is the user's own command: it can act anywhere.
        Request::TerminalMirrors(_)
        | Request::DaemonDiagnostics(_)
        | Request::DaemonSetDiagnostics(_)
        | Request::TmuxPrefixKey(_)
        | Request::AgentsOpen(_)
        | Request::PinsShow(_)
        | Request::PinsHide(_)
        | Request::AppsStart(_)
        | Request::AppsOpenWindow(_)
        | Request::AppsStop(_)
        | Request::AppsRestart(_)
        | Request::DaemonShutdown(_)
        | Request::HostsConnect(_)
        | Request::HostsDisconnect(_)
        | Request::HostsReconnect(_)
        | Request::HostsCall(_)
        | Request::GrantsCall(_)
        | Request::HostsSubscribe(_)
        | Request::HostsWatch(_)
        | Request::HostsInstallPlan(_)
        | Request::HostsInstall(_)
        | Request::HostsUpgrade(_)
        | Request::HostsForward(_)
        | Request::HostsUnforward(_)
        | Request::HostsProxy(_)
        | Request::ForwardOpen(_)
        | Request::ForwardWrite(_)
        | Request::ForwardAck(_)
        | Request::ForwardClose(_) => Targets::Everything,
        _ => Targets::Nothing,
    }
}

/// Whether a call forwarded to a host opens or loads a page at that host's
/// loopback, which the desktop reaches through a forward.
fn opens_loopback(c: &api::HostCall) -> bool {
    let url = match Request::decode(&c.method, &c.payload) {
        Ok(Request::WebOpen(p)) => p.url,
        Ok(Request::WebNavigate(p)) => p.url,
        _ => return false,
    };
    let url = workspace_config::browser::web_address(&url).unwrap_or(url);
    workspace_config::browser::loopback_port(&url).is_some()
}

/// The host a `hosts.call` opens or navigates a page on, if it does.
fn page_on(c: &api::HostCall) -> Option<&str> {
    matches!(
        Request::decode(&c.method, &c.payload),
        Ok(Request::WebOpen(_) | Request::WebNavigate(_))
    )
    .then_some(c.name.as_str())
}

/// The hosts a request names, other than `*` (every live host the grant
/// reaches), and whether it names them in a `hosts` list (terminal.query,
/// agents.runs) rather than as the host a hosts method is for.
fn hosts_named(r: &Request) -> (Vec<&str>, bool) {
    fn listed(hosts: &[String]) -> Vec<&str> {
        hosts
            .iter()
            .map(String::as_str)
            .filter(|h| *h != "*")
            .collect()
    }
    fn one(name: &str) -> (Vec<&str>, bool) {
        (vec![name], false)
    }
    match r {
        Request::TerminalQuery(p) => (listed(&p.hosts), true),
        Request::AgentsRuns(p) => (listed(&p.hosts), true),
        Request::HostsCall(p) => one(&p.name),
        Request::HostsSubscribe(p) => one(&p.name),
        Request::HostsConnect(p) => one(&p.name),
        Request::HostsWatch(p) | Request::HostsDisconnect(p) | Request::HostsReconnect(p) => {
            one(&p.name)
        }
        Request::HostsInstallPlan(p) => one(&p.name),
        Request::HostsInstall(p) => one(&p.name),
        Request::HostsUpgrade(p) => one(&p.name),
        Request::HostsForward(p) => one(&p.name),
        Request::HostsProxy(p) => one(&p.name),
        _ => (Vec::new(), false),
    }
}

/// Whether the hosts `wanted` reaches are among those `current` reaches.
/// A grant made without a host scope reaches every host with the hosts
/// methods it holds, and asks hosts in a `hosts` list only with
/// `hosts.call`.
fn hosts_within(current: &api::Grant, wanted: &api::Grant) -> bool {
    match (&current.hosts, &wanted.hosts) {
        (None, None) => true,
        (None, Some(w)) => {
            (!w.all && w.names.is_empty())
                || Grant(current.clone()).method_allowed(api::method::HOSTS_CALL)
        }
        // Made without a scope, it reaches every host, but only through
        // hosts methods it holds: with none of them it reaches no host.
        (Some(c), None) => {
            let w = Grant(wanted.clone());
            c.all
                || !(wanted
                    .methods
                    .iter()
                    .any(|m| m.starts_with("hosts.") && m != api::method::HOSTS_LIST)
                    || w.method_allowed(api::FORWARD_WEB)
                    || w.method_allowed(api::PROXY_WEB))
        }
        (Some(c), Some(w)) => c.all || (!w.all && w.names.iter().all(|n| c.names.contains(n))),
    }
}

/// The grant a host's daemon checks a forwarded call against: this one's
/// methods, level, and expiry. Pane numbers here mean nothing there, so
/// it names none (every pane stays every pane); and it reaches no host
/// from there.
pub fn for_host(g: &api::Grant) -> api::Grant {
    api::Grant {
        owner: false,
        methods: g.methods.clone(),
        panes: Vec::new(),
        all_panes: g.all_panes,
        expires_unix_ms: g.expires_unix_ms,
        level: g.level,
        hosts: Some(api::HostScope::default()),
    }
}

tokio::task_local! {
    /// The grant of the connection whose request is being answered, set
    /// with [`crate::leases::CALLER`] when that connection is not the
    /// owner.
    pub static CALLER: std::sync::Arc<Grant>;
}

/// The caller of the request being answered when it does not hold the
/// owner grant: its grant and connection. `None` for the owner and for
/// the daemon's own calls. A narrow caller whose grant was not set is
/// refused, so nothing it asks runs with more than its grant.
pub fn narrow_caller() -> Result<Option<(std::sync::Arc<Grant>, u64)>, RpcError> {
    match crate::leases::caller() {
        Some(c) if !c.owner => match CALLER.try_with(Clone::clone) {
            Ok(g) => Ok(Some((g, c.conn))),
            Err(_) => Err(forbidden(
                "this connection's grant is not known to the request".into(),
            )),
        },
        _ => Ok(None),
    }
}

/// Whether the request being answered may ask host `name` through a
/// `hosts` list: always for the owner and the daemon itself.
pub fn caller_asks(name: &str) -> bool {
    match narrow_caller() {
        Ok(None) => true,
        Ok(Some((g, _))) => g.asks(name),
        Err(_) => false,
    }
}

/// Whether `wanted` is within `current`: a connection may give up
/// authority, never gain it. The reason when it is not.
pub fn within(current: &api::Grant, wanted: &api::Grant) -> Result<(), String> {
    if current.owner {
        return Ok(());
    }
    if wanted.owner {
        return Err("the owner grant is not within this connection's grant".into());
    }
    let have = Grant(current.clone());
    if let Some(m) = wanted.methods.iter().find(|m| {
        // `service.*` is within only if the current grant has the whole
        // service too.
        !have.0.methods.contains(m)
            && !(m.ends_with(".*") && have.0.methods.contains(m))
            && !(!m.ends_with(".*") && have.method_allowed(m))
    }) {
        return Err(format!("`{m}` is not in this connection's grant"));
    }
    if wanted.all_panes && !current.all_panes {
        return Err("every pane is not in this connection's grant".into());
    }
    if !current.all_panes
        && let Some(p) = wanted.panes.iter().find(|p| !current.panes.contains(p))
    {
        return Err(format!("pane %{p} is outside this connection's grant"));
    }
    if let Some(t) = current.expires_unix_ms
        && wanted.expires_unix_ms.is_none_or(|w| w > t)
    {
        return Err("the grant cannot outlast the current one".into());
    }
    if !crate::approvals::level_within(current.level, wanted.level) {
        return Err("the act level is above this connection's".into());
    }
    if !hosts_within(current, wanted) {
        return Err("the hosts are not all among those this connection's grant names".into());
    }
    Ok(())
}

/// The one pane a request is about, if it names exactly one.
pub fn single_pane(r: &Request) -> Option<u32> {
    match targets(r) {
        Targets::Panes(p) if p.len() == 1 => Some(p[0]),
        _ => None,
    }
}

fn forbidden(why: String) -> RpcError {
    RpcError::new(code::FORBIDDEN, why)
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// A connection's grant.
#[derive(Debug, Clone, PartialEq)]
pub struct Grant(pub api::Grant);

impl Grant {
    /// Everything: the user's own clients on the owner-only socket.
    pub fn owner() -> Grant {
        Grant(api::Grant {
            owner: true,
            ..api::Grant::default()
        })
    }

    pub fn method_allowed(&self, method: &str) -> bool {
        // A lease is how automation sends input: whoever may send input
        // may hold one.
        if method == api::method::LEASES_ACQUIRE || method == api::method::LEASES_RELEASE {
            return self.method_allowed(api::method::TERMINAL_INPUT)
                || self.method_allowed(api::method::ACTIONS_SUBMIT);
        }
        // Reading and driving pages is one capability, never a method
        // listed by name.
        if api::INSPECT_METHODS.contains(&method) {
            return self.method_allowed(api::INSPECT_WEB);
        }
        // So is reaching a host's loopback ports.
        // Giving a hold back is allowed to whoever could take one.
        if method == api::method::HOSTS_FORWARD {
            return self.method_allowed(api::FORWARD_WEB);
        }
        if method == api::method::HOSTS_UNFORWARD {
            return self.method_allowed(api::FORWARD_WEB) || self.method_allowed(api::PROXY_WEB);
        }
        // And loading pages through a host, to wherever it may connect.
        if method == api::method::HOSTS_PROXY {
            return self.method_allowed(api::PROXY_WEB);
        }
        self.0.owner
            || self.0.methods.iter().any(|m| {
                m == method
                    || m.strip_suffix(".*").is_some_and(|service| {
                        method
                            .strip_prefix(service)
                            .is_some_and(|rest| rest.starts_with('.'))
                    })
            })
    }

    /// Whether the grant's hosts methods reach host `name`: every host
    /// for the owner and for a grant made without a host scope (as before
    /// API 1.96), else the hosts it names.
    pub fn reaches(&self, name: &str) -> bool {
        self.0.owner
            || self
                .0
                .hosts
                .as_ref()
                .is_none_or(|s| s.all || s.names.iter().any(|n| n == name))
    }

    /// Whether a `hosts` list (terminal.query, agents.runs) may ask host
    /// `name`: a host the grant names; for a grant made without a host
    /// scope, every host when it holds `hosts.call`.
    pub fn asks(&self, name: &str) -> bool {
        match &self.0.hosts {
            _ if self.0.owner => true,
            Some(s) => s.all || s.names.iter().any(|n| n == name),
            None => self.method_allowed(api::method::HOSTS_CALL),
        }
    }

    /// Whether this request may run: the method, the panes it names, and
    /// the expiry. The request is already decoded for its own method.
    #[cfg(test)]
    pub fn check(&self, method: &str, request: &Request) -> Result<(), RpcError> {
        self.check_at(method, request, now_ms(), |_| false, |_| false)
    }

    /// As [`Grant::check`], with the panes the connection created (`owns`)
    /// in its scope too.
    pub fn check_owning(
        &self,
        method: &str,
        request: &Request,
        owns: impl Fn(u32) -> bool,
    ) -> Result<(), RpcError> {
        self.check_at(method, request, now_ms(), owns, crate::hosts::pages_through)
    }

    fn check_at(
        &self,
        method: &str,
        request: &Request,
        now: u64,
        owns: impl Fn(u32) -> bool,
        // Whether a host's pages load through it (`pages: host`).
        through: impl Fn(&str) -> bool,
    ) -> Result<(), RpcError> {
        let g = &self.0;
        if g.owner {
            return Ok(());
        }
        if g.expires_unix_ms.is_some_and(|t| now >= t) {
            return Err(forbidden("this connection's grant has expired".into()));
        }
        if !self.method_allowed(method) {
            return Err(forbidden(format!(
                "`{method}` is not in this connection's grant"
            )));
        }
        // A host the request names is one the grant names.
        let (hosts, listed) = hosts_named(request);
        if let Some(name) = hosts.into_iter().find(|n| {
            if listed {
                !self.asks(n)
            } else {
                !self.reaches(n)
            }
        }) {
            return Err(forbidden(format!(
                "host `{name}` is not one this connection's grant names"
            )));
        }
        // What is forwarded to a host is what the grant allows here.
        if let Request::HostsCall(c) = request
            && !self.method_allowed(&c.method)
        {
            return Err(forbidden(format!(
                "`{}` is not in this connection's grant, so it is not forwarded to `{}`",
                c.method, c.name
            )));
        }
        // A page on a host: through the host when its profile says so
        // (its loopback included), otherwise only its loopback is the
        // host's, through a forward.
        if let Request::HostsCall(c) = request
            && page_on(c).is_some()
        {
            if !self.method_allowed(api::PROXY_WEB) && through(&c.name) {
                return Err(forbidden(format!(
                    "a page on `{}`, whose pages load through it, needs `{}` in this connection's grant",
                    c.name,
                    api::PROXY_WEB
                )));
            }
            if opens_loopback(c)
                && !self.method_allowed(api::FORWARD_WEB)
                && !self.method_allowed(api::PROXY_WEB)
            {
                return Err(forbidden(format!(
                    "a page at a host's loopback address needs `{}` in this connection's grant",
                    api::FORWARD_WEB
                )));
            }
        }
        if g.all_panes {
            return Ok(());
        }
        match targets(request) {
            Targets::Nothing => Ok(()),
            Targets::Panes(panes) => {
                match panes.iter().find(|p| !g.panes.contains(p) && !owns(**p)) {
                    Some(p) => Err(forbidden(format!(
                        "pane %{p} is outside this connection's grant"
                    ))),
                    None => Ok(()),
                }
            }
            Targets::Everything => Err(forbidden(format!(
                "`{method}` reaches beyond this connection's panes"
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn narrow(methods: &[&str], panes: &[u32]) -> Grant {
        Grant(api::Grant {
            owner: false,
            methods: methods.iter().map(|m| (*m).to_owned()).collect(),
            panes: panes.to_vec(),
            all_panes: false,
            expires_unix_ms: None,
            level: 0,
            hosts: None,
        })
    }

    fn read(pane: u32) -> Request {
        Request::TerminalRead(api::ReadParams {
            pane,
            ..api::ReadParams::default()
        })
    }

    fn submit(kind: api::action::Kind) -> Request {
        Request::ActionsSubmit(api::SubmitAction {
            action: Some(api::Action { kind: Some(kind) }),
            ..api::SubmitAction::default()
        })
    }

    #[test]
    fn the_owner_may_do_anything() {
        let g = Grant::owner();
        assert!(
            g.check("daemon.shutdown", &Request::DaemonShutdown(api::Empty {}))
                .is_ok()
        );
        assert!(g.check("terminal.read", &read(42)).is_ok());
    }

    #[test]
    fn a_narrow_grant_allows_exactly_its_methods_and_panes() {
        let g = narrow(&["terminal.read", "tmux.*"], &[3]);
        assert!(g.check("terminal.read", &read(3)).is_ok());
        let e = g.check("terminal.read", &read(4)).expect_err("other pane");
        assert_eq!(e.code, code::FORBIDDEN);
        assert!(e.message.contains("%4"), "{e}");
        let topology = Request::TmuxTopology(api::TopologyParams::default());
        assert!(
            g.check("tmux.topology", &topology).is_ok(),
            "service wildcard"
        );
        // `tmux.*` does not reach a service merely starting with "tmux".
        assert!(!g.method_allowed("tmuxfoo.bar"));
        let input = Request::TerminalInput(api::TerminalInput {
            pane: 3,
            ..api::TerminalInput::default()
        });
        let e = g.check("terminal.input", &input).expect_err("method");
        assert!(e.message.contains("terminal.input"), "{e}");
        let e = g
            .check("daemon.shutdown", &Request::DaemonShutdown(api::Empty {}))
            .expect_err("shutdown");
        assert_eq!(e.code, code::FORBIDDEN);
    }

    #[test]
    fn actions_on_its_panes_pass_and_window_actions_need_every_pane() {
        let g = narrow(&["actions.submit"], &[3]);
        let split = submit(api::action::Kind::SplitPane(api::SplitPane {
            pane: 3,
            ..api::SplitPane::default()
        }));
        assert!(g.check("actions.submit", &split).is_ok());
        let kill_other = submit(api::action::Kind::KillPane(api::KillPane { pane: 9 }));
        assert!(g.check("actions.submit", &kill_other).is_err());
        let kill_window = submit(api::action::Kind::KillWindow(api::KillWindow { window: 1 }));
        assert!(g.check("actions.submit", &kill_window).is_err());
        let mut all = g.clone();
        all.0.all_panes = true;
        assert!(all.check("actions.submit", &kill_window).is_ok());
        // A collector's rows: from named panes in scope, or every pane.
        let g = narrow(&["collect.query"], &[3]);
        let rows = |panes: Vec<u32>| {
            Request::CollectQuery(api::CollectQuery {
                name: "c".into(),
                panes,
                ..api::CollectQuery::default()
            })
        };
        assert!(g.check("collect.query", &rows(vec![3])).is_ok());
        assert!(g.check("collect.query", &rows(vec![3, 9])).is_err());
        assert!(g.check("collect.query", &rows(Vec::new())).is_err());
    }

    #[test]
    fn a_grant_narrows_but_never_widens() {
        let owner = Grant::owner().0;
        let read3 = narrow(&["terminal.read", "tmux.*"], &[3]).0;
        assert!(within(&owner, &read3).is_ok());
        assert!(within(&read3, &narrow(&["terminal.read"], &[3]).0).is_ok());
        assert!(within(&read3, &narrow(&["tmux.topology"], &[]).0).is_ok());
        assert!(within(&read3, &narrow(&["terminal.input"], &[3]).0).is_err());
        assert!(within(&read3, &narrow(&["terminal.*"], &[3]).0).is_err());
        assert!(within(&read3, &narrow(&["terminal.read"], &[4]).0).is_err());
        let mut all = narrow(&["terminal.read"], &[]).0;
        all.all_panes = true;
        assert!(within(&read3, &all).is_err());
        assert!(within(&read3, &owner).is_err());
        let mut expiring = read3.clone();
        expiring.expires_unix_ms = Some(10);
        assert!(within(&expiring, &read3).is_err(), "cannot outlast");
        let mut sooner = read3.clone();
        sooner.expires_unix_ms = Some(5);
        assert!(within(&expiring, &sooner).is_ok());
    }

    #[test]
    fn pages_are_read_and_driven_only_under_web_inspect() {
        let read = |pane| {
            Request::WebRead(api::WebRead {
                pane,
                ..api::WebRead::default()
            })
        };
        for m in api::INSPECT_METHODS {
            assert!(!narrow(&[m], &[]).method_allowed(m), "{m} by name");
            assert!(narrow(&[api::INSPECT_WEB], &[]).method_allowed(m), "{m}");
        }
        assert!(!narrow(&["web.open", "web.navigate"], &[]).method_allowed("web.read"));
        let g = narrow(&[api::INSPECT_WEB], &[3]);
        assert!(g.check("web.read", &read(3)).is_ok());
        let e = g.check("web.read", &read(4)).expect_err("other pane");
        assert!(e.message.contains("%4"), "{e}");
    }

    #[test]
    fn a_hosts_loopback_is_reached_only_under_web_forward() {
        let forward = Request::HostsForward(api::HostForward {
            name: "devbox".into(),
            port: 3000,
        });
        let page = |url: &str| {
            Request::HostsCall(api::HostCall {
                name: "devbox".into(),
                method: "web.open".into(),
                payload: Request::WebOpen(api::WebOpen {
                    url: url.into(),
                    ..api::WebOpen::default()
                })
                .encode(),
            })
        };
        let mut agent = narrow(&["hosts.*", "web.open"], &[]);
        agent.0.all_panes = true;
        let e = agent
            .check("hosts.forward", &forward)
            .expect_err("no web.forward");
        assert!(e.message.contains("hosts.forward"), "{e}");
        let e = agent
            .check("hosts.call", &page("localhost:3000"))
            .expect_err("a page at the host's loopback");
        assert!(e.message.contains("web.forward"), "{e}");
        assert!(
            agent
                .check("hosts.call", &page("https://example.com/"))
                .is_ok()
        );
        agent.0.methods.push(api::FORWARD_WEB.into());
        assert!(agent.check("hosts.forward", &forward).is_ok());
        assert!(
            agent
                .check("hosts.call", &page("http://127.0.0.1:3000/"))
                .is_ok()
        );
        assert!(!narrow(&["hosts.forward"], &[]).method_allowed("hosts.forward"));
        assert!(Grant::owner().check("hosts.forward", &forward).is_ok());
        // On a host whose pages load through it, any page is the host's
        // to fetch: `web.proxy`, which `web.forward` does not stand for.
        let through = |g: &Grant, url: &str| {
            g.check_at("hosts.call", &page(url), 0, |_| false, |h| h == "devbox")
        };
        for url in ["https://example.com/", "localhost:3000"] {
            let e = through(&agent, url).expect_err("no web.proxy");
            assert!(e.message.contains("web.proxy"), "{e}");
        }
        let mut proxying = narrow(&["hosts.*", "web.open", api::PROXY_WEB], &[]);
        proxying.0.all_panes = true;
        for url in ["https://example.com/", "localhost:3000"] {
            assert!(through(&proxying, url).is_ok(), "{url}");
        }
    }

    fn naming(mut g: Grant, all: bool, names: &[&str]) -> Grant {
        g.0.all_panes = true;
        g.0.hosts = Some(api::HostScope {
            all,
            names: names.iter().map(|n| (*n).to_owned()).collect(),
        });
        g
    }

    fn forwarded(host: &str, request: Request) -> Request {
        Request::HostsCall(api::HostCall {
            name: host.into(),
            method: request.method().into(),
            payload: request.encode(),
        })
    }

    #[test]
    fn a_grant_reaches_only_the_hosts_it_names() {
        let methods = [
            "hosts.call",
            "terminal.read",
            "terminal.query",
            "agents.runs",
        ];
        let g = naming(narrow(&methods, &[]), false, &["devbox"]);
        assert!(g.check("hosts.call", &forwarded("devbox", read(1))).is_ok());
        let e = g
            .check("hosts.call", &forwarded("other", read(1)))
            .expect_err("a host it does not name");
        assert_eq!(e.code, code::FORBIDDEN);
        assert!(e.message.contains("host `other` is not one"), "{e}");
        // `hosts` on a search and on the runs follows the same names.
        let search = |hosts: &[&str]| {
            Request::TerminalQuery(api::TerminalQuery {
                hosts: hosts.iter().map(|h| (*h).to_owned()).collect(),
                ..api::TerminalQuery::default()
            })
        };
        let runs = |hosts: &[&str]| {
            Request::AgentsRuns(api::AgentRunQuery {
                hosts: hosts.iter().map(|h| (*h).to_owned()).collect(),
                ..api::AgentRunQuery::default()
            })
        };
        assert!(g.check("terminal.query", &search(&["devbox", "*"])).is_ok());
        assert!(g.check("terminal.query", &search(&["other"])).is_err());
        assert!(g.check("agents.runs", &runs(&["devbox"])).is_ok());
        assert!(g.check("agents.runs", &runs(&["other"])).is_err());
        assert!(g.asks("devbox") && !g.asks("other"));
        // Every host, and none.
        let all = naming(narrow(&methods, &[]), true, &[]);
        assert!(
            all.check("hosts.call", &forwarded("other", read(1)))
                .is_ok()
        );
        let none = naming(narrow(&methods, &[]), false, &[]);
        assert!(
            none.check("hosts.call", &forwarded("devbox", read(1)))
                .is_err()
        );
        assert!(none.check("terminal.query", &search(&["devbox"])).is_err());
        // The other hosts methods that name a host.
        let g = naming(narrow(&["hosts.*"], &[]), false, &["devbox"]);
        let named = |name: &str| api::HostRef { name: name.into() };
        assert!(
            g.check("hosts.watch", &Request::HostsWatch(named("devbox")))
                .is_ok()
        );
        assert!(
            g.check("hosts.watch", &Request::HostsWatch(named("other")))
                .is_err()
        );
        assert!(
            g.check("hosts.reconnect", &Request::HostsReconnect(named("other")))
                .is_err()
        );
        assert!(
            g.check("hosts.list", &Request::HostsList(api::Empty {}))
                .is_ok()
        );
    }

    #[test]
    fn a_grant_made_without_a_host_scope_reaches_what_it_did() {
        // Its hosts methods reach every host; a `hosts` list needs
        // `hosts.call`, which a grant at a level does not hold.
        let mut old = narrow(&["hosts.call", "terminal.read", "terminal.query"], &[]);
        old.0.all_panes = true;
        assert!(old.check("hosts.call", &forwarded("any", read(1))).is_ok());
        assert!(old.asks("any"));
        let mut level = narrow(&["terminal.query", "agents.runs"], &[]);
        level.0.all_panes = true;
        assert!(!level.asks("any"));
        let search = Request::TerminalQuery(api::TerminalQuery {
            hosts: vec!["any".into()],
            ..api::TerminalQuery::default()
        });
        assert!(level.check("terminal.query", &search).is_err());
    }

    #[test]
    fn a_call_is_forwarded_only_for_a_method_the_grant_allows_here() {
        let g = naming(narrow(&["hosts.call", "terminal.read"], &[]), true, &[]);
        let start = Request::JobsStart(api::JobStart::default());
        let e = g
            .check("hosts.call", &forwarded("devbox", start))
            .expect_err("jobs.start is not in the grant");
        assert!(
            e.message
                .contains("`jobs.start` is not in this connection's grant"),
            "{e}"
        );
        assert!(
            Grant::owner()
                .check("hosts.call", &forwarded("devbox", read(1)))
                .is_ok()
        );
        // What the host's daemon is given: the methods and the level, no
        // pane numbers of this machine, and no host.
        let mut mine = narrow(&["hosts.call", "terminal.read"], &[3]).0;
        mine.level = api::ActLevel::Observe as i32;
        let there = for_host(&mine);
        assert_eq!(there.methods, mine.methods);
        assert_eq!(there.level, mine.level);
        assert!(!there.owner && there.panes.is_empty());
        assert!(!Grant(there).reaches("devbox"));
    }

    #[test]
    fn narrowing_never_adds_a_host() {
        let scope = |all: bool, names: &[&str]| naming(narrow(&["hosts.call"], &[]), all, names).0;
        let mut unscoped = narrow(&["hosts.call"], &[]).0;
        unscoped.all_panes = true;
        let one = scope(false, &["devbox"]);
        assert!(within(&Grant::owner().0, &one).is_ok());
        assert!(within(&unscoped, &one).is_ok());
        assert!(within(&scope(true, &[]), &one).is_ok());
        assert!(within(&one, &scope(false, &[])).is_ok());
        assert!(within(&one, &one).is_ok());
        assert!(within(&one, &scope(false, &["devbox", "other"])).is_err());
        assert!(within(&one, &scope(true, &[])).is_err());
        assert!(within(&one, &unscoped).is_err());
        // A grant made without a scope that holds no hosts method reaches
        // no host: an app an agent launches, or a session it creates.
        let mut plain = narrow(&["hosts.call", "terminal.read"], &[]).0;
        plain.all_panes = true;
        plain.hosts = one.hosts.clone();
        let mut app = narrow(&["terminal.read"], &[]).0;
        app.all_panes = true;
        assert!(within(&plain, &app).is_ok());
        // A grant with no host scope and no `hosts.call` asks no host, and
        // narrowing does not change that.
        let mut reads = narrow(&["terminal.query"], &[]).0;
        reads.all_panes = true;
        let mut asking = reads.clone();
        asking.hosts = Some(api::HostScope {
            all: true,
            names: Vec::new(),
        });
        assert!(within(&reads, &asking).is_err());
    }

    #[test]
    fn panes_a_connection_created_are_in_its_scope() {
        let g = narrow(&["terminal.read"], &[3]);
        let owns = |p: u32| p == 7;
        assert!(g.check_owning("terminal.read", &read(7), owns).is_ok());
        assert!(g.check_owning("terminal.read", &read(8), owns).is_err());
    }

    #[test]
    fn an_expired_grant_refuses_everything() {
        let mut g = narrow(&["terminal.read"], &[3]);
        g.0.expires_unix_ms = Some(1_000);
        assert!(
            g.check_at("terminal.read", &read(3), 999, |_| false, |_| false)
                .is_ok()
        );
        let e = g
            .check_at("terminal.read", &read(3), 1_000, |_| false, |_| false)
            .expect_err("expired");
        assert!(e.message.contains("expired"), "{e}");
    }
}
