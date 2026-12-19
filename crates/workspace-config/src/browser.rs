//! The browser: which addresses a web pane shows, what a typed address
//! means, and its profile (the cookies, storage, and cache of web panes),
//! kept in the desktop's state directory apart from the user's own
//! browser, so logins survive restarts. `dream browser clear` empties it.
//!
//! Chromium holds the profile while a desktop runs it (its process lock,
//! `SingletonLock`, names the holding process), so it is never removed
//! from under a running desktop: the request is left beside it instead,
//! and the desktop empties the profile before Chromium next opens it.

use std::path::{Path, PathBuf};

/// The longest URL a web pane takes.
pub const WEB_URL_MAX: usize = 8192;

/// Whether a web pane may show `url`: `http`, `https`, `file`, and `data`
/// URLs, and `about:blank`; no scripts as URLs, no control characters.
pub fn web_url_allowed(url: &str) -> bool {
    if url.len() > WEB_URL_MAX || url.chars().any(char::is_control) {
        return false;
    }
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    url == "about:blank"
        || ["http://", "https://", "file://", "data:"]
            .iter()
            .any(|p| lower.starts_with(p))
}

/// The URL a typed address means, for the browser's address bar and
/// `dream browser`: a URL a web pane may show stays as it is; an absolute
/// path is a `file:` URL; `localhost`, a loopback address, or anything with
/// a port is `http:`; a host name with a dot is `https:`. Anything else (a
/// search, another scheme) is refused with why: there is no search engine.
pub fn web_address(typed: &str) -> Result<String, String> {
    let t = typed.trim();
    if t.is_empty() {
        return Err("type an address".into());
    }
    if web_url_allowed(t) {
        return Ok(t.to_owned());
    }
    let refused = || Err(format!("`{t}` is not a web address"));
    if t.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return refused();
    }
    if t.starts_with('/') {
        return Ok(format!("file://{t}"));
    }
    let host_end = t.find(['/', '?', '#']).unwrap_or(t.len());
    let host_port = &t[..host_end];
    let (host, port) = match host_port.rsplit_once(':') {
        Some((h, _)) if !h.ends_with(']') && h.contains(':') => (host_port, None),
        Some((h, p)) => (h, Some(p)),
        None => (host_port, None),
    };
    // `mailto:x`, `chrome://…`: a scheme, not a host and port.
    if port.is_some_and(|p| p.is_empty() || !p.chars().all(|c| c.is_ascii_digit())) {
        return refused();
    }
    let host_ok = !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '[' | ']' | ':'));
    if !host_ok {
        return refused();
    }
    let local = host == "localhost" || host.starts_with("127.") || host == "[::1]";
    let scheme = if local || port.is_some() {
        "http"
    } else if host.contains('.') && !host.starts_with('.') && !host.ends_with('.') {
        "https"
    } else {
        return refused();
    };
    let url = format!("{scheme}://{t}");
    if web_url_allowed(&url) {
        Ok(url)
    } else {
        refused()
    }
}

/// What a URL's host names, read as Chromium reads it.
#[derive(Debug, PartialEq, Eq)]
enum Names {
    /// This machine: the host as it is to be written (a plain spelling
    /// is kept, another becomes the address it stands for).
    Loopback(String),
    /// Another machine, or a name to look up.
    Elsewhere,
    /// Not a host this reader is sure of (percent-encoding, user
    /// information, characters outside a plain name): Chromium may still
    /// take it for the loopback.
    Unclear,
}

/// An IPv4 address as a URL may write it: one to four parts, each
/// decimal, octal (`0177`) or hexadecimal (`0x7f`), the last filling the
/// The address types are `core::net`'s, which hold numbers and open no
/// socket.
/// bytes left (`127.1`, `2130706433`). `None` when it is not one.
fn ipv4(host: &str) -> Option<core::net::Ipv4Addr> {
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() > 4 {
        return None;
    }
    let mut numbers = Vec::new();
    for p in &parts {
        let (digits, radix) = match p.strip_prefix("0x") {
            Some(hex) => (hex, 16),
            None if p.len() > 1 && p.starts_with('0') => (&p[1..], 8),
            None => (*p, 10),
        };
        // `0x` alone is zero, as an empty part is not.
        let n = if digits.is_empty() && radix == 16 {
            0
        } else {
            u64::from_str_radix(digits, radix).ok()?
        };
        numbers.push(n);
    }
    let last = numbers.pop()?;
    if numbers.iter().any(|n| *n > 255) || last >= 256u64.pow(4 - numbers.len() as u32) {
        return None;
    }
    let mut value = last;
    for (i, n) in numbers.iter().enumerate() {
        value += n << (8 * (3 - i));
    }
    Some(core::net::Ipv4Addr::from(value as u32))
}

/// This machine by an IPv4 address: `127.0.0.0/8`, and `0.0.0.0/8`, which
/// reaches it too.
fn v4_loopback(a: core::net::Ipv4Addr) -> bool {
    a.is_loopback() || a.octets()[0] == 0
}

/// What `host` (a URL's host, without its port) names.
fn names(host: &str) -> Names {
    let lower = host.to_ascii_lowercase();
    if let Some(inner) = lower.strip_prefix('[') {
        let Some(a) = inner
            .strip_suffix(']')
            .and_then(|a| a.parse::<core::net::Ipv6Addr>().ok())
        else {
            return Names::Unclear;
        };
        // `::ffff:127.0.0.1` and the older `::127.0.0.1`.
        let mapped = a.to_ipv4_mapped().or_else(|| match a.segments() {
            [0, 0, 0, 0, 0, 0, hi, lo] => Some(core::net::Ipv4Addr::from(
                (u32::from(hi) << 16) | u32::from(lo),
            )),
            _ => None,
        });
        return if a.is_loopback() || a.is_unspecified() || mapped.is_some_and(v4_loopback) {
            Names::Loopback(if lower == "[::1]" {
                host.to_owned()
            } else {
                "[::1]".to_owned()
            })
        } else {
            Names::Elsewhere
        };
    }
    let plain = !lower.is_empty()
        && lower
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
    if !plain {
        return Names::Unclear;
    }
    // One trailing dot is the same name.
    let name = lower.strip_suffix('.').unwrap_or(&lower);
    if name.is_empty() || name.ends_with('.') {
        return Names::Unclear;
    }
    if name == "localhost" || name.ends_with(".localhost") {
        return Names::Loopback(host[..name.len()].to_owned());
    }
    // A host whose last part is a number is an address, never a name.
    let last = name.rsplit('.').next().unwrap_or(name);
    let numeric = last.chars().all(|c| c.is_ascii_digit())
        || last
            .strip_prefix("0x")
            .is_some_and(|h| h.chars().all(|c| c.is_ascii_hexdigit()));
    if !numeric {
        return Names::Elsewhere;
    }
    match ipv4(name) {
        Some(a) if a.is_loopback() => Names::Loopback(a.to_string()),
        Some(a) if v4_loopback(a) => Names::Loopback("127.0.0.1".to_owned()),
        Some(_) => Names::Elsewhere,
        None => Names::Unclear,
    }
}

/// The scheme's default port, the host, the port as written (with its
/// `:`), and what follows, of an `http` or `https` URL.
fn parts(url: &str) -> Option<(u16, &str, &str, &str)> {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    let (start, default) = if lower.starts_with("http://") {
        (7, 80)
    } else if lower.starts_with("https://") {
        (8, 443)
    } else {
        return None;
    };
    let end = url[start..]
        .find(['/', '?', '#'])
        .map_or(url.len(), |i| start + i);
    let authority = &url[start..end];
    let (host, port) = if authority.starts_with('[') {
        let close = authority.find(']')?;
        authority.split_at(close + 1)
    } else {
        match authority.rfind(':') {
            Some(i) => authority.split_at(i),
            None => (authority, ""),
        }
    };
    Some((default, host, port, &url[end..]))
}

/// An `http` or `https` URL whose host is the loopback, by any spelling
/// Chromium reads as it (`localhost`, a name under `.localhost`, a
/// trailing dot, `127.x.y.z`, a short or numeric IPv4 form such as
/// `127.1`, `0.0.0.0`, `[::1]` however it is written): what comes before
/// the port with the host written plainly, the port (the scheme's default
/// when none is written), the scheme's default port, and what follows the
/// port. `None` for anything else, and for a URL with user information.
fn loopback(url: &str) -> Option<(String, u16, u16, &str)> {
    let (default, host, port, after) = parts(url)?;
    let Names::Loopback(written) = names(host) else {
        return None;
    };
    let port = match port.strip_prefix(':') {
        Some(p) => p.parse::<u16>().ok().filter(|p| *p != 0)?,
        None if port.is_empty() => default,
        None => return None,
    };
    let scheme = if default == 80 { "http" } else { "https" };
    Some((format!("{scheme}://{written}"), port, default, after))
}

/// Whether a page at `url` may be loaded from this machine for a host's
/// window. The address is the host's to choose, so one that names this
/// machine's own loopback by any spelling, or whose host this reader is
/// not sure of, is not: loaded here it would reach this machine's
/// services, not the host's. A loopback address goes through the forward
/// instead ([`loopback_port`]).
pub fn loads_here_for_a_host(url: &str) -> bool {
    if !web_url_allowed(url) {
        return false;
    }
    match parts(url) {
        Some((_, host, port, _)) => {
            names(host) == Names::Elsewhere
                && (port.is_empty()
                    || port
                        .strip_prefix(':')
                        .is_some_and(|p| p.parse::<u16>().is_ok()))
        }
        // Not http or https: nothing of this machine's loopback.
        None => true,
    }
}

/// The port of a URL on the loopback: a page that a web pane in a remote
/// host's session reaches through a forward to that host.
pub fn loopback_port(url: &str) -> Option<u16> {
    loopback(url).map(|(_, port, _, _)| port)
}

/// The same loopback URL on another port, written without one when that
/// is the scheme's default. `None` when `url` is not on the loopback.
pub fn on_port(url: &str, port: u16) -> Option<String> {
    let (before, _, default, after) = loopback(url)?;
    Some(if port == default {
        format!("{before}{after}")
    } else {
        format!("{before}:{port}{after}")
    })
}

/// Chromium's profile directory: `web/` in the desktop's state directory.
pub fn web_dir() -> Option<PathBuf> {
    crate::desktop_state::state_dir().map(|d| d.join("web"))
}

/// The browser's own profile, inside Chromium's.
pub const PROFILE: &str = "browser";
/// Left beside the profile when it cannot be emptied now.
const CLEAR_ASKED: &str = "browser.clear";
/// Chromium's process lock in its profile directory: a link to
/// `HOST-PID`.
const LOCK: &str = "SingletonLock";

/// What `dream browser clear` did.
#[derive(Debug, PartialEq, Eq)]
pub enum Cleared {
    /// The profile is empty now.
    Now,
    /// A desktop has it open (this process id): emptied when Chromium
    /// next starts.
    Later(u32),
}

/// The process holding Chromium's profile directory `web`, if one is alive.
fn holder(web: &Path, alive: impl Fn(u32) -> bool) -> Option<u32> {
    let target = std::fs::read_link(web.join(LOCK)).ok()?;
    let pid = target.to_str()?.rsplit_once('-')?.1.parse().ok()?;
    alive(pid).then_some(pid)
}

/// Empty the browser's profile in Chromium's profile directory `web`, or,
/// while a live process holds it, ask for that to happen when Chromium
/// next starts.
pub fn clear(web: &Path, alive: impl Fn(u32) -> bool) -> Result<Cleared, String> {
    if let Some(pid) = holder(web, alive) {
        std::fs::write(web.join(CLEAR_ASKED), b"")
            .map_err(|e| format!("{}: {e}", web.display()))?;
        return Ok(Cleared::Later(pid));
    }
    remove(&web.join(PROFILE))?;
    let _ = std::fs::remove_file(web.join(CLEAR_ASKED));
    Ok(Cleared::Now)
}

/// Before Chromium starts on `web`: empty the browser's profile if that
/// was asked for while it ran.
pub fn clear_if_asked(web: &Path) -> Result<bool, String> {
    if !web.join(CLEAR_ASKED).exists() {
        return Ok(false);
    }
    remove(&web.join(PROFILE))?;
    std::fs::remove_file(web.join(CLEAR_ASKED)).map_err(|e| format!("{}: {e}", web.display()))?;
    Ok(true)
}

/// How far back unexpected ends count for [`hold_pages`].
pub const HOLD_WINDOW: std::time::Duration = std::time::Duration::from_secs(600);
/// How many unexpected ends within [`HOLD_WINDOW`] hold the pages.
pub const HOLD_AFTER: usize = 2;
/// When Dreamer ended with Chromium running, in seconds since the epoch,
/// one a line, in the profile directory.
const ENDS: &str = "dreamer-unexpected-ends";
/// The process id of the Dreamer that has Chromium running, in the
/// profile directory from [`running`] until [`quit`].
const RUNNING: &str = "dreamer-running";

/// Before Chromium starts on `web`: whether pages should wait to be asked
/// for instead of loading on their own.
///
/// Chromium's browser process is the desktop itself, so when Chromium
/// fails there, the window goes with it, and the mark [`running`] left is
/// still there at the next start, naming a process that is gone. That is
/// counted here, once (the mark is removed), as an unexpected end at
/// `now`. A kill or a power loss with pages open counts the same. After
/// [`HOLD_AFTER`] of them within [`HOLD_WINDOW`] this says true, so a
/// page that takes the window down each time it loads cannot do so in a
/// loop: the panes show why and load nothing until the user asks
/// ([`release_pages`]).
pub fn hold_pages(web: &Path, alive: impl Fn(u32) -> bool, now: std::time::SystemTime) -> bool {
    let secs = |t: std::time::SystemTime| {
        t.duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    };
    let now = secs(now);
    let mut ends: Vec<u64> = std::fs::read_to_string(web.join(ENDS))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.trim().parse().ok())
        .filter(|t| now.saturating_sub(*t) <= HOLD_WINDOW.as_secs())
        .collect();
    let mark = web.join(RUNNING);
    if let Ok(left) = std::fs::read_to_string(&mark)
        && !left.trim().parse().is_ok_and(&alive)
    {
        let _ = std::fs::remove_file(&mark);
        ends.push(now);
    }
    if ends.is_empty() {
        let _ = std::fs::remove_file(web.join(ENDS));
    } else {
        let text: String = ends.iter().map(|t| format!("{t}\n")).collect();
        let _ = std::fs::write(web.join(ENDS), text);
    }
    ends.len() >= HOLD_AFTER
}

/// Chromium runs on `web` in process `pid` from now on.
pub fn running(web: &Path, pid: u32) {
    let _ = std::fs::create_dir_all(web);
    let _ = std::fs::write(web.join(RUNNING), format!("{pid}\n"));
}

/// The Dreamer that had Chromium running on `web` quits because it was
/// asked to.
pub fn quit(web: &Path) {
    let _ = std::fs::remove_file(web.join(RUNNING));
}

/// The user asked for the held pages: the ends counted so far are
/// forgotten, and pages load again.
pub fn release_pages(web: &Path) {
    let _ = std::fs::remove_file(web.join(ENDS));
}

fn remove(dir: &Path) -> Result<(), String> {
    match std::fs::remove_dir_all(dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("{}: {e}", dir.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CLEAR_ASKED, Cleared, LOCK, PROFILE, clear, clear_if_asked, loads_here_for_a_host,
        loopback_port, on_port, web_address,
    };

    #[test]
    fn pages_are_held_after_two_unexpected_ends_in_ten_minutes_until_asked_for() {
        use super::{HOLD_WINDOW, hold_pages, quit, release_pages, running};
        use std::time::{Duration, SystemTime};
        let web = std::env::temp_dir().join(format!("drm-hold-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&web);
        let gone = |_| false;
        let start = SystemTime::now();
        // A first start, a start after a quit that was asked for, and a
        // start beside a Dreamer that still runs count nothing.
        assert!(!hold_pages(&web, gone, start));
        running(&web, 7);
        quit(&web);
        assert!(!hold_pages(&web, gone, start));
        running(&web, 7);
        assert!(!hold_pages(&web, |pid| pid == 7, start));
        // One unexpected end: pages load, and it is counted once.
        assert!(!hold_pages(&web, gone, start));
        assert!(!hold_pages(&web, gone, start + Duration::from_secs(5)));
        // The second within the window holds them, at every later ask.
        running(&web, 8);
        let second = start + Duration::from_secs(60);
        assert!(hold_pages(&web, gone, second));
        assert!(hold_pages(&web, gone, second + Duration::from_secs(30)));
        // Asked for: they load, and the count starts again.
        release_pages(&web);
        assert!(!hold_pages(&web, gone, second + Duration::from_secs(31)));
        // Ends further apart than the window never add up.
        for i in 1..6u32 {
            running(&web, 9);
            let at = second + (HOLD_WINDOW + Duration::from_secs(1)) * i;
            assert!(!hold_pages(&web, gone, at), "end {i}");
        }
        let _ = std::fs::remove_dir_all(&web);
    }

    #[test]
    fn loopback_urls_move_to_another_port_and_nothing_else_does() {
        assert_eq!(loopback_port("http://localhost:3000/a?b#c"), Some(3000));
        assert_eq!(loopback_port("https://LOCALHOST/"), Some(443));
        assert_eq!(loopback_port("http://127.0.0.1"), Some(80));
        assert_eq!(loopback_port("http://[::1]:8080/x"), Some(8080));
        for not in [
            "http://example.com:3000/",
            "http://localhost.example.com/",
            "http://127.0.0.1.nip.io/",
            "http://user@localhost:3000/",
            "http://localhost:0/",
            "http://localhost:99999/",
            "http://localhost:x/",
            "file:///tmp/a",
            "ftp://localhost/",
        ] {
            assert_eq!(loopback_port(not), None, "{not}");
        }
        assert_eq!(
            on_port("http://localhost:3000/a?b", 49152).as_deref(),
            Some("http://localhost:49152/a?b")
        );
        assert_eq!(
            on_port("http://[::1]/x", 5000).as_deref(),
            Some("http://[::1]:5000/x")
        );
        assert_eq!(
            on_port("http://localhost:49152/", 80).as_deref(),
            Some("http://localhost/")
        );
        assert_eq!(on_port("https://example.com/", 1), None);
    }

    /// A host chooses the address of a page in its window. Every spelling
    /// Chromium takes for the loopback is the host's loopback, reached
    /// through the forward, and no address that could be this machine's
    /// loopback is loaded here.
    #[test]
    fn the_loopback_is_read_as_chromium_reads_it() {
        for (url, moved) in [
            ("http://127.1:3000/a", "http://127.0.0.1:9/a"),
            ("http://127.0.1:3000/", "http://127.0.0.1:9/"),
            ("http://2130706433:3000/", "http://127.0.0.1:9/"),
            ("http://0x7f.0.0.1:3000/", "http://127.0.0.1:9/"),
            ("http://0x7f000001:3000/", "http://127.0.0.1:9/"),
            ("http://0177.0.0.01:3000/", "http://127.0.0.1:9/"),
            ("http://127.0.0.1.:3000/", "http://127.0.0.1:9/"),
            ("http://127.9.8.7:3000/", "http://127.9.8.7:9/"),
            ("http://0.0.0.0:3000/", "http://127.0.0.1:9/"),
            ("http://0:3000/", "http://127.0.0.1:9/"),
            ("http://localhost.:3000/", "http://localhost:9/"),
            ("http://app.localhost:3000/", "http://app.localhost:9/"),
            ("http://A.B.LocalHost.:3000/", "http://A.B.LocalHost:9/"),
            ("http://[0:0:0:0:0:0:0:1]:3000/", "http://[::1]:9/"),
            ("http://[::ffff:127.0.0.1]:3000/", "http://[::1]:9/"),
            ("http://[::]:3000/", "http://[::1]:9/"),
        ] {
            assert_eq!(loopback_port(url), Some(3000), "{url}");
            assert_eq!(on_port(url, 9).as_deref(), Some(moved), "{url}");
            assert!(!loads_here_for_a_host(url), "{url}");
        }
        // Not the loopback, and not sure enough to load here either.
        for url in [
            "http://%31%32%37.0.0.1:3000/",
            "http://user@127.0.0.1:3000/",
            "http://user:pw@example.com/",
            "http://127.0.0.1\\@example.com/",
            "http://\u{ff11}\u{ff12}\u{ff17}.0.0.1/",
            "http://1.2.3.4.5/",
            "http://256.0.0.1/",
            "http://localhost../",
            "http://[::1%25eth0]/",
            "http://example.com:x/",
            "http:\\\\127.1/",
            "http:/127.1/",
            "javascript:alert(1)",
        ] {
            assert_eq!(loopback_port(url), None, "{url}");
            assert!(!loads_here_for_a_host(url), "{url}");
        }
        // Plainly elsewhere.
        for url in [
            "https://example.com/a",
            "http://example.com:8080/",
            "http://10.0.0.7:3000/",
            "http://128.0.0.1/",
            "http://localhost.example.com/",
            "http://127.0.0.1.nip.io/",
            "http://notlocalhost/",
            "http://[2001:db8::1]/",
            "about:blank",
            "data:text/html,hi",
        ] {
            assert_eq!(loopback_port(url), None, "{url}");
            assert!(loads_here_for_a_host(url), "{url}");
        }
    }

    #[test]
    fn a_typed_address_becomes_the_url_it_means_or_is_refused() {
        for (typed, url) in [
            ("https://example.com/a", "https://example.com/a"),
            ("  example.com ", "https://example.com"),
            (
                "news.ycombinator.com/item?id=1",
                "https://news.ycombinator.com/item?id=1",
            ),
            ("localhost:3000", "http://localhost:3000"),
            ("localhost", "http://localhost"),
            ("127.0.0.1:8080/x", "http://127.0.0.1:8080/x"),
            ("[::1]:5173", "http://[::1]:5173"),
            ("dev-box:8000", "http://dev-box:8000"),
            ("/tmp/page.html", "file:///tmp/page.html"),
            ("data:text/html,<p>hi</p>", "data:text/html,<p>hi</p>"),
            ("about:blank", "about:blank"),
        ] {
            assert_eq!(web_address(typed).as_deref(), Ok(url), "{typed}");
        }
        for typed in [
            "",
            "   ",
            "how to rust",
            "intranet",
            "javascript:alert(1)",
            "chrome://settings",
            "mailto:a@b.c",
            "ftp://example.com",
            "example.com/\u{7}",
            "about:config",
            ".com",
        ] {
            assert!(web_address(typed).is_err(), "{typed}");
        }
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("dreamer-browser-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join(PROFILE).join("Default")).expect("profile");
        std::fs::write(d.join(PROFILE).join("Default/Cookies"), b"x").expect("cookies");
        d
    }

    #[test]
    fn clearing_empties_the_profile_unless_a_desktop_holds_it() {
        let web = scratch("clear");
        // Nobody holds it (or the holder is gone): emptied at once.
        std::os::unix::fs::symlink("host-4242", web.join(LOCK)).expect("lock");
        assert_eq!(clear(&web, |_| false), Ok(Cleared::Now));
        assert!(!web.join(PROFILE).exists());
        let _ = std::fs::remove_dir_all(&web);

        // A live desktop holds it: left alone, and emptied before
        // Chromium next opens it.
        let web = scratch("held");
        std::os::unix::fs::symlink("my-host.local-4242", web.join(LOCK)).expect("lock");
        assert_eq!(clear(&web, |p| p == 4242), Ok(Cleared::Later(4242)));
        assert!(web.join(PROFILE).join("Default/Cookies").exists());
        assert!(web.join(CLEAR_ASKED).exists());
        assert_eq!(clear_if_asked(&web), Ok(true));
        assert!(!web.join(PROFILE).exists() && !web.join(CLEAR_ASKED).exists());
        // Nothing asked: the profile stays.
        std::fs::create_dir_all(web.join(PROFILE)).expect("profile");
        assert_eq!(clear_if_asked(&web), Ok(false));
        assert!(web.join(PROFILE).exists());
        let _ = std::fs::remove_dir_all(&web);
    }
}
