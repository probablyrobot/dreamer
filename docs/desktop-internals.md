# Desktop internals

How the desktop schedules frames and draws text, and the checks that drive
real windows to prove it. You need this page if you work on the desktop
itself. To use the app, see [the desktop app](desktop.md).

## Frame scheduling

- **Owner thread.** A background thread per pane owns the replica's engine
  and waits on the daemon connection with no timeout. It builds a frame only
  when records were applied or a checkpoint was restored.
- **Pacing.** Frames follow what the window shows, not what arrives.
  While the window has not taken the last frame, no new one is built, and
  frames are at least 8.3 ms apart (120 a second). Records are still
  applied as they arrive, so the next frame shows all of them. The first
  frame after a pause, and the echo of typed input, are built at once.
- **Coalescing.** The newest frame replaces any unpainted one, and the
  window is woken through a channel that holds at most one signal. A burst
  of output becomes as few repaints as the window can take.
- **Idle costs nothing.** No timers and no polling: an idle pane produces no
  thread wakeups, no window wakeups, and no paints.
- **Synchronized output** (`CSI ? 2026 h`): a held frame is not shown until
  the application ends the hold, or until 1 second has passed, whichever
  comes first. A broken program cannot freeze the view.
- **Connection loss.** The owner reconnects with backoff (up to 2 s) and
  resumes, or resnapshots, as the replica rules decide. A closed pane, or
  one that cannot catch up, is reported, not retried forever.

## Screen frames

A pane's view can be fed the daemon's screen frames instead of the byte
stream ([mirrors.md](mirrors.md#screen-frames)). The window and the
renderer cannot tell the difference: the owner thread publishes the same
frames either way.

- **The view.** On frames, the owner keeps no engine. It applies each
  frame to a frame-backed view (`replica::screen::ScreenView`), which
  holds the last frame's rows, cursor, modes, title, colors, image
  placements, and synchronized-output hold. It builds the renderer's
  frame from them: unchanged rows are shared with the previous frame, and
  only the rows a frame changed are marked damaged.
- **Off the window's thread.** Frames are decoded and applied on the
  pane's owner thread, as records are, and paced the same way. Nothing
  above (pacing, coalescing, the hold limit) changes.
- **Input.** The window decides where a click or a wheel step goes from
  the frame it shows: whether the program tracks the mouse, and whether
  the alternate screen is active. On frames these come from the modes the
  frame carries. The daemon encodes every key, mouse event, and paste
  against the pane's own state, as it does for any view
  ([input.md](input.md)).
- **Decorations.** A frame numbers its rows the way decorations do (its
  first row is the viewport's offset), so filter marks land on the same
  lines.
- **Switching.** The view moves between records and frames by the
  daemon's sequence rules. To frames: the replica goes on with the records
  up to the switch, and the screen takes over at the full frame taken at
  that sequence. To records: the screen stays until the checkpoint at the
  switch's sequence restores, and the records after it apply on top.
  Nothing is applied on top of a hole. A frame that does not apply (out of
  order, or one that does not decode) ends frames for that connection:
  the view subscribes again on records, from a checkpoint.
- **Who switches.** With `render.frames: on` the daemon switches the pane
  by its output rate and says so in a `terminal.feed` event; the owner
  takes it as it takes the reply to a switch it asked for.
- **Back to records for the history.** Selecting, scrolling into
  history, searching, and reading the history's text (copy mode) need the
  engine. On frames, the first such command makes the owner hold the pane
  on records (`terminal.hold_feed`) and keep the command, and every one
  after it, in order. The window keeps showing the last frame. Once the
  checkpoint restored the replica, the owner applies the kept commands to
  it: a selection starts where the button went down, a scroll moves the
  restored viewport, a search searches the restored history. Selection,
  copy, and search are therefore Ghostty's own, on the same engine as with
  frames off. A command still waiting after 5 s is answered as on frames
  (nothing selected, no text). The owner holds the pane while any of
  these commands runs, while there is a selection, while the view is
  scrolled back, and while the window engages the pane (an open find bar,
  copy mode: `ViewCommand::Engage`). It lets go when none is left; the
  daemon waits `render.frames_hold` before it may switch the pane to
  frames again. A gesture that starts in the instant the daemon switches
  the pane to frames can lose its selection to the switch; the hold then
  brings the pane back.
- **Effects.** Bells, title and directory changes, and clipboard writes
  reach a view on frames as their own batches, before the frame that
  shows their output, and are taken exactly as on records.
- **Not on frames.** Link hit-testing needs the engine and finds no link
  on frames. Hovering does not bring a pane back to records.
- **Lifecycle.** A pane that leaves the visible tab drops its view, and
  with it the subscription, on either feed. A respawned pane, a rebuilt
  mirror, a lagged subscription, and a reconnect subscribe again as on
  records: on `stream` and switched by the daemon with `on`, on frames
  with `always`, and held again if the view held the pane.

Whether a window asks for frames is the `render.frames` setting
([settings.md](settings.md#screen-frames)), off by default. Only with it on
does the window list the `terminal.frames` feature when it connects. With
`on`, panes start on records and the daemon moves each to frames and back
by its output rate. With `always`, every pane a window starts following is
subscribed on frames, and comes back to records only while held.
`DREAMER_RENDER_FRAMES=off|on|always` overrides the setting for one run.
`FeedStats` counts, per view, the frames applied, the switches seen, the
commands kept for a restore, and whether the view is on frames or holds
the pane.

## Renderer

Each row's text is shaped once and reused for as long as the row is shared
between frames and the colors, font, size, and cell width stay the same.
Paint statistics report lines shaped versus reused, decorated runs, and the
cursor shape painted.

A run of printable ASCII in the font's own glyphs can skip the shaper: its
glyphs are placed at the cells the shaper itself uses. So can box-drawing
and block characters (U+2500 to U+259F) and the symbols programs draw
with: dashes, quotes, bullets and the ellipsis (U+2010 to U+2027), arrows
(U+2190 to U+21FF), geometric shapes (U+25A0 to U+25FF), and Braille
patterns (U+2800 to U+28FF). This happens only when every five-symbol
window of the run (its start and end count as symbols, and every box or
block character counts as the same one) has been seen shaped as exactly
those glyphs before, so text the font joins or changes, such as ligatures
and contextual alternates, is always shaped. Characters from a fallback
font are always shaped. The placed glyphs of a run are painted in one
layer, as the text system paints a shaped line, and an underlined or
struck-through run gets its line where a shaped line would draw it.

The fast path is on by default. `DREAMER_RENDER_ASCII` sets it: `learned`
is the behaviour described, `off` shapes every run, and `all` places every run of the font's own glyphs, for comparing the two
paths.

## Checks

The macOS gate runs these after building the app:

| Step | Checks | Needs |
| --- | --- | --- |
| `matrix` | Every fixture in `crates/terminal-render/fixtures` paints the statistics listed in its `expected.txt`. These are derived from the fixture content: ASCII, combining marks, CJK, emoji, fallback glyphs, box drawing, five underline styles, strikethrough, inverse, dim, and the block, bar, underline, and hidden cursor. Each fixture runs twice: drawn from the engine, and with `DREAMER_RENDER_FRAMES=always` from a frame-backed view fed a full frame of that engine | A GUI session |
| `cache` | `dreamer --smoke-repaint`: painting the same frame again reshapes nothing | A display that keeps refreshing |
| `live` | The live pane check below, then again with the pane on frames (`DREAMER_RENDER_FRAMES=always`), which must paint the same statistics | A display that keeps refreshing |
| `clipboard` | The [clipboard check](#clipboard-check) | A window that is being drawn |
| `screens` | [Pixel evidence](#pixel-evidence) | A display that keeps refreshing, and Screen Recording permission |
| `preview` | The [preview check](#preview-check) | A display that keeps refreshing, and Screen Recording permission |
| `web` | The [web pane check](#web-pane-check) | `cargo xtask deps web`, and a display that keeps refreshing |

Any other desktop check runs on frames with `DREAMER_RENDER_FRAMES=always`
in its environment: `dreamer --smoke --fixture FILE`, the `screens` scenes,
and on Linux `cargo xtask gate linux-desktop`, which passes its
environment to every run. The `input` and `clipboard` checks scroll and
select locally, which a pane on frames does not do.

A locked screen still paints a window's first frame, but macOS then stops
refreshing it. `cache` and `live` are recorded as not run while the screen
is locked. If a requested repaint does not happen, the app itself exits
with status 5 ("inconclusive"), so a count of zero paints is never taken
as evidence when nothing could have painted.

`dreamer --smoke --expect TEXT --attach %PANE …` waits for a frame
containing TEXT. It then waits for the pane to settle (no new frame for
0.5 s), watches 4.5 s of idle pane, and exits with status 3 if any frame
woke the window. Repaints the pane did not ask for are not the pane's
work: macOS has GPUI repaint a window now and then for activity elsewhere
on the desktop. One is allowed. More, with no view wakeup, means the
desktop was busy (someone using the Mac), so the result is status 5, not
run. A repaint loop in the pane would show as view wakeups. A passing count is then checked by requesting one
repaint as a control: if the window does not paint (occluded, or the
display asleep), the result is status 5, not a pass. The `live` step runs
this against an isolated tmux server and private daemon directories.

### Workspace check

`dreamer --smoke-workspace` (and `--smoke-workspace-restore`) checks this against an isolated tmux whose
session `main` has two windows, the first split into three panes, each
pane printing `READY-%<id>`. The macOS gate runs it as the `workspace`
step, and `gate linux-desktop` runs it on each backend. It checks that:
- the workspace has two tabs and three panes, each showing its own
  output;
- copy mode started with the plain `tmux` command marks the pane, and the
  attach command's target resolves (`tmux display-message`) to exactly
  that session and window;
- a split made with the plain `tmux` command appears;
- installed packages (in a private `DREAMER_CONFIG_DIR`): one package's
  palette command renames a window through its typed action, its
  keybinding opens it as a panel, and its sidebar entry and status item
  are there; a second package with the same id and an invalid one are
  refused with reasons;
- clicking a pane focuses it, and typed text reaches only that pane;
- with a refreshing display, a filter's mark on a line of the focused
  pane is drawn, hidden from the palette, and drawn again, while
  `tmux capture-pane` still shows the line as written;
- with a refreshing display, one app package runs as a pane app in a
  tmux window and as a panel: both show the same rows, a key pressed in
  the panel moves its selection, and the panel closes from the palette;
- zoom shows the focused pane alone, and unzoom brings all four back;
- tmux sizes the shown window to the workspace's area;
- dragging the vertical divider 10 cells in 10 moves resizes the pane to
  exactly that width, with at most 11 resize commands;
- the palette splits, kills only after the second Enter, moves focus,
  makes and renames a window, and switches windows (wrapping both ways);
- with a refreshing display, the palette opens from its shortcut and
  Escape closes it;
- with the windows of two sessions in the strip (numbered 0, 1, 2),
  tmux's prefix and a digit shows the tab with that number, in
  whichever session it is; the prefix and `n` or `p` goes along the
  strip and around; and the prefix and a digit with no tab moves
  nothing and says `there is no window 7` in the strip;
- a tab click switches the tmux window and shows only its pane.
- the palette opens the sidebar, the window switches to a
  second session, and the arrangement is saved;
- New Window opens a second window on a session that did not exist
  before, the first window keeps its session, and both windows are saved.

The gate then launches the app a second time, against a new tmux server.
A session `decoy` there now has the old id of `other`. The app must come
back on `other`, matched by name rather than by the stale id, with the
sidebar open, and must open every saved window (the second one's session
is gone on the new server, so it shows the first session).

Sizing, clicking, typing, and dragging need a refreshing display. With a locked screen they
are reported as not run and the step as `not_run`.

### Remote check

The `remote` gate stage (macOS) and the Linux desktop gate run
`dreamer --smoke-remote --host devbox` against a second isolated tmux and
daemon behind a stand-in `ssh`. It types on the host, disconnects and
reconnects it under the window, then switches the same window to this
machine's tmux and back to the host through the place strip's action,
and types on the host again.

### Images of panes

The desktop also makes images of panes for `dream app preview --png`.
Each desktop process waits for capture requests from the local daemon
on a connection of its own ([topology.md](topology.md#images-of-app-panes)).
For a request, the UI thread only finds the window that shows the pane
and the pane's rectangle in it, and waits (on a timer, never blocking)
until the frame drawn has the view tree version asked for, up to 5 s.
Then, on a thread of its own, it captures the window and writes the
pane's rectangle as a PNG at the display's resolution. On macOS that is
the system's `screencapture -l`. On Linux, where the toolkit reads no
frame back, it is ImageMagick's `import -window` for a window on X11,
and for a window on Wayland `grim -g` with the window's rectangle from
`hyprctl clients -j` (Hyprland) or `swaymsg -t get_tree` (sway); of
several windows of the process there, the one whose size is nearest
this window's. A desktop that does not show the pane, or a display with
a tool missing or another Wayland compositor, answers why instead
([termapp.md](termapp.md#live-preview)).

### Clipboard check

`dreamer --smoke-clipboard` checks copy and paste in every kind of pane
there is, against an isolated tmux server, private daemon directories,
and a private configuration whose harness is a shell. A smoke
run never reads or replaces the clipboard you use: every desktop smoke
uses an in-memory clipboard and primary selection instead. Every gesture
is dispatched to the window as input, so the window's own input policy
decides what it does.

- **Terminal pane:** a drag, a double click, and a triple click select a
  part of a line, a word, and the line; Cmd-C (Ctrl-Shift-C) copies each.
  A finished selection becomes tmux's newest buffer at once and reaches
  the clipboard only on Copy, or on its own with `copy_on_select`. On
  Linux it is also the primary selection. Cmd-V (Ctrl-Shift-V) arrives as
  a bracketed paste in a program that asked for one; a middle click
  pastes tmux's newest buffer; a program's OSC 52 write reaches the
  clipboard.
- **tmux:** a buffer set by another tmux client reaches the clipboard
  once, and a Dreamer copy becomes tmux's newest buffer without coming
  back to the clipboard.
- **tmux's question:** the prefix and `,` from the terminal pane asks
  for the window's name across the bottom of the window; Escape leaves
  the name as it was; with the server's `status-position` set to `top`
  the same question shows at the top of the window; and a name typed
  without a pause renames the window; and the answer of a command
  typed at prefix `:` shows in the same line. The question is read
  from the window, which draws it, not from the pane. With the app pane
  beside the terminal pane, the screen is captured while each of the
  two asks, and while the window shows tmux's answer
  (`question-app-pane.png`, `question-terminal-pane.png`,
  `said-app-pane.png` in `target/gate/clipboard`, macOS only), for
  whoever looks: the check does not read them.
- **tmux's key tables:** a key the check binds without a prefix, typed
  in the middle of a command line, runs its binding while the line
  reaches the shell whole and in order; a key that enters a mode shows
  the mode's name in the pane, the mode's key runs and the mode holds,
  and Escape and a key the mode does not bind end it, neither reaching
  the shell.
- **Harness pane:** the palette's "Open harness beside this pane" opens
  it and it takes focus; a drag and Copy copy from it, and Paste types
  into it, as in a terminal pane; it closes when its program ends.
- **App pane:** a form app launched as a registered app and joined beside
  the terminal pane. A click focuses it; typed keys and an IME commit go
  into its first field; the palette shortcut opens the palette over it,
  and closing the palette leaves it focused; Tab moves to the second
  field; Paste and a middle click type into it; Copy takes the field to
  the clipboard and tmux's newest buffer; tmux's prefix and Left move
  focus to the terminal pane, and the prefix and Right back. Then, with
  the field still focused: the prefix and `z` zoom and unzoom the pane;
  the prefix and `,` asks for the window's name at the bottom of the
  window, Escape leaves it, the keys moving to another pane end it, and
  a name typed without a pause renames the window; the
  prefix and `:` runs a tmux command and its answer shows in the pane;
  a menu binding and prefix `[` say why they do nothing; and in a
  second app beside it, a table whose own command is bound to Ctrl-b,
  the prefix twice runs that command. The field holds the same
  text after all of it. Last, with the form's toggle focused in place
  of an input, the prefix and `z` zoom and unzoom the pane and the
  toggle is not flipped.
- **Web pane:** not checked: copy and paste in a page is Chromium's own,
  on the system clipboard, which a check never touches. The [web pane
  check](#web-pane-check) checks only that Cmd+A is Chromium's select
  all.

The macOS gate runs this as the `clipboard` step, and the Linux desktop
gate on each backend ([linux-desktop-gate.md](linux-desktop-gate.md)).
A window that is not being drawn (a locked screen, a display asleep)
exits with status 5 and the step is recorded as not run, never failed.

### Web pane check

When `cargo xtask deps web` has provisioned CEF, the macOS gate's `web`
step runs clippy on the desktop with its `web` feature, builds the
[bundle with web panes](web-panes.md#a-build-with-web-panes), checks that the
framework and the five helper apps are in it and that a helper loads the
framework, and then runs `dreamer --smoke-web DIR` from the bundle
against an isolated tmux server with private daemon, desktop, and
configuration directories:

- first, adding Dreamer Web as a person would, in four runs of the
  desktop (`dreamer --smoke-web-install HOW`), each with an empty private
  data directory. `DREAMER_WEB_URL` names a `file://` directory holding
  the zip and `.sha256` made from the bundle's component, and copies
  already on the Mac are never looked at: the list of system locations
  is replaced by `DREAMER_WEB_SYSTEM_DIRS`, empty except in the last run.
  Buttons are pressed through their click's own handler, not a synthetic
  OS event.
  - `offer`: the tab strip must show the first-start offer
    (`web.component: ask`); a web pane opened then must show **Add
    Dreamer Web**; the offer's **Add** is pressed; the install's
    progress must reach the end with the component downloaded and ready,
    and the answer kept; the offer must be gone; and the waiting page
    must then load and draw frames, with no restart. The rest of the
    check runs with the component this installed.
  - `later`: the offer again; **Later** must hide it, add nothing, and be
    kept in `web-component-offer`; a web pane must then show **Add
    Dreamer Web**, whose button adds it; and the page must load.
  - `remembered`: a start with the desktop state `later` left and still
    no component must not offer it again, and a web pane must still show
    its button.
  - `system`: with `DREAMER_WEB_SYSTEM_DIRS` naming the component `later`
    added (a private directory standing in for a copy on the system) and
    `DREAMER_WEB_URL` naming a directory with nothing in it, the first
    start must link `web/` to that copy, with no offer and no download,
    and a web page must load with it.
  - `stale`: with another version's component in the data directory (its
    manifest alone) and the desktop state where `later` was answered, the
    start must replace it with this version's without offering anything,
    and a web page must load with it.

  Each passed check is a `smoke: web install:` line, and the gate wants
  all sixteen;
- the smoke opens a `data:` page beside the session's shell pane: one
  screen of `#2a6fdb`, then three screens of `#d9822b`, and a title that
  counts animation frames and reports the scroll position;
- it waits until Chromium has loaded the page and drawn 30 frames, and
  captures the window (`before.png`);
- it sends a wheel event to the page (or, if CEF does not deliver it,
  scrolls by script and says so), waits for the scroll to settle, and
  captures again (`after.png`);
- it resizes the pane through tmux (`resized.png`) and zooms it
  (`zoomed.png`), waiting each time for the page to follow and draw;
- it opens a new tab (`tab.png`), then goes back to the page's tab,
  checking that the page was kept rather than loaded again (`back.png`);
- it opens the palette, waits for the pane to show the page's snapshot
  (`palette.png`), closes it, and waits for the live page
  (`closed.png`);
- then input, sent through AppKit as a person's would be: a click in the
  page's text field focuses the web pane (it starts on the shell pane);
  keys, a Delete, and an input method composing "日" and committing "日本"
  type `hi日本` into the field, read back through DevTools; Cmd+D pressed
  in the page splits its pane and focuses the new one, and closing that
  pane gives the keys back to the page; Cmd+A selects the whole field (its selection read
  back through DevTools), through Chromium's own select all. Copy, cut,
  and paste are not pressed: they use the system clipboard, which the
  gate never touches, so copy and paste in a page is not checked by the
  gate. Last, a new tab opened while the page has the keys takes them:
  the hidden page no longer has the window's keyboard focus. Each passed
  input check is a `smoke: web input:` line, and the gate wants all six;
- then tmux's prefix, pressed inside the page (the isolated tmux has
  tmux's default, Ctrl+B): the prefix alone leaves the pane awaiting a
  key, its page without the keys, and after the pause its label lists
  `z zoom` with the other everyday keys; `z` zooms the pane and the page has
  the keys again; the prefix and `z` without a pause unzoom it; the
  prefix twice gives the page one Ctrl+B, the only key the page saw of
  all those (its `keydown` events are recorded, and its field is
  unchanged); the prefix and `z` zoom and unzoom the pane the same way
  with the page's own focus in the field of a frame, on a canvas, and
  in an editable element, none of which gets a key; the prefix and `,`
  ask for the window's name at the bottom of the window, and Escape
  gives the page the keys again; and the prefix and
  the arrow toward the shell pane focus that pane. Each passed check is
  a `smoke: web prefix:` line, and the gate wants all seven;
- then an [app page](web-panes.md#app-pages): the example web app
  (`examples/apps/panes-web`), granted `tmux.topology`, opens beside the
  shell pane. Its page lists the panes through the bridge, and a call
  through it lists the app's own pane (`app.png`); `terminal.list`,
  outside its grant, is refused with `-32005`, and so is `web.read`
  (its grant has no `web.inspect`); `apps.capture` of its pane, as
  `dream app preview --png` asks, writes its page's own image
  (`app-page.png`, mostly the page's `#1e1e1e`); a sandboxed frame
  inside it (another origin) has no `window.dreamer` and cannot reach
  the bridge, nor does the plain web pane have one; and a navigation to
  `https://example.invalid/`, outside its allow-list, is refused and the
  page stays on its origin; a download its page starts is refused (the
  app has no `web.download`) with a line over the page, and nothing is
  written. Each passed check is a `smoke: web app:` line, and the gate
  wants all eight;
- then the [browser](web-panes.md#the-browser), in the plain web pane, against a
  test site the gate serves on `127.0.0.1` (nothing from the internet):
  `web.navigate` loads its login, which sets a session cookie; Cmd+L,
  an address typed without a scheme, and Enter load its first page; a
  link is followed; Cmd+[ and Cmd+] go back and forward, and so do mouse
  buttons 4 and 5; Cmd+R loads the page again (the site counts its
  loads); Cmd+F and a word typed get matches from Chromium's find, and
  Esc ends it; Cmd+= zooms the page and Cmd+0 back; a download asks
  first and writes nothing until Save; Save writes it, with the site's
  contents, into the downloads folder; Cancel at the prompt writes
  nothing; Cancel while a slow download is written leaves no partial
  file; and a link that wants a new window opens in the same pane. The
  downloads folder is the gate's own (`web.downloads.folder` in its
  private configuration, under `/tmp`): the smoke refuses a folder in the
  home directory, so it never writes to your Downloads. Then the gate
  starts the desktop again on the same profile (`dreamer
  --smoke-web-restart`), and a page of the site must still get the
  login's session cookie. Each passed check is a `smoke: web browser:`
  line, and the gate wants all fourteen. The swipe and the row's buttons
  (the smoke answers through the same call they make) are not clicked;
- then [an agent and a page](web-panes.md#agents-and-pages), through the daemon on
  connections narrowed to an agent's grant at `own`: the agent opens the
  test site's form in a window of its own; without `web.inspect`,
  `web.read` is refused; with it, `web.read` reads the form and finds its
  field in the tree, `web.type` fills the field by its node and presses
  Enter, `web.click` follows a link by its selector, and
  `web.screenshot` writes the page (`web-inspect.png`). Each passed check
  is a `smoke: web inspect:` line, and the gate wants all five, the site
  must have got the form with the name typed, and the screenshot must be
  mostly the form's `#3fa34d`;
- then [pages through a host](web-panes.md#pages-of-a-remote-host), in a
  run of the desktop in a host's window (`dreamer --smoke-web-host --host
  devbox`). The "host" is a second isolated tmux server and daemon with
  private directories, reached only through a stand-in `ssh`; its profile
  says `pages: host`, and its own `dreamer.yaml` says `remote.outbound:
  loopback`. A page of the test site must load through the host's proxy
  in the host's own browser profile (the site sees no login, though the
  browser's profile has one from the runs before), and an address beyond
  the host's loopback (`http://192.0.2.1/`, which no machine has) must
  show the host's refusal naming its setting. Each passed check is a
  `smoke: web host:` line, and the gate wants both. The stand-in host is
  this machine, so a site only another machine can reach is not part of
  the check;
- then [page colors](settings.md#web-page-colors), in two more runs of
  the desktop (`dreamer --smoke-web-color DIR`), since Chromium takes
  `web.color` as it starts: the gate writes `web.color: srgb`, then
  `display`, into its private configuration before each. Each run opens
  a page whose top half is sRGB's red and bottom half Display P3's red
  (`color(display-p3 1 0 0)`), zooms its pane, and captures it live
  (`color-live.png`) and as its snapshot under the palette
  (`color-palette.png`), in `srgb/` and `display/`. In both modes the
  page's sRGB red must be sRGB's red as the window shows it (Chromium's
  output is color matched, as the window's is), and the snapshot must
  match the live page there, within 30 per channel. Display P3's red must
  then be clamped to sRGB's red with `srgb`, and stay beyond it with
  `display`; on a display that is not wide-gamut that check is a `smoke:
  web color not run:` line instead. Each passed check
  is a `smoke: web color:` line, and the gate wants six, counting a
  check not run;
- the gate checks each capture as the smoke's `checks.txt` lists: the
  page's color covers at least 90% of the pane's rectangle (of the
  zoomed pane, or of the part beside the palette) and at most 1% of the
  window left of it, none of it shows where the pane was while another
  tab is shown, and at most 5% of the palette's query line where it
  crosses the pane is the page's.

The captures and `checks.txt` are kept in `target/gate/web/`.
`cargo xtask web smoke` builds the bundle and runs the same check by
itself, keeping them in `target/web-smoke/`. On Linux the same check is
the last step of `cargo xtask gate linux-desktop`
([linux-desktop-gate.md](linux-desktop-gate.md)), on Wayland and on X11
(`cargo xtask web smoke --x11` alone), where a check that cannot be made
is a `not run` line with its reason, counted with its group's.
Without CEF provisioned, without a display that refreshes, when
Chromium stops drawing frames, or when the window is not the key window
(it cannot be typed into), the step is recorded as not run.

### Pixel evidence

The macOS gate's `screens` step captures the `single-pane` reference
scene in both of Dreamer's schemes (`cargo xtask screenshot` does the same
by hand; on Linux it works under Hyprland, on Wayland or XWayland, with
`grim`) and checks the pixels:
- the main color is the scheme's background, so the theme reached the
  terminals and the chrome alike;
- the scheme's green, which the scene prints, is drawn;
- the image is not flat.

`cargo xtask screenshot` refuses to save a capture where less than a fifth
of the pixels are the scheme's background: that is not Dreamer's window,
but a lock screen or another surface drawn over it. On macOS it also
refuses while the screen is locked, and on Linux while every display is
asleep.

It captures the `app-components` scene in both schemes too: the
reference app with every text, input, and status component
(`examples/apps/components/`), drawn natively as an app pane on the left
and, started from a shell, as its terminal interface on the right. The
main color is the scheme's background (or the app pane's surface), the
accent is drawn, and a badge is drawn both ways: natively on its danger
surface, and in the terminal in the scheme's red. A window that drew
neither (it stopped repainting) records the step as not run.

The captures stay in `target/gate/screens/`. The step is not run on a
locked screen, or when the terminal running the gate lacks Screen
Recording permission (System Settings > Privacy & Security > Screen &
System Audio Recording).

### Preview check

The macOS gate's `preview` step opens the desktop against an isolated
tmux server, private daemon directories, and a temporary configuration,
in each of Dreamer's two schemes, and in each:

- writes the `table` template app (`dream app new`) and opens its live
  preview (`dream app preview --open`);
- writes `dream app preview --png`, and checks the image: at least half
  of it is the scheme's background or the app pane's surface, and more
  than a few colors are drawn on it.

In the dark scheme it then saves a change to the app's `app.ts` (the
table's title) and times it: until the host's tree has the change
(`apps.tree`), then until the desktop has drawn it, taken as how much
longer a capture that waits for the new version takes than one of what
was already drawn. The two together must stay under one second, and the
image after the save must differ from the one before. The images stay
in `target/gate/screens/`. A locked screen, a window that stops
repainting, or a terminal without Screen Recording permission records
the step as not run.

Last in each scheme it previews the charts example
(`examples/apps/charts`) and checks its image the same way, and that
both series are drawn (pixels of the first series' blue and of the
second's yellow).

The Linux desktop gate runs the same check on each backend
([linux-desktop-gate.md](linux-desktop-gate.md)), with the images in
`target/gate/linux-desktop/preview-wayland/` and `preview-x11/`.
