//! `remote.outbound`: what this machine's daemon may connect to for a
//! coordinator that shows its pages (`forward.open` with a target).
//!
//! The answer is given for a resolved address, never for a name alone, so
//! a name cannot point somewhere the rule would refuse.

// The address type only: nothing here opens a socket.
use core::net::IpAddr;

/// What the daemon connects to on behalf of a coordinator.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Outbound {
    /// Anything the machine can reach.
    #[default]
    Any,
    /// Its own loopback only.
    Loopback,
    /// Its own loopback, and what a rule matches.
    Only(Vec<Rule>),
}

/// One allowed target: a name pattern or a range of addresses, and
/// optionally one port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    target: Target,
    port: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Target {
    /// A host name, lowercase, where `*` stands for any run of characters.
    Name(String),
    /// Addresses whose first `bits` bits equal `base`'s.
    Range { base: IpAddr, bits: u8 },
}

impl Rule {
    /// `intranet.example`, `*.corp.example`, `10.0.0.0/8`, `192.168.1.7`,
    /// `[fd00::/8]:443`, each optionally followed by `:PORT`.
    pub fn parse(text: &str) -> Result<Rule, String> {
        let text = text.trim();
        let bad = || {
            format!(
                "`{text}` is not a host name (with `*`), an address, or a range such as 10.0.0.0/8, optionally with :PORT"
            )
        };
        let (target, port) = if let Some(rest) = text.strip_prefix('[') {
            // A bracketed IPv6 address or range.
            let (inside, after) = rest.split_once(']').ok_or_else(bad)?;
            let port = match after.strip_prefix(':') {
                Some(p) => Some(p),
                None if after.is_empty() => None,
                None => return Err(bad()),
            };
            (inside, port)
        } else if text.matches(':').count() == 1 {
            let (t, p) = text.split_once(':').ok_or_else(bad)?;
            (t, Some(p))
        } else {
            (text, None)
        };
        let port = match port {
            Some(p) => Some(p.parse::<u16>().ok().filter(|p| *p != 0).ok_or_else(bad)?),
            None => None,
        };
        let (addr, bits) = match target.split_once('/') {
            Some((a, b)) => (a, Some(b)),
            None => (target, None),
        };
        let target = match addr.parse::<IpAddr>() {
            Ok(base) => {
                let most = if base.is_ipv4() { 32 } else { 128 };
                let bits = match bits {
                    Some(b) => b
                        .parse::<u8>()
                        .ok()
                        .filter(|b| *b <= most)
                        .ok_or_else(bad)?,
                    None => most,
                };
                Target::Range { base, bits }
            }
            Err(_) => {
                let ok = bits.is_none()
                    && !addr.is_empty()
                    && addr
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '*'));
                if !ok {
                    return Err(bad());
                }
                Target::Name(addr.to_ascii_lowercase())
            }
        };
        Ok(Rule { target, port })
    }

    fn matches(&self, name: &str, addr: IpAddr, port: u16) -> bool {
        if self.port.is_some_and(|p| p != port) {
            return false;
        }
        match &self.target {
            Target::Name(pattern) => glob(pattern, &name.to_ascii_lowercase()),
            Target::Range { base, bits } => in_range(*base, *bits, addr),
        }
    }
}

/// `*` in `pattern` stands for any run of characters, none included.
fn glob(pattern: &str, text: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = text.strip_prefix(first) else {
        return false;
    };
    let mut last_was_star = false;
    let parts: Vec<&str> = parts.collect();
    for (i, part) in parts.iter().enumerate() {
        last_was_star = true;
        if i + 1 == parts.len() {
            return rest.ends_with(part);
        }
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    last_was_star || rest.is_empty()
}

fn in_range(base: IpAddr, bits: u8, addr: IpAddr) -> bool {
    fn bytes(a: IpAddr) -> Vec<u8> {
        match a {
            IpAddr::V4(a) => a.octets().to_vec(),
            IpAddr::V6(a) => a.octets().to_vec(),
        }
    }
    let (b, a) = (bytes(base), bytes(addr));
    if b.len() != a.len() {
        return false;
    }
    let (whole, part) = (usize::from(bits / 8), bits % 8);
    if b[..whole] != a[..whole] {
        return false;
    }
    part == 0 || (b[whole] ^ a[whole]) >> (8 - part) == 0
}

impl Outbound {
    /// Whether the daemon may connect to `addr`:`port`, which `name`
    /// resolved to (`name` is the address itself when one was given).
    pub fn permits(&self, name: &str, addr: IpAddr, port: u16) -> bool {
        match self {
            Outbound::Any => true,
            Outbound::Loopback => addr.is_loopback(),
            Outbound::Only(rules) => {
                addr.is_loopback() || rules.iter().any(|r| r.matches(name, addr, port))
            }
        }
    }

    /// The setting as written, for messages.
    pub fn describe(&self) -> &'static str {
        match self {
            Outbound::Any => "any",
            Outbound::Loopback => "loopback",
            Outbound::Only(_) => "a list",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().expect("address")
    }

    fn only(rules: &[&str]) -> Outbound {
        Outbound::Only(
            rules
                .iter()
                .map(|r| Rule::parse(r).expect("rule"))
                .collect(),
        )
    }

    #[test]
    fn any_and_loopback_say_what_they_mean() {
        assert!(Outbound::Any.permits("example.org", ip("93.184.216.34"), 443));
        assert!(Outbound::Loopback.permits("localhost", ip("127.0.0.1"), 3000));
        assert!(Outbound::Loopback.permits("localhost", ip("::1"), 3000));
        // A name that says loopback and resolves elsewhere is elsewhere.
        assert!(!Outbound::Loopback.permits("localhost", ip("10.0.0.5"), 3000));
    }

    #[test]
    fn a_list_allows_the_loopback_and_what_its_rules_match() {
        let o = only(&[
            "*.corp.example",
            "wiki",
            "10.0.0.0/8",
            "192.168.1.7:8080",
            "[fd00::/8]:443",
        ]);
        assert!(o.permits("localhost", ip("127.0.0.1"), 80));
        assert!(o.permits("Git.Corp.Example", ip("172.16.0.9"), 443));
        assert!(o.permits("wiki", ip("172.16.0.9"), 80));
        assert!(!o.permits("corp.example", ip("172.16.0.9"), 443));
        assert!(!o.permits("wiki.evil.example", ip("172.16.0.9"), 80));
        // Ranges are about the address, whatever the name.
        assert!(o.permits("anything", ip("10.200.3.4"), 22));
        assert!(!o.permits("anything", ip("11.0.0.1"), 22));
        assert!(o.permits("x", ip("192.168.1.7"), 8080));
        assert!(!o.permits("x", ip("192.168.1.7"), 8081));
        assert!(!o.permits("x", ip("192.168.1.8"), 8080));
        assert!(o.permits("x", ip("fd12::1"), 443));
        assert!(!o.permits("x", ip("fd12::1"), 80));
        assert!(!o.permits("x", ip("fe80::1"), 443));
    }

    #[test]
    fn rules_that_do_not_read_say_so() {
        for bad in [
            "",
            "a b",
            "10.0.0.0/33",
            "host:0",
            "host:port",
            "[::1",
            "a/8",
            "http://x",
        ] {
            assert!(Rule::parse(bad).is_err(), "{bad}");
        }
        assert!(Rule::parse("10.0.0.1").is_ok());
        assert!(Rule::parse("::1").is_ok());
        assert!(Rule::parse("*").is_ok());
    }

    #[test]
    fn stars_match_runs_of_characters() {
        assert!(glob("*", "anything"));
        assert!(glob("a*c", "abc") && glob("a*c", "ac") && !glob("a*c", "abd"));
        assert!(glob("*.x", "a.x") && !glob("*.x", "a.y"));
        assert!(glob("a*", "abc") && !glob("a*", "bc"));
        assert!(glob("a*b*c", "a1b2c") && !glob("a*b*c", "a1c"));
        assert!(glob("plain", "plain") && !glob("plain", "plainer"));
    }
}
