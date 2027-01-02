# Desktop app

The first pane you see is usually a shell. Split it and you can keep
the shell in sight while you talk to an agent, open a preview of your
site, or try a native app the two of you just built.

A desktop **window** shows a tmux session on one machine. Each **tab**
is a tmux window. Its **panes** keep their place in that layout whether
they hold terminals, native app views, or web pages. Zoom the pane
you're working in, then zoom out to see the others again.

Press Cmd-Shift-P on macOS or Ctrl-Shift-P on Linux for the command
palette. Try **Open harness beside this pane** or **Open a web page…**.
[Getting started](getting-started.md) walks through a first session.
The rest of this page is a reference for the desktop.

```text
dreamer [--workspace] [-L socket | --tmux-socket-path PATH] [--tmux PATH]
dreamer --host NAME
dreamer --attach %PANE [-L socket | --tmux-socket-path PATH] [--tmux PATH]
dreamer --fixture FILE
```

With no arguments (as when launched from Finder or a desktop launcher),
or with `--workspace`, the app opens a **workspace**: the windows you had
open last time, or the first session of Dreamer's own tmux server
(`tmux -L dreamer`, started if it is not running; `tmux.server` in
`dreamer.yaml` or `-L` chooses another, and `-L default` is your default
tmux server). When your default server has sessions, a line at the bottom
of the window says where they are, once, until you dismiss it. The app
starts `dreamerd` if it is not running, passing it the tmux options (`-L`
names a tmux socket, as in tmux). See [packaging.md](packaging.md) for
the macOS app and the Arch package.

`--host NAME` opens a window on a [remote host](#remote-hosts).
`--attach` shows a single tmux pane as a client replica (see
[mirrors.md](mirrors.md)). `--fixture` paints a VT fixture, and `--smoke`
alone paints the built-in renderer demo.

## Everyday tasks

Keys are written macOS first, then Linux. Every command is also in the
[command palette](#command-palette) (Cmd-Shift-P, Ctrl-Shift-P).

| To | Do this |
| --- | --- |
| Split the focused pane | Cmd-D or Ctrl-Shift-O (right), Cmd-Shift-D or Ctrl-Shift-E (down) |
| Move between panes | Cmd-Alt and an arrow, or Ctrl-Shift and an arrow: the pane on that side takes the focus. Or click a pane, "Focus next pane" in the palette, or tmux's prefix and an arrow |
| Resize panes | Drag the gap between two panes |
| Show one pane alone | Cmd-Shift-Enter or Ctrl-Shift-Enter; the same key brings the others back |
| Close a pane | Exit its program, or "Kill pane (ends its program)…" in the palette |
| Open a tab (a tmux window) | Cmd-T or Ctrl-Shift-T |
| Switch tabs | Click a tab, Cmd-Shift-] and Cmd-Shift-[, or Ctrl-Shift-PageDown and Ctrl-Shift-PageUp |
| Open a window (a new session) | Cmd-N or Ctrl-Shift-N |
| Switch sessions | Click one of the session's windows in the [strip at the bottom](#workspace) |
| Switch to another machine | Click its host in the place strip ([Remote hosts](#remote-hosts)) |
| Close a window, keeping its programs | Cmd-W or Ctrl-Shift-W |
| Copy and paste | Select with the mouse, then Cmd-C or Ctrl-Shift-C; Cmd-V or Ctrl-Shift-V pastes ([input.md](input.md#selection-and-copy)) |
| Scroll back | The wheel, or Shift-PageUp and Shift-PageDown ([input.md](input.md#scrolling)) |
| Search a pane | Cmd-F or Ctrl-Shift-F ([Find](#find)) |
| Change the text size | Cmd-=, Cmd--, Cmd-0; on Linux, "Bigger text" and "Smaller text" in the palette |
| Change the theme | "Theme…" in the palette |
| Change the font and other settings | Cmd-, or "Settings…" in the palette opens `dreamer.yaml` ([settings.md](settings.md)) |
| Open a web page in a pane | "Open a web page…" in the palette ([Web panes](#web-panes)) |
| Pin an app or a program to every new tab | "Pin an app…" or "Pin a program…" in the palette ([Pinned panes](settings.md#pinned-panes)); "Hide pinned pane…" and "Show pinned pane…" for this tab |
| Open a window app, or an app's view | "Open window app…" (its installed name), "Show view…" (`INSTANCE [VIEW]`) in the palette ([Window apps](termapp.md#window-apps)) |

tmux's own prefix keys work too ([input.md](input.md#tmuxs-prefix-and-copy-mode)).

## Workspace

A workspace window shows one place: a tmux session, on this machine or
on a remote host. The strip at the top says which machine; the strip at
the bottom, where tmux has its own, lists the windows on it. A window on a host looks
and works the same as one on this machine.

- **Place strip.** The strip at the top switches machines, and holds
  nothing else: this machine by its name, and each host it is connected
  to (or is connecting to, or tried and could not reach). A host profile
  nobody connected is not in it: connect it from the sidebar or the
  palette. With no host there is nothing in it. The machine in view is a
  filled tab over a line in its colour. Clicking a host shows that
  machine's tmux in this window ([Remote hosts](#remote-hosts)). On
  macOS, and with `window.decorations: none`, the strip is the title bar.
  Under a system title bar it is drawn only when there is a host.
- **Tab strip.** The bottom strip starts with one plain name and then
  lists windows, and only windows: every window of the machine in view,
  whichever session it is in, by name, each with a small number
  before it: its tmux number with one session, its place in the strip
  with several. The number is the digit that selects the tab after
  tmux's prefix ([input.md](input.md#windows-by-number)). Next Tab and
  Previous Tab follow the strip's order. It is the same on this machine and on a host. The active
  window of the session shown is a filled tab. Clicking a tab shows that
  window (its session first when that is another one, which is local and
  switches no tmux client; then `select-window` runs); double-clicking
  one [edits its name there](#renaming-in-place); a right click opens its
  menu: Rename, New Tab, Split Right, Split Down, and Close Tab… (which
  asks first, since it ends the window's programs). Its right side says what
  is not normal ([below](#sidebar-status-and-the-saved-arrangement)).
- **The name before the windows.** With one session it is that session's
  name: double-clicking it [edits it there](#renaming-in-place), and a
  right click opens its menu: Rename, New Window, New Tab. A session
  nobody named has the machine's name (`quark`, then `quark-2`). With
  several sessions it is the machine's name and nothing happens on a
  click; "Rename session…" in the palette names the session shown.
  The strip is always drawn, also with a single window.

### Renaming in place

A session's name and a window's name (both in the bottom strip) are
edited where they are shown, as a file's name is in the Finder:

- **Start:** double-click the name, choose Rename from its right-click
  menu, or run "Rename session…" or
  "Rename window…" from the palette. The name becomes a field with all
  of it selected.
- **Type:** typing replaces the selection; an arrow key keeps the name
  and moves in it. Backspace, Delete, Home, End, Select All and Paste
  work as in any field.
- **Keep or leave:** Return keeps the new name, and so does clicking
  anywhere else. Escape leaves the name as it was. An empty name, or the
  same one, changes nothing.

A session's name cannot hold `.` or `:` (they address windows and panes
in tmux), so those are not typed.
- **Panes.** The active window's panes are drawn in tmux's layout. tmux
  is authoritative for geometry: each pane has the columns and rows
  tmux gave it. tmux leaves one cell between neighbouring panes; Dreamer
  draws the panes closer, two pixels apart with a hairline between them
  (`window.pane_gap` in [settings.md](settings.md#the-gap-between-panes)
  changes that). A narrow inset keeps the panes off the window's sides
  and the strips. Inside a pane there is a little room above its first
  row and below its last, so text keeps clear of the pane's frame; the
  rows of two panes, one above the other, are that much further apart.
  A zoomed window shows
  its active pane over the whole area. A window with a layout Dreamer
  cannot draw yet (floating panes) shows a notice instead of a partial
  layout.
- **One feed per pane.** Each visible pane has its own feed (replica and
  subscription), with its own scroll, selection, and links. Panes in other
  windows are not subscribed. A pane's feed stops when the pane leaves
  the view.
- **Focus.** Keyboard input goes to one pane. Clicking a pane focuses it
  here and runs `select-pane`, and the click does not type anything. The
  focused pane gets focus-in and the previous one focus-out, so focus
  reports and clipboard addressing follow it. The window title follows the
  focused pane.
- **Following tmux.** The view follows `tmux.watch` (see
  [topology.md](topology.md)). Splits, kills, renames, zoom, and window
  switches made by any tmux client appear without a restart. An action's
  result is seen only when the new topology arrives; it is never assumed.

- **Window size.** The workspace asks tmux to size the window it shows to
  its pane area. That takes effect only while this window owns the tmux
  window's size; see [topology.md](topology.md#window-size). A size tmux
  does not show a second later is asked for again: three times a second
  apart, then less and less often, up to twice a minute, until tmux shows
  it or another window turns out to own the size. If tmux showed the
  size and later shows another (the daemon restarted, or attached to
  tmux anew), the window that owns the size asks for it again the same
  way; one that does not own it leaves it alone.
- **Dragging splits.** The gaps between panes are drag handles (a thin
  gap can be taken hold of a few pixels to either side). Dragging shows
  a preview line at once and resizes the pane on the left of (or above)
  the gap by the cells the pointer has moved. It sends `resize-pane` at most every 60 ms with
  the latest size, plus once on release, and never shrinks a pane below
  2 cells. The panes themselves always show tmux's actual layout. A drag
  ends at whatever tmux decided.
- **Zoom.** Cmd-Shift-Enter on macOS, Ctrl-Shift-Enter on Linux, or the
  `zoom` control on the focused pane, toggles zoom through the typed zoom
  action. The shortcut is never sent to the pane. The control appears only
  while the pointer is over the focused pane, and only when the window has
  more than one pane. It sits on its own chip in the pane's bottom-right
  corner.

## What the workspace does not draw

Two things are tmux's own screens, not a program's output, so independent
panes do not draw them:
- windows with floating panes (`layout_supported: false`);
- panes in a tmux-drawn mode: copy mode or the choose tree, started by
  another tmux client, or view mode, which tmux opens itself to show a
  message. The topology reports these as the pane's `mode`.

They are never hidden. An unsupported window shows a notice instead of a
partial layout, and a pane in a mode gets a banner across its top, over
the program's screen, in this machine's windows and a host's alike.

**A message from tmux (view mode).** tmux shows the output of
`run-shell`, and `'command' returned 1` when a command it ran for a hook
failed, over the window's active pane. The banner says "tmux is showing
this over the pane, where Dreamer does not draw it. Typing in the pane
dismisses it:" and then the end of what tmux shows: at most its last
eight lines that are not empty. Typing in the pane leaves the mode and
reaches the program ([input.md](input.md#a-pane-tmux-has-put-in-view-mode));
tmux discards the message then, and the tab strip says its last line
("tmux showed: …") for half a minute; the daemon's log has the same
eight lines. With a daemon older than API 1.95 (a host
not yet updated), the banner says only that tmux is showing a message.

**Any other mode** is named in the banner ("tmux copy-mode is open in
this pane; Dreamer does not draw tmux's own screens."). Keys typed in
the pane go to that mode, as tmux has it.

An unsupported window, and a pane in a mode other than view mode, offer
the fallback, in a window of this machine. A host's tmux is not reached
by a command run here, so a host's window has the notice or the banner
without it:
- **The attach command.** It targets the same tmux server and window, as
  an ordinary tmux client. It is built from the daemon's tmux options
  (`--tmux`, `-L`, or `--tmux-socket-path`). It uses ids (`'$SESSION:@WINDOW'`),
  never names, and each word is quoted for a POSIX shell when needed. It
  is shown in full on a line of its own, wrapped if the pane is narrow.
  **Copy** puts it on the clipboard; only an explicit click does.
- **Open in terminal**, if `fallback.launch` is set in `dreamer.yaml`. It
  runs that argv with the `{command}` element replaced by the attach
  command's words. That is an exact argv, never a shell string. See
  [settings.md](settings.md).

Either way it is a normal tmux client with its own terminal, clearly apart
from Dreamer's pane rendering. It does not count as Dreamer drawing these
screens.

## Decorations

Lines that a [filter](filters.md#decorations) marks are drawn over the
grid:

| Style | Drawn as |
| --- | --- |
| `highlight` | A wash in the accent color across the line |
| `dim` | The terminal's background over the line, partly see-through |
| `fold` | The line covered, with `⋯`; the row stays, so nothing below moves |
| `badge` | The badge text at the line's right edge (the filter's name if it has none) |

A mark is drawn only while the line it names still holds the marked text
at the width it was marked at. A view that has not caught up, a reflowed
pane, or a line that has scrolled away draws nothing rather than marking
the wrong line. "Show or hide decorations in this pane" in the palette
switches them per pane, in this window only. Drawing never changes what
the program wrote, the daemon's mirror, or what tmux shows; copying text
copies the line as written.

The workspace lists marks for the panes it shows when a
`decorations.changed` event names them. Panes of a host opened through
the coordinator show none: the host's events are not relayed.

## Sidebar, status, and the saved arrangement

- **Sidebar.** Cmd-Shift-S on macOS, Ctrl-Shift-S on Linux, or "Toggle
  sidebar (hosts and apps)" in the palette opens or closes a narrow
  sidebar with every host's state in full and what installed packages
  put there ([Contributions](#contributions)). Sessions are in the place
  strip.
- **Status.** The tab strip says something only when something is not
  normal: "connecting…", "reconnecting: why", "could not start dreamerd:
  why" (see [daemon.md](daemon.md#files)), "N panes catching up"
  while panes resynchronize, or "N panes not updating; trying again"
  for panes that could not: each is started over after a second, then
  after longer waits, up to half a minute, until it follows again.
  After a message tmux had put over a pane is gone
  ([below](#what-the-workspace-does-not-draw)), the strip says its last
  line, "tmux showed: 'layout.sh' returned 1", for half a minute.
- **An agent asks.** When an agent wants to act in a pane or window it did
  not create, every window's tab strip shows the question, for example
  "pi asks to close window @3", with **Allow**, **Always here** (later
  actions in the same panes run without asking; not offered for closing,
  which always asks) and **Deny**. The command palette lists the same
  answers while a question waits. With several waiting, the oldest is
  shown with a count. Unanswered for 60 seconds, the action is refused.
  `dream approvals` answers from a shell
  ([grants.md](grants.md#act-levels-and-approvals)). A remote host's
  questions are answered on that host.
- **The environment.** When something that arrived with a restore, a
  pull or a clone waits for approval, the tab strip says how many
  ("2 arrivals wait for approval"); "Approve what arrived…" in the
  palette lists them. After a save, a restore or an approval from the
  palette it says how that went, until the palette opens again.
  Ordinary unsaved changes are not shown.
- **Saved arrangement.** Every open window is remembered: the host and
  session it shows, whether its sidebar is open, and where it was on
  screen. A window that showed a host connects to it again. The next
  launch opens all of them again, each on its own session. A window you
  close is not reopened, unless it was the last one open; quitting keeps
  them all. The list is kept in `desktop.yaml` in the desktop state
  directory: `$DREAMER_DESKTOP_STATE_DIR`, else `$XDG_STATE_HOME/dreamer`,
  else `~/.local/state/dreamer`. That is apart from preferences
  (`dreamer.yaml`) and from everything on the host. The app writes the
  file off the UI thread, one write at a time, and every write carries
  every window's entry, so windows saving at once never drop each other's.
  A file from an earlier version, which held one window, opens that one
  window. You are not meant to edit the file.
- **No stale ids.** tmux ids belong to one run of a tmux server (its
  incarnation, reported in the topology). A saved session id is reused
  only for the same incarnation. After the server restarts, the session is
  found again by name, and otherwise the first session is shown. An id
  from another server is never reopened.

## A harness in a pane

Your agent harness (pi by default; see
[agents.md](agents.md#a-harness-in-a-pane)) runs in an ordinary tmux pane.
Open one wherever you want it, and as many as you want:

| Palette command | Does |
| --- | --- |
| Open harness beside this pane | Splits the focused pane side by side and starts the harness in the new pane, in the focused pane's directory |
| Open harness in a new window | Starts the harness in a new tab (tmux window) of the session shown |

Neither has a shortcut. Both start the harness `agents.default` names.
`dream agents open` does the same from a shell, and can name another
harness ([cli.md](cli.md#open-a-harness)); typing `dream agents pi`,
`claude`, `codex`, or `opencode` at a prompt works too.

- The new pane takes focus. It is a pane like any other: split it, zoom
  it, move it with tmux, close it by ending the harness. Every tmux client
  sees the same layout.
- In a window that shows a [remote host](#remote-hosts), the command goes
  to that host's daemon: the harness is the host's, started with the
  host's settings, in a pane of the host's tmux.
- pi's `@pane` attaches the text of the pane you were in before pi's
  ([pi.md](pi.md#pane-context-and-send-to-pane)).
- The daemon starts the pane (`agents.open`); the window follows the
  topology. Dreamer never changes tmux's configuration.

## Windows

Each desktop window shows one tmux session, and windows behave as a
terminal's do:
- **New Window** (Cmd-N, Ctrl-Shift-N) opens another window on a **new
  tmux session**: a fresh shell in your home directory, in a session named
  after the machine. It never reuses a session another window shows. The new window
  opens a little below and to the right of the active one.
- **Tabs are tmux windows.** New Tab (Cmd-T) adds a tmux window to this
  window's session; Next Tab and Previous Tab switch between them.
- **Two windows show the same session** only if you pick it in one of
  them from the sidebar. They then show the same tmux windows and panes.
- **Close Window** (Cmd-W, Ctrl-Shift-W) closes the desktop window only.
  Its tmux session, panes, and programs keep running, and the sidebar of
  any window can show the session again. Quitting closes every window the
  same way, and the daemon keeps running.
- **When the last shell exits** (Ctrl-D or `exit` in the last pane of the
  last session), Dreamer's tmux server ends and the windows that showed it
  close, as a terminal's window does. The daemon starts the server again
  with a new session, which the next window shows. A session that ends
  while others remain does not close its window: it shows another one.
- On Linux the app quits when its last window closes. On macOS it stays in
  the Dock, and clicking the icon opens a new window.
- The window title follows the focused pane's title.
- `window.decorations: none` in [settings](settings.md#window-decorations)
  hides the title bar and the close, zoom, and minimize buttons; the tab
  strip still moves the window.

## Menus and shortcuts

Commands, their shortcuts, and the macOS menu bar come from one table
(`crates/app/src/keymap.rs`). macOS uses Cmd; Linux uses Ctrl-Shift, so
plain Ctrl and Alt combinations (Ctrl-C, Ctrl-W, Ctrl-Q, …) always reach
the program in the pane. Every menu command is also in the
[command palette](#command-palette), so a command with no Linux shortcut
is still a few keystrokes away.

| Command | macOS | Linux |
| --- | --- | --- |
| About Dreamer (name and version) | (menu) | (palette) |
| Settings…: open `dreamer.yaml` | Cmd-, | (palette) |
| Quit | Cmd-Q | Ctrl-Shift-Q |
| New window (a new session) | Cmd-N | Ctrl-Shift-N |
| New tab (a tmux window in this session) | Cmd-T | Ctrl-Shift-T |
| Split right | Cmd-D | Ctrl-Shift-O |
| Split down | Cmd-Shift-D | Ctrl-Shift-E |
| Close window | Cmd-W | Ctrl-Shift-W |
| Next tab, previous tab | Cmd-Shift-], Cmd-Shift-[ | Ctrl-Shift-PageDown, Ctrl-Shift-PageUp |
| Next host, previous host (this machine is one of them) | Ctrl-Cmd-], Ctrl-Cmd-[ | Ctrl-Alt-Shift-PageDown, Ctrl-Alt-Shift-PageUp |
| Copy the selection | Cmd-C | Ctrl-Shift-C |
| Paste | Cmd-V | Ctrl-Shift-V |
| Cut, select all (in a [web pane](#web-panes) only) | Cmd-X, Cmd-A | Ctrl-Shift-X, Ctrl-Shift-A |
| Find in the focused pane | Cmd-F | Ctrl-Shift-F |
| Command palette | Cmd-Shift-P | Ctrl-Shift-P |
| Sidebar | Cmd-Shift-S | Ctrl-Shift-S |
| Zoom the focused pane | Cmd-Shift-Enter | Ctrl-Shift-Enter |
| Focus the pane to the left, to the right, above, below | Cmd-Alt-Left, Cmd-Alt-Right, Cmd-Alt-Up, Cmd-Alt-Down | Ctrl-Shift-Left, Ctrl-Shift-Right, Ctrl-Shift-Up, Ctrl-Shift-Down |
| Bigger text, smaller text, actual size | Cmd-=, Cmd--, Cmd-0 | (palette) |
| Full screen | Ctrl-Cmd-F | F11 |
| Hide, hide others | Cmd-H, Alt-Cmd-H | (window manager) |
| Minimize | Cmd-M | (window manager) |

Bigger and smaller text change the terminal font by one point (between 6
and 72) in every window, without changing `dreamer.yaml`; actual size
returns to `font.size`.

The four pane shortcuts move focus by where the panes are in the window,
with no tmux prefix. They are Dreamer's own keys: nothing is bound in
tmux, and your tmux configuration is not read for them or changed.

- **Which pane.** The pane across the divider on that side. Where
  several panes share that side, the one that had the focus last, so
  going left and then right comes back to where you were; otherwise the
  topmost or leftmost of them.
- **At the window's edge** nothing happens. Focus does not wrap around
  to the far side, which tmux's own prefix and an arrow does.
- **From a zoomed pane** the pane on that side in the layout takes the
  focus and the zoom ends, as with tmux's prefix and an arrow.
- **Pinned panes** are passed over unless
  `window.pinned_in_navigation: true`, as "Focus next pane" passes them
  over.
- **Everywhere.** They work from a terminal pane, an app pane, and a web
  pane whose page has the keys, and in a host's window, where the pane
  selected is the host's. On X11 a page that has the keys keeps these
  too, as it keeps Dreamer's other shortcuts (#907).
- **On Linux** a program in a pane does not get Ctrl-Shift with an
  arrow, which some editors use to select by word. tmux's prefix and
  the palette still reach everything these keys do.

Settings… opens `dreamer.yaml` in your editor
(`open -t` on macOS, `xdg-open` on Linux). If the file does not exist, it
is created first with no settings in it, only comments: every setting
takes its default, and `dream config schema` lists them.

The macOS menu bar is short:
- **Dreamer:** About Dreamer, Settings…, Services, Hide Dreamer, Hide
  Others, Show All, Quit Dreamer.
- **Shell:** New Window, New Tab, Split Right, Split Down, Close Window.
- **Edit:** Copy, Paste, Find….
- **View:** Command Palette, Sidebar, Zoom Pane, Bigger, Smaller,
  Actual Size, Enter Full Screen.
- **Window:** Minimize, Zoom, Next Tab, Previous Tab, Pane to the Left,
  Pane to the Right, Pane Above, Pane Below, Next Host, Previous Host,
  Bring All to Front, and the list of open windows, which macOS keeps.

Each item shows its shortcut. Linux has no menu bar.

### Context menu

A right click in a terminal pane opens a small menu, drawn in the theme:
Copy, Paste, New Window, New Tab, Split Right, Split Down, and Command
Palette, each with its shortcut. When the program in the pane has turned
on mouse reporting, a right click goes to the program instead, and
Shift-right-click opens the menu. A click elsewhere or any key closes it.
It is the same on macOS and Linux. App panes draw their own views and
have no context menu.

## Find

Cmd-F (Ctrl-Shift-F on Linux) opens a find bar over the focused pane. It
searches that pane's history and screen in the window's own mirror. The
daemon is not asked, and nothing is sent from another machine.

- **Typing** is the query, and the search runs after a short pause. While
  the bar is open, no key reaches the program.
- **Case** matters only when the query has a capital letter. Alt-R
  switches to a regular expression (shown as `.*`), matched in linear time.
- **Moving:** Enter or Up goes to the previous (older) match, and
  Shift-Enter or Down to the next. Each move scrolls the match into view.
  The bar shows `3 of 17`.
- **Highlights:** matches in view are highlighted, and the current one is
  outlined in the accent color. They are view state, like a selection:
  the terminal and what tmux shows are unchanged.
- **New output:** when output arrives, or the pane is resized or
  re-checkpointed, the search runs again. The current match is kept if it
  still exists, without jumping.
- **Escape** closes the bar and clears the highlights.
- **Busy panes:** with `render.frames: on` (the default), a pane that writes fast may
  be drawn from the daemon's screen frames. Opening the bar, selecting, or
  scrolling back brings it back to its own mirror first, so the search
  and the selection are the same as on any other pane
  ([settings.md](settings.md#screen-frames)).

**Bounds**
- The newest 100,000 rows and 16 MiB of text are searched, and at most
  5,000 matches are kept. When a bound cuts the search short, the count
  shows `+`.
- The matching runs on a thread of its own, never on the UI thread or the
  thread that forwards input. A new query stops the search before it.
- A pattern the match stage refuses (over 4 KiB, or too large to compile)
  is shown in the bar as the reason.

Search across panes and hosts is `terminal.query` ([taps.md](taps.md#queries)),
bounded on the daemon. An inspector pane uses it.

## Remote hosts

A window can show a remote host's tmux, reached through the local daemon's
coordinator over SSH ([remote.md](remote.md)). Topology, pane output,
typing, pastes, and actions go through the same local connection, routed
with `hosts.watch`, `hosts.subscribe`, and `hosts.call`.

- **Place strip.** Every host this machine is connected to, is
  connecting to, or tried and could not reach has a tab beside this
  machine's, with a mark for its state: `●` live (in the host's
  colour), `◐` connecting, `○` failed. A profile nobody connected has no
  tab: connect it from the sidebar's Hosts section or the palette. A host that is not live also says why in a word:
  connecting, retrying (with the attempt count), verify, install, or
  failed. Clicking a host connects it unless it is live and shows its
  tmux in this window; clicking this machine's tab comes back. The window stays
  where it is: only its panes, windows and sessions change. With Cmd held
  (Ctrl on Linux) the host opens in a window of its own instead.
- **A colour per host.** A window that shows a host draws its lines in
  that host's colour instead of the accent: the line under its tab in the
  place strip, the line on the active window's tab, and the focused
  pane's frame. The colour is one of the scheme's cyan, magenta, green and
  yellow, picked by the host's name, so a host keeps its colour and two
  hosts can share one. A window on this machine keeps the accent.
- **A host that needs you.** A host that failed on authentication or its
  host key says "verify": the click opens a local tmux window running
  `dream hosts verify NAME`, where SSH asks its questions
  ([remote.md](remote.md#first-connection)). A host whose server is
  missing or does not match this version says "install"
  ([remote.md](remote.md#installing-a-server)). Both work from a window
  that shows this machine.
- **Sidebar.** Its Hosts section lists the same hosts with the state in
  full (the failure kind: auth, host key, …) and the same clicks. The
  list is read once a second.
- **Keys.** Next host and Previous host (Ctrl-Cmd-] and Ctrl-Cmd-[;
  Ctrl-Alt-Shift-PageDown and PageUp on Linux; also in the Window menu)
  show the next place in this window, in the place strip's order: this
  machine, then each host, and around. "Show host here…" in the palette
  takes a host's name, or `local`.
- **Palette.** "Open host in a new window…", "Reconnect host…", "Verify
  host in a terminal (host key, passphrase)…", "Install or update the
  server on a host…", and "Disconnect host…" take the host's name. Disconnecting
  closes SSH; the host's daemon, tmux, and programs keep running.
- **Launch.** `dreamer --host NAME` opens a window on that host,
  connecting it first.
- **A host that cannot be reached.** A window on a host with nothing to
  show says so where the panes would be: that it cannot reach the host,
  SSH's own reason, and whether Dreamer keeps trying or what it needs
  (your answer to SSH, or the server installed there). Under that,
  **Back to this machine** shows this machine in the window, and **Try
  again** connects once more. The place strip keeps this machine's tab,
  and Next host and Previous host step from there as from anywhere.
- **Stale.** While the host is not live, the window's tab strip says
  "reconnecting: host NAME: why", and the panes keep their last content.
  When the host comes back, panes resume from the host's journal (no new
  checkpoint when its daemon kept running) and typing works again. Input
  sent while the host is down is dropped, never replayed later.
- **Web pages.** A web pane in a host's window is drawn here. With
  `pages: host` in the host's profile, everything it loads goes through
  the host; otherwise only the host's own loopback does
  ([web-panes.md](web-panes.md#pages-of-a-remote-host)). The profile form
  does not show the key: write it in `hosts.yaml`.
- **Title.** The window title starts with the host's name.
- **App panes.** A host's app panes and view panes are drawn natively,
  as local ones are, and keys and clicks reach the app on the host. A
  `terminal` node shows the host's pane. A `web` node whose page is on
  the host's loopback is drawn through a forward, as a web pane's is; it
  is a plain page, with no bridge to its app. A `web` node with any other
  address is not drawn: the address is the host's app's to choose, and
  nothing it names is loaded from this machine.
- **What differs from a local window.** The fallback attach command for floating panes and tmux modes is not offered
  yet, because a local `tmux attach` cannot reach a remote server. In an
  app pane, a page from the app's own package and an `image` are files on
  the host and are not drawn; a transcript or log bound to a stream of
  the host's daemon is not followed.

**Profiles.** "Add a host profile…", "Edit a host profile…", and "Remove a
host profile…" in the palette change `hosts.yaml`
([remote.md](remote.md#profiles)). Add and edit open a short form, one
field at a time:

- name (required);
- SSH destination (required);
- remote `dream` path (blank: the installed one, else `PATH`);
- remote tmux socket name (blank: the default);
- tags, comma separated.

Enter moves to the next field, Up and Down move between fields, and the
last Enter saves. The new file is checked with the same rules as reading
it before anything is written. A refused profile reopens the form with the
reason, and the file stays as it was. A destination whose name SSH cannot
find (asked of your own `ssh`, with no questions and a wait of a few
seconds) is refused that way once, with SSH's words; Enter again, with
nothing changed, saves it anyway, for a machine that is only away. Any
other trouble reaching it (a host key, a passphrase, a machine that is
off) is not looked at here: the profile is saved, and the first
connection says it. Saving keeps the file's leading
comments and the order of the profiles. Settings the form does not show
(the remote tmux executable, a socket path, the workspace, the reconnect
policy) are kept from the profile being edited. Removing a profile never
touches the host. The daemon reads the file on use, so changes need no
restart. Comments between profiles are not kept.

## App panels

An [app package](termapp.md) can be shown as a native panel beside the
panes, as well as running as a pane app. "Open an app package as a
panel…" in the palette asks for the manifest's path (`~/` works). The
desktop draws the package's view itself (table, list, log, text, form,
gauge, or chart) from the same model `dreamer-termapp` draws in a pane,
the `app-model` crate. Input while the panel has focus (click it)
goes to the app as described in [Input in app views](#input-in-app-views),
with the same names and the same commands as in a pane.

The model runs on a thread of its own, with its own connection to the
local daemon, and reloads the package when its files change. That
connection gives up the user's grant at once and keeps only the
package's `capabilities` (plus `events.subscribe` when a source follows
events), with every pane in scope (see [grants.md](grants.md)). So a
panel can do no more than its manifest declares, and a reload cannot
widen that; reopen the panel after adding a capability.
Nothing from the package runs on the UI thread or while drawing. `q`
(or Esc in a form) ends the app; "Close the app panel" removes it. One
panel is shown at a time.

### App panes

A pane whose program is a registered app host (an app package started
with `dream app launch` or `dream app run`, see
[termapp.md](termapp.md#app-panes)) is drawn natively, in the pane's own
cell rectangle, instead of its terminal: the same table, list, log,
text, form, gauge, chart, or agent view as a panel, and the text, input,
and status components of a view tree
([termapp.md](termapp.md#text-input-and-status-components)). Any number of app
panes can be shown, in any window, and they follow splits, resizes,
zoom, and tab switches like terminal panes, because tmux still owns the
pane and its layout. A plain tmux client attached to the same session
sees the app's text interface in that pane.

The desktop runs none of the package. Each app pane's view has a thread
of its own that follows the view tree the pane's host publishes through
the daemon, the whole tree once and then only what changed
([topology.md](topology.md#app-panes)), and sends the input made while
the pane has focus back to the host (`apps.input`), where keys act
exactly as keys typed in the pane.

Focus moves between terminal panes and app panes the same way:

- A click on a pane focuses it and makes it tmux's active pane.
- When tmux selects another pane of the window shown, focus follows:
  `select-pane` from any client, the palette's "Focus next pane", the
  shortcuts for the pane on a side, or tmux's prefix and an arrow typed
  here. In an app pane the prefix works
  as in a terminal pane: the key after it runs your tmux binding for it,
  asked first by the window if it asks, and the prefix and `]` pastes
  tmux's newest buffer into the focused input
  ([input.md](input.md#in-an-app-pane)). In a web pane the prefix works while the page has the keys, so
  the prefix and an arrow leaves a page as it leaves a terminal
  ([input.md](input.md#in-a-web-pane)).
- Dreamer's shortcuts (the palette, zoom, splits, Find, and the rest
  in [Menus and shortcuts](#menus-and-shortcuts)) work whichever kind of
  pane has focus.

The desktop draws the tree's layout ([termapp.md](termapp.md#view-trees))
natively: splits by their sizes with a divider, tabs with the active
page, titled nodes in a frame that is highlighted while the node has
the focus.

A `terminal` node ([termapp.md](termapp.md#terminal-and-image-components))
is drawn with the same terminal renderer as a terminal pane, at the
terminal font, from the desktop's own replica of the pane. The pane is
followed on a thread of its own, as a terminal pane is, while the node is
shown (not on a hidden tab). It is read only: keys, clicks, and the
wheel never reach the pane shown. The pane is drawn from its top left
and cut off at the node's edges. A node the host marked refused shows
`refused:` and why, and the desktop does not follow that pane.

An `image` node's file is read and decoded off the UI thread, then drawn
at the image's size, shrunk to fit the node. Until then the node shows
the image's name; when the file cannot be decoded, why. The desktop only
reads the file the host resolved in the app's package, and only a PNG
or JPEG of at most 8 MiB. Each table, list, and scroll node keeps its scroll position
by its key when the tree changes, and a table or list scrolls to its
selection only when the selection moves. A host that publishes no tree
(an older one) is drawn from its model as before.

A `transcript` or `composer` bound to an agent session, and a `log`
bound to a tap ([termapp.md](termapp.md#bound-streams)), are drawn from
the stream itself: the pane's view thread follows it on the desktop's
connection for the app (`for_pane`), so the daemon checks the app's
grant too, and the tokens never pass through the host. The transcript is
drawn as cards (your prompts, the answer as markdown as it streams,
thinking folded until clicked, tool calls with their output, approval
requests with a button per answer, the plan) above its state and usage,
and follows the newest while it is scrolled to the bottom; it builds at
most its newest 600 lines per frame. An approval card's buttons answer
for the app (`agent.sessions.approve` or `deny` with `for_pane`), which
its grant must allow. The composer has Send, Stop while a turn runs,
Attach selection, and its attachments, each removed with a click;
Shift-Enter starts a new line.

When the host stops (the pane stays open, for example with
`remain-on-exit`), or the daemon cannot be reached, the pane keeps
showing the last view, with `stale:` and the reason in its status line.
When a pane's program becomes an app host, or stops being one, its view
is replaced on the next topology update. A host's app panes are drawn the same way: the tree and the input
travel through the local daemon to the host's
([Remote hosts](#remote-hosts)).

A live preview (`dream app preview DIR --open`,
[termapp.md](termapp.md#live-preview)) is an app pane like any other:
its host runs the app from its fixtures and starts it again when the
package changes, and the pane follows the new tree.

### Input in app views

App panes and app panels take input through the same policy as terminal
panes:

| Input | In an app view |
| --- | --- |
| Arrows, Enter, Esc, Tab, Backspace, Delete, Home, End, Page Up/Down, F-keys, Ctrl combinations | A key by the model's names (`Up`, `Enter`, `Ctrl-c`) |
| Text, Space included | Comes through the platform's text input, so IME composition works: the composition is shown at the bottom of the view and only committed text is sent. It goes into the focused input as one edit (a text or number field, an `input` or `composer` component, or an agent's prompt); in a view with no input it is the keys it is made of (`j`, `q`, a command's key) |
| Cmd-C (macOS), Ctrl-Shift-C (Linux) | Copies the lines selected with the mouse; with none, the selected row of the focused table or list (a table's columns separated by tabs), the focused form field or `input`, the focused `select`'s option, a text view's text, or an agent view's latest answer. The copy goes to the clipboard and, with `clipboard.tmux` `sync` or `to_tmux`, becomes tmux's newest buffer |
| Cmd-V (macOS), Ctrl-Shift-V (Linux) | Pastes the clipboard into the focused input as one edit: line breaks become spaces, other control characters are dropped. A view with no focused input takes no paste, so a paste never runs a command |
| Click | Selects a table's or list's row, or focuses a form field; presses a `button`, flips a `toggle`, picks a `select`'s option, or focuses an `input`. In a [view tree](termapp.md#view-trees), the node clicked takes the focus |
| Drag over lines | Selects whole lines (rows, form values, transcript entries, a text view's text, lines of markdown, code, or a diff) of one node for Copy, drawn highlighted. Selection is by line: a part of a line cannot be selected |
| Middle click | Pastes tmux's newest buffer into the focused input (`clipboard.middle_click: off` turns it off) |
| Wheel | Moves the selection of the table or list under the pointer (which takes the focus), one row per step |
| Cmd and Alt combinations | Stay with the desktop |

A pane's host gets text, clicks, and wheel steps as `apps.input` events
with `text`, `select`, or `scroll` instead of `key`; a click or wheel
steps also carry `node`, the key of the tree node they landed on
([termapp.md](termapp.md#app-panes)).

### Contributions

Installed app packages can add palette commands (with keybindings),
sidebar entries, and status items; see
[termapp.md](termapp.md#contributions). Contributed commands follow the
built-in ones in the palette, labelled `<package title>: <command>`.
Sidebar entries and refused packages are listed under Apps in the
sidebar. Status items show at the right of the tab strip, followed by
the last contributed command's outcome. Contributions apply to local
windows only.

## Web panes

A pane can show a web page, drawn by a Chromium component that Dreamer
installs on request. "Open a web page…" in the palette asks for a URL
and opens it beside the focused pane. [Web panes](web-panes.md) covers
opening pages, the browser controls, pages of remote hosts, pages of
apps, what agents may do with a page, and the component itself.

## Command palette

Cmd-Shift-P on macOS, or Ctrl-Shift-P on Linux, opens the command palette;
the shortcut is never sent to the pane. Type letters to filter (each one,
in order, anywhere in a command's name). Up and Down move, Enter runs, and
Escape closes.

| Command | Does |
| --- | --- |
| Split pane right, Split pane down | Splits the focused pane (`split_pane`) |
| New tab (tmux window) | Adds a tmux window at the end of the session (`new_window`) |
| Rename window… | Opens the shown tmux window's name for editing in its tab ([in place](#renaming-in-place)) |
| Rename session… | Opens the shown tmux session's name for editing in the strip at the bottom ([in place](#renaming-in-place)). A name cannot hold `.` or `:` |
| Next tab, Previous tab (tmux window) | Switches tmux windows, wrapping around |
| Focus next pane | Moves focus here and in tmux |
| Focus the pane to the left, Focus the pane to the right, Focus the pane above, Focus the pane below | Moves focus to the pane on that side, here and in tmux ([Menus and shortcuts](#menus-and-shortcuts)) |
| Zoom or unzoom pane | Toggles zoom |
| Open harness beside this pane | Splits the focused pane and starts your harness in the new pane ([a harness in a pane](#a-harness-in-a-pane)) |
| Open harness in a new window | Starts your harness in a new tab (tmux window) of the session shown |
| Toggle sidebar (hosts and apps) | Opens or closes the [sidebar](#sidebar-status-and-the-saved-arrangement) |
| Show host here… (or local), Next host, Previous host | Show another place in this window: see [Remote hosts](#remote-hosts) |
| Open host in a new window…, Reconnect host…, Verify host in a terminal…, Install or update the server on a host…, Disconnect host…, Add, Edit, and Remove a host profile… | See [Remote hosts](#remote-hosts) |
| Close view (programs keep running) | Closes this desktop window only; tmux and every program keep running |
| Kill pane (ends its program)…, Kill window (ends its programs)… | Destructive. Shown in red; the first Enter only asks, a second Enter runs it, and Backspace backs out |
| Show or hide decorations in this pane (filter marks) | Switches drawing [decorations](#decorations) for the focused pane, in this window |
| Open an app package as a panel…, Close the app panel | Shows an [app panel](#app-panels), or removes it |
| Open a web page… | Asks for a URL and opens it in a [web pane](#web-panes) beside the focused pane |
| Pin an app…, Pin a program… | Asks for an installed app's name, or a command, and adds it to `pinned:` in `dreamer.yaml`: a pane at the side of every new tab ([pinned panes](settings.md#pinned-panes)) |
| Show pinned pane…, Hide pinned pane… | Asks for a pin's name and shows or closes its pane in this tab |
| Open window app… | Asks for an installed window app's name and opens its window ([window apps](termapp.md#window-apps)) |
| Show view… | Asks for `INSTANCE [VIEW]` and shows that view in a pane beside the focused one ([view panes](termapp.md#view-panes)) |
| Add Dreamer Web | Adds [Dreamer Web](web-panes.md#dreamer-web), the Chromium component web panes need: a copy already on this machine, else the download (about 150 MB). Only in a build with web panes |
| Set up environment versioning | Makes the configuration directory an [environment](environment.md), as `dream env init` does. The only environment entry until that is done |
| Save environment… | Asks for a message, checks every file, and saves what changed. A file that does not validate is not saved; the tab strip says why |
| Environment changes | Lists what changed since the last save, by kind. Enter or Escape closes |
| Restore environment… | Lists the saves, newest first. Enter on one shows what restoring it would change; a second Enter restores (what is there is saved first), Backspace goes back. Settings and the theme change live |
| Approve what arrived… | Listed while something [waits for approval](grants.md#approval-on-arrival): each thing with what it asks for, and a row for all of them. Enter approves, and the daemon starts it |
| Theme… (colors of the terminals and the window) | Lists every theme with a swatch and previews the highlighted one; Enter keeps it in `dreamer.yaml`, Escape puts the file back ([settings](settings.md#terminal)) |
| New Dreamer window (on a new session), Settings…, About Dreamer, Copy, Paste, Find in pane…, Bigger text, Smaller text, Actual text size, Full screen, Minimize window, Zoom window, Bring all windows to front, Quit Dreamer | The [menu commands](#menus-and-shortcuts) |

The environment entries are for the local daemon: a window on a remote
host does not list them. The daemon runs git; the desktop never does.

No destructive action is hidden behind "close". Every command goes
through the typed actions, and its result shows only in a newer topology.

## How it is built and checked

[Desktop internals](desktop-internals.md) covers frame scheduling, the
renderer, and the checks that drive real windows.
