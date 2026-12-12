//! The browser: what a plain web page's view does beyond showing it.
//!
//! - **Its own profile** (`browser` in Chromium's profile directory),
//!   session cookies kept, so logins survive restarts.
//! - **No Dreamer API.** An arbitrary site never gets the bridge: only an
//!   app's page has one ([`crate::site`]), and the browser's own script
//!   runs in an isolated world the page cannot see.
//! - **Back and forward by mouse and swipe:** mouse buttons 4 and 5, and a
//!   two-finger swipe sideways past the page's edge, go back and forward
//!   in the pane's history ([`NAVIGATION_SCRIPT`]). The keys are the
//!   desktop's.
//! - **One page per pane:** a link that wants a new window opens in the
//!   same pane.
//! - **Downloads ask first.** A download a page starts waits for the
//!   pane's prompt ([`crate::Event::DownloadAsked`]): the caller saves it
//!   to a path it chooses (`WebView::save_download`) or cancels
//!   it, and hears its progress and its end. The browser may always ask;
//!   an app's page only with the [`DOWNLOAD_CAPABILITY`]
//!   ([`downloads_allowed`]). Any other download is refused, with a line
//!   in the pane's status ([`download_refused`]).

/// The browser's profile, a directory of Chromium's.
pub const PROFILE: &str = "browser";

/// The capability that lets an app's page save downloads (each after the
/// user's Save in the pane). The browser does not need it: it is the
/// user's own.
pub const DOWNLOAD_CAPABILITY: &str = "web.download";

/// Whether a page may ask to save a download: the browser's may; an app's
/// only when the app holds [`DOWNLOAD_CAPABILITY`].
pub fn downloads_allowed(app: Option<&crate::AppPage>) -> bool {
    app.is_none_or(|a| a.download)
}

/// The pane's status line for a download of `url` (or a suggested file
/// name) that was refused: the page may not save downloads.
pub fn download_refused(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let name = path.rsplit('/').find(|s| !s.is_empty()).unwrap_or(url);
    let name: String = name.chars().filter(|c| !c.is_control()).take(80).collect();
    format!("Download refused: {name}. This page may not save files ({DOWNLOAD_CAPABILITY}).")
}

/// The isolated world the browser's own script runs in.
pub const WORLD: &str = "dreamer-browser";

/// Back and forward from the mouse and the trackpad, in every document of
/// a plain page, in an isolated world: the page sees no global of it, and
/// it calls nothing of Dreamer's. Mouse button 4 goes back and 5 forward.
/// A two-finger swipe sideways that the page does not scroll (the page,
/// and every element under the pointer, at its edge that way) goes back
/// (to the right) or forward (to the left), once per gesture.
pub const NAVIGATION_SCRIPT: &str = r#"(() => {
  if (globalThis.__dreamerNavigation) return;
  globalThis.__dreamerNavigation = true;
  addEventListener("mouseup", (e) => {
    if (e.button === 3 || e.button === 4) {
      e.preventDefault();
      e.button === 3 ? history.back() : history.forward();
    }
  }, true);
  const canScroll = (el, dx) => {
    for (let n = el; n && n.nodeType === 1; n = n.parentElement) {
      const s = getComputedStyle(n);
      const scrolls = n === document.scrollingElement || /(auto|scroll)/.test(s.overflowX);
      if (!scrolls || n.scrollWidth <= n.clientWidth) continue;
      if (dx < 0 ? n.scrollLeft > 0 : n.scrollLeft + n.clientWidth < n.scrollWidth - 1) return true;
    }
    const d = document.scrollingElement;
    return !!d && (dx < 0 ? d.scrollLeft > 0 : d.scrollLeft + d.clientWidth < d.scrollWidth - 1);
  };
  let sum = 0, last = 0, done = false;
  addEventListener("wheel", (e) => {
    const now = e.timeStamp;
    if (now - last > 300) { sum = 0; done = false; }
    last = now;
    if (done || e.ctrlKey || e.defaultPrevented) return;
    if (Math.abs(e.deltaX) <= Math.abs(e.deltaY) * 2 || canScroll(e.target, e.deltaX)) { sum = 0; return; }
    sum += e.deltaX;
    if (Math.abs(sum) > 160) {
      done = true;
      sum < 0 ? history.back() : history.forward();
    }
  }, { passive: true });
})()"#;

/// The proxy the pages of a remote host's windows load through
/// (`hosts.proxy`): every request of such a page leaves from the host.
#[derive(Clone, PartialEq, Eq)]
pub struct Via {
    /// The host, as its profile names it: its pages have a browser
    /// profile of their own.
    pub host: String,
    /// The proxy's port on this machine's 127.0.0.1.
    pub port: u16,
    pub user: String,
    /// What the proxy asks of every request. Given to Chromium's network
    /// stack when the proxy challenges, never to a page.
    pub secret: String,
}

impl std::fmt::Debug for Via {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Via")
            .field("host", &self.host)
            .field("port", &self.port)
            .finish_non_exhaustive()
    }
}

/// The directory name of the browser profile for the pages of host
/// `host`: cookies and logins for a name on one host's network are never
/// sent through another host, or from this machine. A host's name is any
/// text; what is not a lowercase letter, a digit, or `-` is written as
/// `_` and its bytes in hex, so two names never share a directory, also
/// where file names ignore case.
pub fn host_profile(host: &str) -> String {
    let mut name = String::from("host-");
    for c in host.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' {
            name.push(c);
        } else {
            let mut bytes = [0; 4];
            for b in c.encode_utf8(&mut bytes).bytes() {
                name.push_str(&format!("_{b:02x}"));
            }
        }
    }
    name
}

/// Chromium's proxy preference for pages loaded through `via`: its port
/// for every scheme, and the loopback too (`<-loopback>`: Chromium
/// otherwise loads `localhost` itself, which here would be this machine's
/// and not the host's).
pub fn proxy_preference(via: &Via) -> [(&'static str, String); 3] {
    [
        ("mode", "fixed_servers".to_owned()),
        ("server", format!("http://127.0.0.1:{}", via.port)),
        ("bypass_list", "<-loopback>".to_owned()),
    ]
}

#[cfg(test)]
mod tests {
    use super::{NAVIGATION_SCRIPT, download_refused, downloads_allowed};

    #[test]
    fn a_hosts_profile_is_its_own_whatever_the_host_is_called() {
        use super::host_profile;
        assert_eq!(host_profile("devbox-2"), "host-devbox-2");
        assert_eq!(host_profile("Dev box"), "host-_44ev_20box");
        assert_eq!(host_profile("a/../b"), "host-a_2f_2e_2e_2fb");
        assert_ne!(host_profile("a_62"), host_profile("ab"));
        assert_ne!(host_profile("é"), host_profile("e"));
        // A secret is never in what is printed of it.
        let via = super::Via {
            host: "devbox".into(),
            port: 4000,
            user: "dreamer".into(),
            secret: "s3cret".into(),
        };
        assert!(!format!("{via:?}").contains("s3cret"));
        let p = super::proxy_preference(&via);
        assert_eq!(p[1], ("server", "http://127.0.0.1:4000".to_owned()));
        assert_eq!(p[2].1, "<-loopback>");
    }

    #[test]
    fn the_browser_may_ask_to_save_a_download_and_an_app_only_with_the_capability() {
        assert!(downloads_allowed(None));
        let mut page = crate::AppPage {
            app: "test.web".into(),
            origin: "dreamer-app://test.web".into(),
            dir: None,
            allow: Vec::new(),
            download: false,
            isolated: false,
            bridge: std::sync::Arc::new(|_| {}),
        };
        assert!(!downloads_allowed(Some(&page)));
        page.download = true;
        assert!(downloads_allowed(Some(&page)));
    }

    #[test]
    fn a_refused_download_is_named_in_the_status() {
        assert_eq!(
            download_refused("https://a.test/files/report.pdf?x=1#y"),
            "Download refused: report.pdf. This page may not save files (web.download)."
        );
        assert_eq!(
            download_refused("https://a.test/"),
            "Download refused: a.test. This page may not save files (web.download)."
        );
        assert!(!download_refused("http://a.test/x\u{1b}[2J").contains('\u{1b}'));
    }

    #[test]
    fn the_browsers_script_gives_a_page_nothing_of_dreamers() {
        // No bridge, no global the page could find, nothing called but the
        // page's own history.
        for s in [
            "dreamer.call",
            "/.dreamer",
            "fetch(",
            "window.dreamer",
            "postMessage",
        ] {
            assert!(!NAVIGATION_SCRIPT.contains(s), "{s}");
        }
    }
}
