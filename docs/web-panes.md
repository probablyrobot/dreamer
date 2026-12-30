# Web panes

When you're building a website, keep the page next to the server
printing its requests. Run `dream browser localhost:3000` with the
server already listening there, or choose **Open a web page…** from
the palette and enter an address.

There are two ways a page can belong to the workbench.

- **Open an address** for a site, documentation, or a development
  preview. The page gets no Dreamer API bridge just by sharing a
  window with a terminal.
- **Build a [web app](apps.md#build-a-web-app)** when the interface
  itself needs Dreamer data. The packaged app's own origin gets a
  bridge limited by its declared permissions.

Each page occupies a real tmux pane. Split, move, resize, or zoom it
like any other. Chromium draws the page on your desktop, even for
[a remote session](#pages-of-a-remote-host). tmux keeps the placeholder
when the desktop closes. The page loads again when you return. The
[browser controls](#the-browser) appear on demand.

Web panes need [Dreamer Web](#dreamer-web), the Chromium component, which
Dreamer adds the first time you want it. They work on macOS, and on Linux
x86-64 (X11 and Wayland) with the release's packages or any
[build with web panes](#a-build-with-web-panes). Linux on ARM64 has no
web panes yet.

- **Opening one.** "Open a web page…" in the palette asks for a URL and
  opens it in a pane beside the focused one; `dream web open URL` and
  `dream browser ADDRESS` ([cli.md](cli.md#web-panes)) do the same from a
  shell. `http`, `https`, `file`, and `data` URLs and `about:blank` are
  accepted, and addresses as typed into the [browser](#the-browser)'s
  address bar; others are refused.
- **What tmux holds.** The pane runs a small placeholder program that
  prints the page's title, its address, and "Open in Dreamer to see the
  page", which is what a plain tmux client shows, and carries a pane
  option, `@dreamer_surface` = `web:<URL>`. The daemon reports it in the
  topology as the pane's `web` URL. The desktop drawing the page keeps
  its title (as the pane's title, and in the placeholder's text), its
  address when the page went elsewhere (a link, back), and its scroll
  position (`@dreamer_web_scroll`) there: when the page leaves the
  screen, and every few seconds while it is shown. When the address
  there changes otherwise (`dream browser --pane`), the page loads it.
- **What the desktop draws.** Chromium's own surface, placed over the
  pane's rectangle and moved with it on every layout change: splits,
  resizes, zoom. On macOS that is Chromium's own view; on X11, Chromium's
  own child window; on Wayland, where Chromium cannot be put inside
  another program's window, Chromium renders the page offscreen on the
  GPU, each frame is copied on the GPU into a buffer of Dreamer's, and the
  compositor draws that buffer in a subsurface of the window (the pixels
  never pass through Dreamer's renderer). It is hidden, not closed, while the pane is not shown (another
  tab, or another pane zoomed). A native view is drawn above anything
  Dreamer draws, so while the command palette or the context menu is
  open, web panes show a snapshot of the page taken as it opened, and the
  live page comes back when it closes. On macOS, pages are drawn in sRGB, as the
  terminals are, and color matched to the display as the window is, so a
  page's colors look as the same colors do in a terminal, and the
  snapshot has the live page's colors. With `web.color: display`
  ([settings.md](settings.md#web-page-colors)) they are drawn in the
  display's color space instead, so wide-gamut colors (Display P3 images,
  video, CSS `color(display-p3 ...)`) keep their saturation; the snapshot
  is converted from that space to sRGB before it is drawn, so for as long
  as it shows those colors are clamped. Chromium takes the setting as it starts, so a
  change applies once Dreamer restarts. Linux draws windows without color
  management, so there pages, like terminals, are drawn as sRGB.
- **Focus.** Clicking the page focuses its pane, here and in tmux; keys
  then go to the page. Focusing another pane (a click, the palette, the
  find bar, tmux's prefix keys) takes the keys back, and
  focusing the web pane again gives them to the page. On X11 (seen
  under Xwayland) a click in the page does not focus its pane yet: the
  page takes the click, and the keys stay where they were until the pane
  is focused another way (#907).
- **Input.** The mouse, the wheel, trackpad gestures, keys, and input
  methods go to Chromium as in Chrome. Dreamer's own shortcuts still
  work while a page
  has the keys: Cmd+D splits the pane from inside a page, for example.
  See [Menus and shortcuts](desktop.md#menus-and-shortcuts). On Wayland the page's
  surface takes no input itself: the pane passes the mouse buttons, the
  pointer's moves, the wheel, and keys on to Chromium (a key of one of
  Dreamer's shortcuts stays Dreamer's). Input methods, a `<select>`'s
  list, drag and drop, and the mouse's side buttons are not passed on
  there yet (#907). On X11, where the page's own window takes the keys
  from the X server, Dreamer's shortcuts are not passed on from a page
  that has the keys yet (seen under Xwayland; #907): they work again
  once another pane has the focus.
- **tmux's prefix.** The prefix of the pane's tmux server (`C-b` unless
  you changed it; the host's in a host's window) is Dreamer's too while
  a page has the keys, and the key after it does what it does in a
  terminal pane: prefix `z` zooms the web pane, prefix and an arrow
  moves to the pane on that side. The prefix twice gives the page one
  prefix key, and prefix `]` types tmux's newest buffer into the page's
  focused field. `web.tmux_prefix: false` leaves the prefix to pages.
  On macOS this needs a prefix pressed with Control, and on X11 the page
  keeps the prefix, as it keeps Dreamer's shortcuts (#907). See
  [input.md](input.md#in-a-web-pane).
- **Copy and paste.** In a page, Cmd+C, Cmd+X, Cmd+V, and Cmd+A
  (Ctrl+Shift+C, X, V, and A on Linux) are Chromium's own copy, cut,
  paste, and select all, so the clipboard, rich and HTML contents
  included, works as in Chrome. Cmd+X and Cmd+A are taken only in a page;
  elsewhere they still reach the program in the pane.
- **Where pages run.** On this machine, in the desktop's process and
  Chromium's helper processes, which run from Dreamer Web: its helper
  apps on macOS, its `dreamer-web-helper` on Linux;
  Chromium's profiles are in `web/` in the desktop's state directory. See
  [Pages of a remote host](#pages-of-a-remote-host) for web panes in a
  host's window.
- **Lifetime.** The page lives while a desktop window shows its pane (or
  kept it among its recently shown panes) and loads again when the pane
  is shown after that, after a desktop restart for example, scrolled back
  to where tmux keeps it. Closing the pane closes the page. Chromium
  starts with the first web pane, not with the app.

## Pages of a remote host

A web pane in a remote host's window shows its page here too, on this
machine. Where the page loads from is the host's profile's choice
(`pages` in `hosts.yaml`, [remote.md](remote.md#profiles)). Either way
the bytes use the SSH connection the coordinator already holds: no new
SSH connection, and nothing listening on any network.

### `pages: host`: everything through the host

Every request of the pane leaves from the host's daemon
([remote.md](remote.md#pages-through-a-host)), so the page is the page
as the host sees it: a site on its network, a name only its DNS knows,
its own `localhost`.

- **Addresses.** A page keeps its real address, `http://localhost:3000/`
  included: nothing is translated. Names are looked up on the host; a
  name only this machine knows does not load.
- **How.** The desktop asks the local daemon for the host's proxy
  (`hosts.proxy`) and gives it to Chromium for that host's pages only,
  the loopback included. Chromium answers the proxy's challenge with the
  secret from the desktop; a page never sees it. If the daemon does not
  say how a host's page loads, or Chromium does not take the proxy, the
  page is not opened: it is never loaded from this machine instead.
- **A browser profile per host.** These pages have a profile of their
  own for each host (`host-NAME` beside the browser's), so cookies and
  logins for a name on one host's network are never sent through another
  host or from this machine. A login in the browser's own profile is not
  there, and the other way round.
- **What the host allows.** The host's `remote.outbound`
  ([settings.md](settings.md#what-a-host-connects-to)) bounds what loads.
  A refused address shows the host's answer in the page: its name and
  the setting.
- **Login challenges.** Chromium hands every HTTP login challenge to the
  desktop, which answers exactly one: the host's proxy on 127.0.0.1. A
  site that asks for HTTP authentication (a 401 with `WWW-Authenticate`)
  gets no answer and no prompt, in any web pane.
- **TLS.** An https page's connection is between Chromium and the site;
  neither daemon can read it. Plain http is readable by both, as by any
  proxy.
- **While the host is away.** Requests fail until the link is back; load
  the page again then.
- **Not through the host.** WebRTC media (it would leave from this
  machine over UDP, so it is off in a host's profile), and HTTP/3
  (Chromium uses TCP through a proxy). `file:` pages are not drawn, as
  below.
- **Who may.** The desktop holds the owner grant. An agent or app that
  opens or loads a page on such a host needs `web.proxy` in its grant
  ([grants.md](grants.md#loading-pages-through-a-host)).
- **Lifetime.** The pane holds the proxy while its page is held; the
  host's listener closes when no pane holds it.

Speed is bounded by the SSH link, and terminal output always goes first
on it. It was not measured.

### `pages: local` (the default): only the host's loopback

A page on the host's own loopback (`http://localhost:3000`, `127.0.0.1`,
`[::1]`) is reached through a forward ([remote.md](remote.md#forwards)).
Any other address loads from this machine.

- **Addresses.** Chromium loads the page from the forward's port on this
  machine's 127.0.0.1 (`http://localhost:49731/` for the host's
  `http://localhost:3000/`). Everything else keeps the address as the host
  means it: the address bar, what the placeholder and tmux keep, and
  `dream browser --pane`. Only the forwarded port is translated; a link
  to another loopback port loads this machine's. The note under the page
  names the host (`web: http://localhost:3000/ on devbox`).
- **Who may.** The desktop holds the owner grant, so it forwards any page
  of a host's window the user looks at. An agent or app that opens or
  loads such a page on a host needs `web.forward` in its grant
  ([grants.md](grants.md#reaching-a-hosts-loopback)).
- **Lifetime.** The pane holds the forward while its page is held (shown,
  or among recently shown panes), on a connection of its own to the local
  daemon; when no pane holds it, the forward and every connection through
  it close. A page moved to another port gets a new forward.
- **Not drawn.** A `file:` page in a host's window is the host's file, so
  the pane shows the placeholder's text instead.

## The browser

A web pane is a browser for sites that are not packaged as apps, with as
little chrome as a terminal: the page fills the pane, and a thin strip
pulls down over its top (moving the page down) only while it has
something to show.

| | macOS | Linux |
| --- | --- | --- |
| Address bar: show it, the address selected | Cmd+L | Ctrl+Shift+L |
| Load what is typed, or hide the bar | Enter, Esc | Enter, Esc |
| Back, forward | Cmd+[, Cmd+]; mouse buttons 4 and 5; a two-finger swipe | Alt+Left, Alt+Right; mouse buttons 4 and 5 (not on Wayland yet, #907) |
| Reload; stop a load | Cmd+R; Esc in the page | Ctrl+Shift+R; Esc in the page |
| Find in the page (Enter next, Shift+Enter previous, Esc ends it) | Cmd+F | Ctrl+Shift+F |
| Zoom the page in, out, back | Cmd+=, Cmd+-, Cmd+0 | Ctrl+=, Ctrl+-, Ctrl+0 |

- **Addresses.** The bar takes a URL or an address as typed: `example.com`
  goes to `https://example.com`, `localhost:3000` (or anything with a
  port, or a loopback address) to `http:`, an absolute path to a `file:`
  URL. A search is refused: there is no search engine. A page that fails
  to load shows the bar again, with the error.
- **One page per pane.** No tabs, bookmarks, or history list; the back
  stack is the pane's own. A link that wants a new window opens in the
  same pane.
- **Logins.** The browser has a profile of its own (`web/browser/`),
  apart from your own browser's, and keeps session cookies in it, so you
  stay logged in across restarts. `dream browser clear`
  ([cli.md](cli.md#web-panes)) empties it.
- **Downloads** ask first. A download the page starts shows a row over
  the page with the file's name and size, if the site gives it, and
  **Save** and **Cancel**. Nothing is written before Save, and there is
  no system save dialog: the terminal and the rest of the window keep
  working while the row waits.
  - **Where.** Save writes to the downloads folder: `web.downloads.folder`
    ([settings.md](settings.md#downloads)), else `~/Downloads` on macOS
    and the XDG download folder on Linux. The folder is made if it is not
    there.
  - **Names.** The file has the name the site suggests, made safe (no
    folders, no leading dot), and never replaces a file: when the name is
    taken it becomes `report (1).bin`, `report (2).bin`, and so on.
  - **Progress.** While it downloads, the file is `NAME.part` and the row
    shows how much has come (and the percentage, when the size is known),
    with Cancel. Once complete it is renamed to its name, and the strip
    says where it was saved.
  - **Cancel** at the prompt writes nothing; Cancel while it downloads
    stops it and removes the partial file. A download that fails is
    removed the same way, with the reason in the strip. Closing the pane
    (or the desktop) cancels its downloads.
  - **Who may.** The browser is yours, so its downloads always ask. A
    page an agent opened or drives asks you the same way: only you can
    choose Save. An [app's page](#app-pages) asks only if the app holds
    `web.download` ([grants.md](grants.md#saving-downloads)); otherwise
    the download is refused with a line in the strip, and nothing is
    written.
- **No Dreamer API.** A site in the browser never gets `window.dreamer`.
  The script that turns the mouse's side buttons and the swipe into back
  and forward runs in a world of its own, which the page cannot see.
- **From the command line and agents.** `dream browser ADDRESS` opens an
  address in a new pane, and `dream browser ADDRESS --pane %N` in an
  existing one ([cli.md](cli.md#web-panes)); agents have the same as
  `browser_open` ([mcp.md](mcp.md#browser-tool)).

## When a page crashes or stops responding

Chromium runs each page in a process of its own, so a page that crashes
takes no other page and no terminal with it.

- **A page whose process ended** (it crashed, ran out of memory, or was
  ended by the system) is reloaded without being asked, after a second
  the first time and five seconds the second. A page that ends a third
  time within five minutes is left as it is: the pane says what happened
  and has a **Reload** button. So is a page that ran out of memory and
  then ends again, and a page whose process could not start at all. A
  page never reloads in a loop.
- **A page on a tab you are not looking at** is not reloaded when it
  ends. It is when its pane is next on screen, so a page that keeps
  ending costs nothing in the background.
- **A page that stops responding.** Every five seconds the pane asks
  each page a question a running page answers at once. A page that
  leaves it unanswered for fifteen seconds is not responding, whether or
  not anybody is typing at it (Chromium itself notices only unanswered
  input). The pane then says "The page is not responding" with **Wait**
  and **Stop page**. Wait gives it thirty seconds more, and the pane asks
  again if it still does not answer. Stop page ends its process; the
  pane says so and offers Reload. A stopped page is not reloaded
  unasked.
- **A page that stops responding where nobody sees it** is given one more
  wait and then stopped, since a page spinning in the background uses a
  processor core for nothing. Reload brings it back.

- **Chromium itself failing.** Chromium's main part runs inside Dreamer's
  window process, so when that part fails the window closes. Your tmux
  sessions and the daemon are not touched: open Dreamer again and every
  pane is back, web pages at the addresses they had. If Dreamer ended
  that way twice within ten minutes with web pages open, the next start
  loads no page on its own: each web pane says so and has a **Load web
  pages** button, which loads them all. So a page that takes the window
  down whenever it loads cannot keep doing it. A forced quit or a power
  loss with pages open counts the same.
- **Dreamer opens again by itself** after such an end. Once Chromium has
  started, a small process (`dreamer --reopen-if-ended`) waits for the
  window process; when that ends without having been asked to quit, it
  opens Dreamer again, at most once in ten minutes. A Dreamer that ends
  again sooner stays closed. A forced quit is reopened the same way;
  `DREAMER_NO_REOPEN=1` in Dreamer's environment turns this off. A
  Dreamer that never showed a web page has no such process.

Reload in the pane (Cmd+R, Ctrl+Shift+R on Linux) does the same as the
button. An agent that asks to read or drive such a page is refused with
the reason the pane shows ("The page crashed.", "The page is not
responding.").

## Pages that use a lot

Every five seconds the pane asks each page what it has used: the time
its main thread spent on tasks, and its JavaScript memory. `dream web ps`
shows the same. These are the page's own figures, not its whole process's:
worker threads, images and the like are not counted.

- **A page you are looking at is never touched.** When it has used 80%
  of a processor core or more, or held 1 GiB of JavaScript memory or
  more, for thirty
  seconds, its pane says so once in its status line, and again only
  after it has calmed down and become heavy again.
- **A hidden page that keeps a processor busy is frozen:** after a minute
  out of sight and thirty seconds at 80% of a core or more. Its timers
  and animations stop; nothing of it is lost, and it runs again the
  moment its pane is shown.
- **A hidden page is unloaded** when it has held 1 GiB or more for
  thirty seconds and has been out of sight for five minutes, or when it
  stays busy for thirty seconds though frozen (a script that never
  returns). Its pane loads it again, at its address and scroll position,
  when it is next shown, and says that it did. What was typed into the
  page and not sent is lost, as with any reload.
- **Left alone:** an app's page (a dashboard is meant to run unseen), a
  page with a download in progress, and a page an agent read or drove in
  the last thirty minutes. Their panes only say that they are heavy. An
  agent that asks for a frozen page thaws it; one that asks for an
  unloaded page is told it was unloaded, and that showing its pane loads
  it.

The limits are fixed, not settings.

## App pages

A `web` node of an app pane, or a web app's whole view
([termapp.md](termapp.md#web-pages-and-web-apps)), is drawn the same
way: Chromium's view over the node's place in the pane, hidden and
covered like a web pane's. What is different:

- **The app's own.** The page opens in a browser profile of the app's
  (`web/app-<app id>/` in the desktop's state directory). It may
  navigate only to the app's origin and the origins its manifest allows;
  any other navigation is refused and the page stays.
- **The package's files** are served on `dreamer-app://<app id>/` from
  the package's `web/` directory, by the desktop itself: nothing listens
  on a port.
- **The bridge.** A page on the app's origin gets `window.dreamer.call`.
  The desktop answers it only for frames on that origin, and passes each
  call to the daemon as `apps.call` for the pane, so it runs as the app,
  under the app's grant ([grants.md](grants.md#web-pages-of-apps)).
- **The whole pane.** A page that is an app's whole view fills its pane
  to the edges; the panel's title and status rows are not drawn around
  it, except a line saying the app is stale or ended.
- **Keys.** A web app's page takes the keys while its pane has the
  focus. In an app with other nodes, a click in the page gives it the
  keys, and a click on the rest of the app takes them back.
- **Downloads** ask first, as in the browser, only when the app's
  manifest lists `web.download` in `capabilities`; otherwise they are
  refused with a line over the page.
- Its title and scroll position are not kept in tmux.

Not yet: a page's own clipboard writes following `clipboard.write`, the
Linux primary selection, more than one Mac display scale, Chromium's
sandbox, Linux.

## Agents and pages

An agent whose grant holds `web.inspect`
([grants.md](grants.md#reading-and-driving-pages)) reads and drives the
page of a web pane, or of a web app's pane, through the daemon. The
daemon hands each call to the desktops connected, as it does an app
pane's image (`apps.capture`); the window that shows the pane runs it on
the page, through Chromium's DevTools protocol, and answers:

| Method | Does |
| --- | --- |
| `web.read` | The page's address, title, and text (the body's `innerText`, at most 100,000 characters), and with `tree` its accessibility tree in document order: each node's id, depth, role, name, and value, without ignored, generic, and inline text nodes, at most 2,000 nodes |
| `web.click` | Scrolls the element into view and clicks the middle of its first box with the left button, as a mouse would |
| `web.type` | Focuses the element, if one is named, inserts the text at the caret as typed, and with `submit` presses Enter, which submits a form from its field |
| `web.screenshot` | Writes the page as Chromium draws it, alone and at the display's scale, as a PNG file |
| `web.usage` | What the page uses (its main thread's time, its JavaScript memory) and whether the page runs: `shown`, `hidden`, `frozen`, `unloaded`, `ended`, `not responding`, or `not loaded`. Reads nothing of the page, and does not count as using it |

- **Naming an element.** `node` is a node id from `web.read`'s tree (the
  element's DevTools backend node id, which stays the element's while
  the page is loaded), or `selector` is a CSS selector, whose first match
  is taken. A selector is passed to `document.querySelector` as a
  string, never as code.
- **Where.** The pane must be shown in a Dreamer window (the active
  window of its session); otherwise the desktop says so, and with no
  desktop running the call fails at once. A page still loading is waited
  for, up to 10 seconds.
- **Nothing else.** Only these DevTools methods run, with parameters
  Dreamer builds; the clipboard is never used.
- **Previews.** `dream app preview --png` of a web app
  ([termapp.md](termapp.md#live-preview)), and `apps.capture` of any pane
  that shows a page, is the page's own image from Chromium, the same as
  `web.screenshot`.

MCP has these as `web_read`, `web_click`, `web_type`, and
`web_screenshot` ([mcp.md](mcp.md#page-tools)), and so does Dreamer's pi
extension ([agents.md](pi.md#dreamers-tools-inside-pi)).

## Dreamer Web

Chromium is not in the Dreamer package. It is a separate component,
Dreamer Web, so an install that only wants terminals stays small: the
Dreamer package is the same with or without it. Dreamer Web is about
150 MB to download and 334 MB installed on macOS (a zip), and 160 MB to
download and 378 MB installed on Linux x86-64 (a gzipped tarball). You
add it once, in any of these ways; they all run the same installer
(the sizes quoted below are the Mac's):

- **At the first start.** When Dreamer opens without it, the tab strip
  offers it once: "Add web panes? Dreamer Web, about 150 MB", with
  **Add** and **Later**. Add installs it, showing its progress there.
  Later hides the offer for good (the answer is kept in
  `web-component-offer` in the desktop's state directory); the button in
  web panes and the palette still add it. The offer never covers or
  blocks a terminal.
- **In a web pane.** A web pane opened without it (by you, by `dream web
  open` or `dream browser`, by an agent's `web.open`, or an app's web
  view) shows the page's address and **Add Dreamer Web (about 150 MB)**.
  A click downloads it, with its progress in the pane, checks it,
  installs it, and loads the page, with no restart. If anything fails,
  the pane says why and offers **Try again**; what was installed before
  stays as it was.
- **From the palette:** "Add Dreamer Web".
- **From a shell:** `dream web install` ([cli.md](cli.md#dreamer-web)).
- **With Dreamer itself:** the install script adds it unless you pass
  `--no-web` ([install.md](install.md#web-pages-in-panes)).

Dreamer itself downloads nothing until you choose one of these, unless
`web.component` is `auto` ([settings.md](settings.md#dreamer-web)). Once
it is added it follows Dreamer: see [Kept up to date](#kept-up-to-date).

| `web.component` | What Dreamer does when Dreamer Web is missing |
| --- | --- |
| `ask` (default) | Offers it once at the first start, and in each web pane that needs it |
| `auto` | Adds it without asking, at the start and whenever a web pane needs it (for managed setups) |
| `never` | Offers nothing. Web panes say it is turned off; the palette's "Add Dreamer Web" and `dream web install` still add it |

An install downloads the Dreamer Web archive of your Dreamer's version
with `curl` (on Linux, `dreamer-web-<version>-x86_64-unknown-linux-gnu.tar.gz`,
unpacked with `tar`), checks its SHA-256 against the `.sha256` published
beside it,
checks the component, and installs it in `web/` of Dreamer's data
directory (`~/.local/share/dreamer/web` unless `DREAMER_DATA_DIR` or
`XDG_DATA_HOME` says otherwise). See [cli.md](cli.md#dreamer-web) for
installing from an archive or directory you already have, `dream web status`,
and `dream web remove`.

### Kept up to date

Dreamer Web fits the Dreamer versions whose web engine is the one it was
made with (and whose CEF release is its own), and one that does not fit
draws nothing. Most updates leave the engine alone and keep the Dreamer
Web that is installed. When an update does need another, it is replaced
and you are not asked again:

- **`dream update` and the install script** check it against the new
  version and download the new version's only when the installed one
  does not fit ([install.md](install.md#web-pages-in-panes)).
- **The desktop, when it starts,** looks at the installed Dreamer Web. If
  it does not fit (Dreamer was updated some other way: a `.deb`,
  `.rpm` or pacman package, a new app copied over the old one, or an
  update run with `--no-web`), the desktop downloads and installs its own
  version's at once, the same way as an install. A web pane opened
  meanwhile shows the progress and then its page. If that fails (no
  network, say), web panes say why and offer **Try again**, and the old
  component stays where it was.
- **`web.component: never`** turns this off: nothing is downloaded, and
  web panes say Dreamer Web is turned off.

- **Where it downloads from.** The release of your Dreamer version, unless
  `DREAMER_WEB_URL` (first) or `web.url` in `dreamer.yaml` names another
  place: the archive's own address, or a directory's that holds it (with its
  `.sha256` beside it), over `https`, `http`, or `file`. A failed download
  says so and names these settings.
- **A copy already on this machine** is used in place, before anything is
  downloaded: Dreamer then links `web/` to it instead of copying it. It is
  looked for at the first start and at every install, in
  `/Library/Application Support/Dreamer/web` on macOS (a copy an
  administrator installed for every user of the Mac), in
  `/usr/lib/dreamer-web`, `/usr/lib/cef`, and `/opt/cef` on Linux (a
  distribution's copy, laid out as the component, with its
  `component.json`), then in the default Dreamer data
  directory (`~/.local/share/dreamer/web`) when `DREAMER_DATA_DIR`
  points elsewhere. It must be exactly this Dreamer version's component,
  not writable by other users, and pass the same checks as an install;
  otherwise it is skipped. `dream web status` says when the component in
  use is such a copy, and where it is; `dream web remove` then removes
  only the link. A Chrome or Chromium browser on the system is not
  Chromium Embedded Framework and is never used.

- **What it holds.** On macOS, CEF's framework (`Chromium Embedded
  Framework.framework`) and the five helper apps Chromium runs its
  renderer, GPU, and utility processes from (`dreamer Helper.app`,
  `dreamer Helper (GPU).app`, `(Renderer)`, `(Plugin)`, `(Alerts)`), each
  signed. On Linux, `libcef.so` (stripped of debugging symbols),
  Chromium's resources (`resources.pak`, `chrome_100_percent.pak`,
  `chrome_200_percent.pak`, `icudtl.dat`, `v8_context_snapshot.bin`,
  `locales/`), SwiftShader (`libvk_swiftshader.so`, `libvulkan.so.1`,
  `vk_swiftshader_icd.json`, Chromium's software GPU), and one helper
  executable, `dreamer-web-helper`. Both have CEF's license and
  Chromium's notices (`LICENSE.txt`, `CREDITS.html`), and
  `component.json`, which names the Dreamer version and CEF release it
  was built for.
- **Loaded on first use.** Chromium starts with the first web pane, from
  the installed component, not with the app. Neither `dreamer` nor the
  helper links Chromium: `dreamer` loads the framework (macOS) or
  `libcef.so` (Linux) from the component when the first page opens, and
  the helper loads it from beside itself. On Linux `libcef.so` needs the
  system libraries Chromium needs (NSS, ATK, CUPS, ALSA, GBM, and others
  a desktop usually has); a missing one is named when the install checks
  the component, and in the web pane.
- **Without it,** the rest of Dreamer works as before. A web pane that
  is waiting for it draws its page as soon as it is added; there is no
  need to restart.
- **Which one fits.** The helper apps are built with Dreamer's web
  engine, so Dreamer Web must have been made with the same engine sources
  (its `revision` in `component.json`) and CEF release. The Dreamer
  version that packed it does not matter: one packed with an earlier
  version is used as long as the engine has not changed since. When it
  does not fit, web panes say which is installed and which is needed, and
  offer to add this version's.
- **Signing (macOS).** The component is signed like the app: Developer ID
  signed and notarized in a release, ad hoc in a local build
  ([packaging.md](packaging.md#signing-for-distribution)). `dream web
  install` downloads with `curl`, which does not mark the file as
  quarantined. A zip that a browser downloaded is quarantined, and the
  mark carries over to what is unpacked from it. Gatekeeper lets a
  notarized component start; an ad hoc one it may stop. Install such a
  zip with `dream web install` and no file instead, or remove the mark
  from the zip yourself (`xattr -d com.apple.quarantine FILE`) if you
  trust where it came from.
- **An agent's `web.open` waits for it.** Each desktop tells the daemon
  whether it has Dreamer Web (`web.component`), whenever that changes.
  While none has it but one is adding it, or offers it (`ask`, the pane
  showing its button, or `auto`), `web.open` (an agent's, `dream web
  open`, or `dream browser`) returns only once it is added, so the page
  can be read and driven as soon as the call returns; it waits at most
  ten minutes (`wait_ms` sets less). It fails instead, with
  `-32002` (`PRECONDITION`) and "Dreamer Web is not installed: ..."
  saying why and how to add it, when Dreamer Web is turned off
  (`web.component: never`), when its install failed, when the wait runs
  out, or when you close the pane before adding it (declining it). A
  `web.open` that fails closes the pane it made, so nothing is left
  behind for a page that will not be drawn. With no desktop running,
  `web.open` returns as soon as the pane exists, as the desktop's own
  web panes do (they show the button instead).
- **Not yet.** An app's web view does not wait: it shows the button like
  any web pane. Linux on ARM64 has no Dreamer Web.

## A build with web panes

To build Dreamer with web panes yourself:

```sh
cargo xtask deps web                  # the pinned CEF (and on macOS cmake, Ninja, and wasm-bindgen), checksum-verified
cargo xtask web bundle [--install]    # in target/web-bundle (add --release for a release build)
```

`target/web-bundle` then holds `Dreamer.app`, the app built with its
`web` feature (without Chromium), and `dreamer-web/`, the Dreamer Web
component built from the same tree, its helper apps signed ad hoc.
`--install` installs that component with the bundle's own `dream web
install` (or run `dream web install target/web-bundle/dreamer-web`
later); then run `Dreamer.app/Contents/MacOS/dreamer`. `cargo xtask
package` makes the release's two zips the same way
([packaging.md](packaging.md#dreamer-web)). See
[dependency-baseline.md](dependency-baseline.md#web-engine) for the pins.

On Linux (x86-64), building with the `web` feature needs nothing more
than any other build: nothing links `libcef.so` (the workspace's
`.cargo/config.toml` keeps the `cef-dll-sys` build script from linking
it), and the CEF calls are resolved when `dreamer` loads the library from
Dreamer Web. `cargo xtask web bundle` builds `dreamer` with its `web`
feature and the other executables in cargo's target directory
(`target/debug`, or `target/release` with `--release`), and the Dreamer
Web component from the pinned CEF distribution in
`target/web-bundle/dreamer-web`. It checks the component: the helper
loads `libcef.so` from beside itself, and a page is drawn offscreen with
no display (`offscreen`, an example of the `web-engine` crate, with
Chromium on its headless platform and SwiftShader). `--install` then
installs it with the build's own `dream web install`; or run `dream web
install target/web-bundle/dreamer-web` yourself. `dreamer` without it
says in a web pane how to add it.

## Who has the keys

Opening or loading a page does not take the keyboard from where you are
typing:

- A page an agent or an app opens beside a pane (`browser_open`,
  `web.open` from a narrowed grant) appears next to the work, and the
  pane you were in stays selected. A page you open yourself
  (`dream web open`, the palette) is selected, and a page you open in a
  tab of its own, or beside a pane in another tab, shows that tab.
- A page an agent or an app opens in a tab of its own, or beside a pane
  in another tab, leaves the tab in view where it is. The page loads in
  its tab without being shown, laid out at the size of the tab in view,
  and whoever opened it can read it, type and click in it, and take its
  picture there (`web.read`, `web.type`, `web.click`, `web.screenshot`).
  Until its tab has been shown once, such a page runs as a shown one
  does (its animations and timers are not slowed); after that, a page
  on a tab that is not shown stops drawing.
- A page that loads, navigates or reloads does not take the keys either;
  a click in the page does, and so does choosing its pane.
