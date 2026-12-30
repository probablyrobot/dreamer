# Settings

Start with the defaults. As you work, you can change the typeface,
choose a harness, or give a useful app a permanent place in new
windows. Open Settings from the command palette or edit `dreamer.yaml`
directly. Every field is optional.

Run `dream config-dir` to find the directory. On macOS and Linux the
default is `~/.config/dreamer/`. Dreamer uses `$XDG_CONFIG_HOME/dreamer/`
when set, and `DREAMER_CONFIG_DIR` takes precedence over both.
[Remote host profiles](remote.md#profiles) live alongside the settings
in `hosts.yaml`.

## Live, and checked

The file is the one place to configure Dreamer, and changes apply live.
- **Watching.** The daemon and every open window look at `dreamer.yaml`
  and `themes/` once a second.
- **Applying.** A valid change applies at once, with no restart:
  - the terminal theme and cursor reach every running pane, in every
    window, including on other machines;
  - the font, chrome, appearance, window decorations, links, clipboard,
    fallback, and Dreamer Web settings apply in every window;
  - the tier budgets apply to the daemon's panes;
  - pinned panes are added to new windows, and a removed pin's panes
    close;
  - the memory provider applies to the next memory call.
  - the downloads folder applies to the next download in a web pane.
- **Refusing.** A file that does not read changes nothing. Dreamer keeps
  the settings in force, and the window's tab strip says
  `dreamer.yaml not applied: …` with the reason until the file reads
  again. The daemon logs it and publishes a `config.changed` event with
  state `refused`.
- **Not live.** Provider settings apply to the next agent run, agent
  harness settings to the next session, `render.frames` to the panes a
  window starts following after the change, and `web.color` once Dreamer
  restarts.

Two commands help with edits:
- `dream config schema` lists every key: its kind and range, default,
  meaning, an example, and whether it applies live. `--json` gives the
  same as data.
- `dream config check` validates every file in the directory
  (`dreamer.yaml` and the theme it names, every theme file,
  `hosts.yaml`, and the window app layouts in `windows/`) with the same
  parsers Dreamer uses. It exits 1 on any
  problem, naming the file, the key or line, and what is wrong.

Agents can make these changes for you. `dream skills install` gives Claude
Code, Codex, and opencode the `dreamer-config` skill. It describes this loop (look
up, edit, check, and it applies) and what is safe to change.

```yaml
font:
  family: JetBrainsMono Nerd Font Mono   # default
  size: 13                               # points; 6 to 72
  line_height: 1.2                       # multiple of the font's own line height; 0.8 to 3.0
  letter_spacing: 0                      # pixels added to each cell's width; -3 to 10
links:
  schemes: [http, https, mailto]         # default
clipboard:
  write: focused                         # focused (default), allow, or deny
  tmux: sync                             # sync (default), from_tmux, to_tmux, or off
  copy_on_select: false                  # default
  middle_click: paste                    # paste (default) or off
fallback:
  launch: [kitty, -e, "{command}"]       # optional; no default
appearance: system                       # system (default), dark, or light
terminal:
  theme: dreamer-dark                    # optional; default follows appearance; `dream themes` lists all
  cursor:
    style: block                         # block (default), bar, or underline
    blink: false                         # default
tiers:
  cold_after: 30m                        # default; a wait (90s, 30m, 2h) or never
  warm_limit: 128                        # default; a number of panes or none
  warm_memory: 1GiB                      # default; a size (512MiB, 2GiB) or none
pinned:                                  # panes added to every new window
  - run: btop                            # or exec: [...], shell: ..., web: URL
    side: bottom                         # left, right (default), top, or bottom
    size: 8                              # cells (fixed), or 25% (default; a share)
memory:
  provider: sqlite                       # default; or files, or kosmonaut
window:
  decorations: full                      # full (default) or none
  pinned_in_navigation: false            # next pane skips pinned panes
  pane_gap: 2                            # pixels between panes (default 2), or cell
  prefix_hint: true                      # default; keys listed after tmux's prefix
render:
  frames: on                             # off, on (default), or always
  frames_above: 512KiB                   # to frames above this a second
  frames_below: 128KiB                   # back to the stream below this
  frames_dwell: 1s                       # least time on a feed
  frames_hold: 2s                        # on the stream after selecting
env:
  autosave: true                         # default; save the environment when Dreamer changes it
catalog:
  refresh: true                          # default; fetch the app repositories again once a day
tmux:
  server: dreamer                        # dreamer (default, Dreamer's own), default (yours), or a socket name
  # server_path: ~/.tmux-work.sock       # or a socket path, instead of server
  config: none                           # optional; what Dreamer's own server reads: none, or a file
  key_tables: true                       # default; follow tmux's keys bound without a prefix, repeating keys, and modes
web:
  component: ask                         # ask (default), auto, or never
  url: https://example.com/dreamer-web/  # optional; default: the release
  downloads:
    folder: ~/Downloads                  # optional; default ~/Downloads (Linux: the XDG download folder)
  color: srgb                            # srgb (default) or display; applies once Dreamer restarts
```

## Font

The default is JetBrains Mono, IntelliJ's font, patched with Nerd Fonts
icons. Dreamer uses the **Mono** variant, whose icons are one cell wide like
every other character.

These families come with Dreamer, all in the Nerd Fonts Mono variant:

| `font.family` | Font | License |
| --- | --- | --- |
| `JetBrainsMono Nerd Font Mono` (default) | JetBrains Mono | SIL OFL 1.1 |
| `FiraCode Nerd Font Mono` | Fira Code (regular and bold; it has no italics) | SIL OFL 1.1 |
| `Hack Nerd Font Mono` | Hack | MIT and the Bitstream Vera license |
| `CaskaydiaCove Nerd Font Mono` | Cascadia Code | SIL OFL 1.1 |
| `SauceCodePro Nerd Font Mono` | Source Code Pro | SIL OFL 1.1 |

They are inside the macOS app and the generic Linux tarball, with their
license files. The Arch package depends on `ttf-jetbrains-mono-nerd` and
lists the others' distribution packages as optional. Any other installed
font can be named in `font.family`, using the family name the system shows
(on Linux, `fc-list : family`).

If the configured family is not available, Dreamer says so on standard
error and falls back to Menlo on macOS or DejaVu Sans Mono on Linux. It
never substitutes silently.

`font.size` is in points, from 6 to 72. `font.line_height` is a multiple
of the font's own line height, from 0.8 to 3.0, and `font.letter_spacing`
adds pixels to each cell's width, from -3 to 10. Bigger and smaller text
in the desktop ([desktop.md](desktop.md#menus-and-shortcuts)) change the
size in the open windows only and leave the file alone.

## Errors

An unknown key or an out-of-range value is an error that names the file
and the key, with the line and column for a syntax error or an unknown
key. A typo never quietly changes behavior:

- **At startup,** the desktop prints the error on standard error and runs
  with the defaults until the file reads.
- **While running,** the settings in force stay, and the tab strip shows
  the reason ([above](#live-and-checked)).

`dream config check` reports the same errors without starting anything.

## Links

`links.schemes` lists the URI schemes a Cmd-click (macOS) or Ctrl-click
(Linux) on a terminal hyperlink may open. Names are case-insensitive and
written without the colon. Any other scheme, such as `file`, is refused
with a notice. An empty list opens nothing.

## Clipboard

`clipboard.write` decides when a program's clipboard write (OSC 52)
reaches the system clipboard:
- `focused` (the default): only while the window is active;
- `allow`: whenever the daemon addresses the write to this window;
- `deny`: never.

The daemon addresses each write to one window only: the one focused on
the pane. Programs can never read the clipboard. See
[effects.md](effects.md#clipboard-writes-go-to-one-window).

**tmux's paste buffers and the clipboard** (`clipboard.tmux`):
- **A copy made in tmux** reaches the system clipboard. That covers copy
  mode's yank in any tmux client, or `tmux set-buffer`. It obeys `write`:
  with `focused`, only while a Dreamer window is active.
- **A copy made in Dreamer** becomes tmux's newest buffer. That covers
  Cmd-C, a finished mouse selection, and Copy in an app panel. tmux's own
  paste, and plain tmux clients, see it too.
- **Turning it down:** `from_tmux` or `to_tmux` keeps one direction, and
  `off` keeps neither.
- **What the daemon reports:** it says only that a buffer changed and its
  name. Its text is read by the window that puts it on the clipboard, and
  is never in the event log.

## Fallback terminal

`fallback.launch` is the terminal to open when a window or pane holds
something the workspace does not draw, such as floating panes or tmux copy
mode (see [desktop.md](desktop.md#what-the-workspace-does-not-draw)). It is an argv with exactly one
`{command}` element, which is replaced by the words of the `tmux attach`
command. Examples:
- `[kitty, -e, "{command}"]`
- `[alacritty, -e, "{command}"]`
- `[open, -na, Ghostty, --args, -e, "{command}"]`

Without it, the workspace only offers the copyable command.

## Appearance

`appearance` chooses dark or light for the whole window, terminals and
chrome alike:
- `system` (the default) follows the OS appearance at the time the daemon
  and the desktop start (on macOS the system setting; on Linux the GNOME
  `color-scheme`, else dark);
- `dark` and `light` fix it.

Without a `terminal.theme`, it picks `dreamer-dark` or `dreamer-light`.
The chrome is always drawn from the terminals' scheme, so the window is
one theme.

## Terminal

`terminal` sets every terminal's defaults: the color scheme, and the
cursor a program gets until it sets its own (and after it resets it with
`CSI 0 q`).

- `theme` names a color scheme file. `dream themes` lists them all, with
  a swatch, the configured one marked, and yours labelled. Names are
  case-insensitive, and `_` or a space counts as `-`.
  - **From the palette:** "Theme…" in the desktop's command palette lists
    every theme with a swatch, starting at the one in force. Type to
    narrow it. The highlighted theme is previewed: the window at once, and
    the terminals a moment later, because it is written to `dreamer.yaml`.
    Enter keeps it. Escape puts `dreamer.yaml` back exactly as it was.
    Only the `theme:` line changes; comments and every other setting stay.
  - **Built in:** the scheme files that ship with Dreamer. They are
    compiled into the program, so they are always there.
  - **Yours:** files in `<config dir>/themes/` (see `dream config-dir`),
    found by their name without the extension. Three formats are read,
    so the large published collections work unchanged:
    - alacritty-theme TOML (`.toml`), the format of the built-in files,
      and of the alacritty-theme collection;
    - Ghostty theme files (no extension, or `.conf`), as the
      iTerm2-Color-Schemes collection publishes them;
    - kitty theme files (`.conf`), as the kitty-themes collection
      publishes them.

    Drop one in and name it. A file of yours with a built-in's name
    replaces the built-in. A file that does not read (missing colors, a
    bad value) is an error naming the file and line.
  - Only the colors a terminal's defaults need are read: background,
    foreground, the 16 ANSI colors, and optionally the cursor and
    selection colors. Everything else in a file is ignored.
  - **Chrome colors.** A theme file may also style the window around the
    terminals. Anything it does not set is derived from its colors. The tokens are `background`, `surface`,
    `raised`, `divider`, `selected`, `text`, `muted`, `faint`, `accent`,
    `focus`, `danger`, `danger_surface`, `danger_text`, `warning`,
    `warning_surface`, and `warning_text`. An unknown token is an error.

    ```toml
    [dreamer.chrome]            # alacritty-theme TOML
    accent = '#ff8800'
    ```

    ```text
    dreamer-chrome-accent = #ff8800   # Ghostty
    dreamer_chrome_accent #ff8800     # kitty
    ```
  - Without one, the theme follows `appearance`: `dreamer-dark` or
    `dreamer-light`, Dreamer's own, designed with their chrome.
  - With one, the chrome is drawn from that scheme's own colors.
  - The others come from Catppuccin (Mocha, Macchiato, Frappé, Latte),
    Dracula, Nord, Gruvbox, Tokyo Night (night, storm, light), One Dark
    and One Light, Rosé Pine (main, moon, dawn), Everforest, Kanagawa,
    Solarized, GitHub, Ayu, Tomorrow, Selenized, and Flexoki (see
    `THIRD_PARTY_NOTICES.md`).
  - An unknown name is an error that lists the valid ones.
- `cursor.style` is `block`, `bar`, or `underline`; `cursor.blink` is
  `true` or `false`.

A terminal's colors are its state, not a view's. The daemon
applies the theme to every pane's canonical mirror, and every window,
including one on another machine, gets the same colors through its
checkpoint. A program can still change colors for itself (OSC 4, 10, 11,
12) until it resets them.

Scrollback length follows tmux's own `history-limit`, which the mirrors
copy.

## Pane tiers

The daemon keeps a terminal mirror (Warm) for every pane, so a window,
tap, or filter can follow it at once. A Warm pane holds about 1 KiB for
each line of history it keeps: about 2 MiB at tmux's default 2,000 lines.
A pane that nothing follows can go Cold instead. A Cold pane holds no
mirror, keeps running in tmux, and is attached again in tens of
milliseconds when something asks for it ([mirrors.md](mirrors.md#tiers)).

```yaml
tiers:
  cold_after: 30m      # quiet this long, and nothing follows it: Cold
  warm_limit: 128      # at most this many Warm panes that nothing follows
  warm_memory: 1GiB    # at most this much held by all mirrors together
```

- **Followed** means a window shows the pane, or a tap or filter reads
  it. A followed pane is never demoted.
- **Over the limit,** the quietest panes go Cold first.
- **Over the memory ceiling,** the quietest panes that nothing follows go
  Cold until the mirrors are back under it. The figure is an estimate:
  about 1 KiB per 120-column line of screen and history, plus the pane's
  journal. Followed panes count but stay Warm, so they alone can hold
  more. Sizes take `KiB`, `MiB`, or `GiB`.
- **Each daemon applies its own host's file,** so the budgets are per
  host.
- **Turning it off:** `cold_after: never`, `warm_limit: none`, and
  `warm_memory: none` keep every pane Warm.

## Agent harnesses

`agents:` chooses the harness a new agent session runs (pi, Claude Code,
Codex, opencode, or an ACP agent) and how each is started, and pins the pi release
Dreamer installs. See [agents.md](agents.md#settings).

```yaml
agents:
  default: pi                  # pi (default), claude, codex, opencode, or a name below
  approvals: ask               # ask (default) or never: agents act on any pane unasked
  pi:
    version: latest            # latest (default) or a release such as 1.5.2
    model: openai-codex/gpt-5.5  # optional; default: the profile's provider and its default model
    agent_dir: ~/.pi/agent     # optional; default: Dreamer's pi profile
    delegates: [claude, codex] # default; the CLIs pi may hand tasks to, [] for none
  gemini:
    protocol: acp
    command: [gemini, --experimental-acp]
```

`approvals: never` stops Dreamer asking before an agent acts on a pane or
window it did not create, closing included
([grants.md](grants.md#working-without-approvals)). It applies when
saved.

## Pinned panes

`pinned:` lists panes the daemon adds across a side of every tmux window
created from then on: a usage meter at the bottom, notes at the side, a
dashboard page. Each pinned pane is a real tmux pane, so plain tmux
clients see it too.

```yaml
pinned:
  - run: btop          # your shell, with this typed into it
    side: bottom       # left, right (default), top, or bottom
    size: 8            # rows here (columns at a side): a fixed size
  - exec: [tail, -F, /var/log/system.log]   # this program, no shell
    side: right
    size: 30%          # a share of the window (the default is 25%)
    name: syslog       # optional; made from the program or page otherwise
    windows:
      except: [scratch]                     # window names left out
  - web: http://localhost:6006/             # a web pane showing this page
    side: right
    existing: true     # also add it to windows already open
  - app: dreamer.notifications  # an installed app, one instance for every window
    side: left
```

Each pin has exactly one of:

| Key | The pane runs |
| --- | --- |
| `run` | Your shell, with this one-line command typed into it. The shell stays when the command ends. |
| `exec` | This program as the pane's process: a list of arguments, no shell. |
| `shell` | This command with `/bin/sh -c`. The pane closes when it ends. |
| `web` | A [web pane](web-panes.md) showing this page: a full URL with its scheme (`http://localhost:3000/`, not `localhost:3000`). |
| `app` | An installed pane app, by its installed name: a [view pane](termapp.md#view-panes) of one instance of it. `view: NAME` picks the view (default `main`). |

| Key | Meaning |
| --- | --- |
| `side` | `left`, `right` (default), `top`, or `bottom`. The pane spans the window's whole height (left, right) or width (top, bottom); with pins on several sides, a later pin spans what the earlier ones left. |
| `size` | `30%`: a share of the window's width (sides) or height (top, bottom), 5% to 80%. `34`: columns or rows, 1 to 500. Default `25%`. With several pins on one side, each has its own size, and a share is still of the whole window. |
| `name` | Letters, digits, `-` and `_`, unique among the pins. At most 40 characters. Default: the program's name, the page's host, or the app's name, with `-` for any other character (`dreamer.notifications` is `dreamer-notifications`, `example.com` is `example-com`) and `-2`, `-3` for a repeat. `dream pin list` shows each pin's name. |
| `windows.except` | Window names that get no pin. |
| `existing` | `true` also adds it to windows that were open when the pin came into force. Default `false`: open windows are left as they are. |

- **Where it goes.** Every window of every session on the tmux server
  Dreamer drives, except Dreamer's own holding sessions. A new pin is
  added to windows created after it came into force; the first window of
  a tmux server Dreamer started itself counts as new. Focus stays where
  it was.
- **Closing it hides it in that window.** Close a pinned pane (`exit`,
  `kill-pane`, or the program ending) and it stays closed in that window;
  other windows keep theirs. `dream pin show NAME` adds it back to the
  current window, and `dream pin hide NAME` closes it there. Hiding a pin
  and showing it again leaves the window's other pins at their sizes,
  and its other panes the sizes they had when the same pins are shown
  beside it as when it was hidden.
- **Sizes.** A share (`30%`) scales with the window; a number of cells
  is put back when the window is resized (tmux alone would take a shrink
  from the last pane). Resize a pinned pane yourself, or move it away
  from its side, and that window keeps what you did. A changed `size`
  reaches the windows where you did not. A zoomed window is left alone.
- **Too small.** A window whose other panes would keep fewer than 20
  columns (sides) or 5 rows (top, bottom) gets no pin until it is big
  enough.
- **Last pane.** When the last pane of your own in a window closes, the
  window closes with it: no tab is left holding pinned panes alone. A
  pinned pane you moved into a window of its own stays.
- **Live.** A change to `pinned:` applies at once: a new pin goes to new
  windows (and open ones with `existing: true`); removing a pin closes its
  panes in every window.
- **In the desktop.** A pinned pane is drawn quietly: no focus border,
  and its name with "hide" only while the pointer is over it. The
  palette's "Focus next pane" and the shortcuts for the pane on a side
  skip pinned panes unless `window.pinned_in_navigation: true`. The palette pins an app or a
  program ("Pin an app…", "Pin a program…"), which adds it to `pinned:`
  here (and saves the environment when `env.autosave` is on), and shows
  or hides a pin in the current tab ("Show pinned pane…", "Hide pinned
  pane…").
- **What it costs.** A pinned pane is a tmux pane: plain tmux clients
  show it, pane navigation visits it, and zooming another pane hides it.
  A `select-layout` preset rearranges it with the other panes, and it is
  then left where the preset put it.

- **Apps that ship with Dreamer** can be pinned by name with no install,
  for example `app: dreamer.notifications`
  ([agents.md](agents.md#notifications)).
- **Pinned apps.** The daemon runs one instance of a pinned app (it shows
  as `pin.NAME` in `dream app ps`), started with the pin's first pane;
  every window's pane shows a view of that one instance, so what you do in
  one shows in all. The app gets the grant its package declares, as with
  `dream app launch`. Closing its pane in every window leaves the
  instance running while the pin is configured; removing the pin closes
  its panes and stops the instance. An app that is not installed, is a
  window app, or fails its check gets no panes: `dream config check` says why at once, and `dream pin
  list` once a window was to get it.

A window app's window gets the pins like any other window, unless its
`window.yaml` says `pinned: false`.

`dream pin list` shows the pins and the windows they are in.

## Window decorations

`window.decorations` chooses whether desktop windows have the system's
title bar and its close, zoom, and minimize buttons:
- `full` (the default) keeps them. On macOS the buttons sit at the tab
  strip's left; on Linux the desktop environment draws its title bar.
- `none` removes them. The tab strip still moves the window, a
  double-click on it zooms the window, and the window still resizes from
  its edges. On Linux the window asks for client-side decorations and
  draws none.

```yaml
window:
  decorations: none
```

## The gap between panes

`window.pane_gap` is what the desktop leaves between neighbouring panes:

```yaml
window:
  pane_gap: 6
```

- **A number** is pixels, from 0 to 64 and never more than a cell. The
  default is `2`. A hairline is drawn in the gap, and the gap can be
  dragged to resize the panes whatever its width.
  It is the space between the panes' frames: each pane also keeps a
  little room above and below its own rows.
- **`cell`** leaves the whole cell that tmux puts between panes, so
  every pane sits on the cell grid.

Only the desktop's drawing changes. Every pane keeps the columns and
rows tmux gave it, and plain tmux clients show the layout as before.
Because tmux still counts a cell for each gap, moving panes together
leaves a little room over: panes at the right and bottom of the window
are drawn up to a cell wider or taller than their text, in the
terminal's background.

## The hint after tmux's prefix

`window.prefix_hint` says whether the `prefix` label, half a second
after tmux's prefix is pressed, lists what the next key can do
([input.md](input.md#the-hint-after-the-prefix)):
- `true` (the default): it lists the keys your tmux server has for
  moving between panes, zoom, a new tab, the splits, closing a pane,
  renaming, and copy mode.
- `false`: the label stays `prefix`.

A change applies to the next prefix.

```yaml
window:
  prefix_hint: false
```

## Screen frames

`render.frames` says whether a desktop window may show a pane from the
daemon's screen frames instead of following every byte the pane writes
with a terminal engine of its own
([desktop-internals.md](desktop-internals.md#screen-frames)):
- `off`: every pane follows the byte stream.
- `on` (the default): the window tells the daemon it accepts frames.
  Panes start on the byte stream, and the daemon moves a pane to frames
  while it writes fast, and back when it calms.
- `always`: every pane the window starts following is followed on frames.
  This is for checks.

On frames, selecting, scrolling back, searching, and copy mode bring the
pane back to the byte stream first, and keep it there while you use them.

It applies to panes a window starts following after the change.
`DREAMER_RENDER_FRAMES=off|on|always`, when set, comes first.

The daemon's side applies live, to every pane:
- `frames_above` (default `512KiB`): a pane goes to frames once it writes
  more than this a second, measured over `frames_dwell`.
- `frames_below` (default `128KiB`): it comes back to the byte stream once
  it writes less than this. It must be less than `frames_above`, so a pane
  that writes at about one rate does not flip between the two.
- `frames_dwell` (default `1s`): the least time on either feed before the
  daemon switches a pane, and the window its rate is measured over.
- `frames_hold` (default `2s`): how long a pane stays on the byte stream
  after you stop selecting, scrolling back, or searching in it.

Rates are a size a second (`KiB`, `MiB`, `GiB`); times are `ms`, `s`, or
`m`. The defaults come from output rates measured on an M3 Max: typing at
a prompt, `ping`, a build log, and `top` write under 5 KiB/s, a
full-screen program redrawing 30 times a second about 115 KiB/s, and `cat`
of a large file or `seq` 8 to 14 MiB/s. Listing a large directory tree
comes in bursts of up to about 1.4 MiB/s that last a second or less. A
busy full-screen program that redraws in colour without pause (the
benchmark's escape load) writes about 768 KiB/s.

```yaml
render:
  frames_above: 4MiB
```

## The environment

Once `dream env init` has run, the configuration directory is versioned
with git as your environment (see [The environment](environment.md)).
With `env.autosave` on (the default), Dreamer saves it when it changes
it itself: an app installed or rolled back with `dream app`, a theme
kept from the palette. Only the files that change are saved, as
"(automatic)" in `dream env log`; your own edits wait for
`dream env save`. When git cannot save (a merge under way, say), the
change still happens and Dreamer says the environment was not saved.

```yaml
env:
  autosave: false
```

## The app catalog

The daemon fetches your app repositories again once a day, so `dream app
search` knows what they hold now ([app-catalog.md](app-catalog.md)). A
fetch downloads a repository whole and sends nothing about what is
installed. Turn it off to fetch only with `dream app repo update`:

```yaml
catalog:
  refresh: false
```

## What a host connects to

When another machine's Dreamer shows this machine's web pages through it
([remote.md](remote.md#pages-through-a-host)), this machine's daemon
makes the connections. `remote.outbound` says where to:

```yaml
remote:
  outbound: any          # the default: anything this machine can reach
```

| Value | The daemon connects to |
| --- | --- |
| `any` | Anything this machine reaches. Whoever can log in over SSH can already do that (`ssh -D`) |
| `loopback` | This machine's own ports only |
| a list | The loopback, and what a rule matches |

A rule is a host name (`*` stands for any run of characters), an address,
or a range, each optionally with `:PORT`:

```yaml
remote:
  outbound:
    - '*.corp.example'
    - wiki
    - 10.0.0.0/8
    - 192.168.1.7:8080
    - '[fd00::/8]:443'
```

A name rule is about the name asked for; an address or range is about
the address it resolved to. The setting is read live. It is this
machine's, so it is set on the host, not on the machine that looks at the
pages. While `dreamer.yaml` does not read at a start, only the loopback
is allowed.

## tmux server

Dreamer drives its own tmux server, `tmux -L dreamer`, and starts it when
it is not running, so the tmux you run in a terminal is never touched.
`tmux.server: default` drives your default tmux server instead (the one
plain `tmux` uses): its sessions show in Dreamer, and the daemon attaches
one client to each ([daemon.md](daemon.md#control-clients)). Any other
name is `tmux -L NAME`; `tmux.server_path` is `tmux -S PATH`. The `-L`
and `--tmux-socket-path` options come first. The daemon reads this when it
starts: after a change, `dream shutdown` and start Dreamer again.

`tmux.key_tables` says whether a Dreamer window follows the server's
key tables as a tmux client does ([input](input.md#keys-without-a-prefix-repeating-keys-and-modes)):
a key bound without a prefix (`bind-key -n`) runs its binding instead of
reaching the program, a repeating key (`bind-key -r`) repeats without
the prefix for tmux's `repeat-time`, and a mode entered by a key
(`switch-client -T`) holds until it is left. It is on by default. tmux's
own defaults bind no key without a prefix, so it takes keys from
programs only when your tmux configuration or a
[key scheme](key-schemes.md) binds some. `false` keeps to the prefix and
one key after it. The change applies at once, in every window, on the
local server and on hosts.

`tmux.config` is what Dreamer's own server reads. By default
(`dreamer`) it is `tmux.conf` in Dreamer's configuration directory, next
to `dreamer.yaml`: versioned with your environment like the rest of it.
Dreamer writes it when it is missing and never overwrites it, so edit it
as you like; saving it applies it to the running server
(`source-file`), and a server an earlier Dreamer started with other
settings gets it when the daemon attaches. The file Dreamer writes:

| Setting | Why |
| --- | --- |
| `escape-time 0` | Keys reach the program at once; tmux's default waits 10 ms after Escape to tell it from Alt |
| `extended-keys on`, `extended-keys-format csi-u` | Programs that ask for modified keys (Shift-Enter, Ctrl-Tab) get them. The format is for a plain tmux client attached to this server; in Dreamer's own panes a program gets the xterm form whatever it says ([input.md](input.md)). `csi-u` is what pi asks for; with `xterm` it [warns at start](pi.md#the-tmux-key-format-warning) |
| `focus-events on` | Programs learn when their pane gains or loses focus |
| `set-clipboard on` | A program's copy (OSC 52) reaches the clipboard through Dreamer |
| `default-terminal tmux-256color` (`screen-256color` where the system has no `tmux-256color` entry), `terminal-features ,*:RGB` | Italics, true colour and current capabilities |
| `history-limit 100000` | Long agent transcripts stay scrollable (tmux keeps 2000 lines by default) |
| `allow-passthrough on` | Images and other passthrough sequences reach Dreamer |

`user` reads your own tmux configuration instead, found as tmux finds it
(`~/.tmux.conf`, or `~/.config/tmux/tmux.conf`); `none` reads none; a
path reads that file. Your default tmux server, when Dreamer drives it,
is never reconfigured.

[`dream keys`](key-schemes.md) switches Dreamer's own server to a
well-known key scheme and back. It is not a setting: the choice is kept
in the state directory, the scheme is applied after this file, and the
file is never rewritten. It is refused for any server but Dreamer's own.

```yaml
tmux:
  server: default
```

## Dreamer Web

`web:` says how Dreamer adds Dreamer Web, the Chromium component web
panes need, when it is missing ([desktop.md](web-panes.md#dreamer-web)).

- `component: ask` (the default) offers it once at the first start, in
  the tab strip, and in each web pane that needs it. Nothing downloads
  until you click.
- `component: auto` adds it without asking: at the start, and whenever a
  web pane (yours, an agent's, or an app's) needs it. For managed setups.
- `component: never` offers nothing; web panes say it is turned off.
  "Add Dreamer Web" in the palette and `dream web install` still add it.
- `url` is where to download it from instead of the release: the zip's
  address, or a directory's that holds `dreamer-web-<version>-<target>.zip`
  and its `.sha256`, over `https`, `http`, or `file`. `DREAMER_WEB_URL`,
  when set, comes first.

A copy already on the machine is used in place before anything is
downloaded, whatever the setting. A change applies to the next web pane
and the next install; the first-start offer is decided when the desktop
starts.

```yaml
web:
  component: auto
  url: https://downloads.example.com/dreamer-web/
```

## Downloads

`web.downloads.folder` is where a download in a web pane is saved, once
you choose Save in the pane ([desktop.md](web-panes.md#the-browser)). It
is an absolute path, or one from `~/` (your home directory). Without it:
- macOS: `~/Downloads`;
- Linux: `XDG_DOWNLOAD_DIR` from `user-dirs.dirs` (in `$XDG_CONFIG_HOME`,
  or `~/.config`), else `~/Downloads`.

The folder is made if it is not there. A change applies to the next
download.

```yaml
web:
  downloads:
    folder: ~/Downloads/web
```

## Web page colors

`web.color` is the color space web panes draw pages in
([desktop.md](web-panes.md)):
- `srgb` (the default) draws them in sRGB, as the terminals and the
  chrome are. Wide-gamut colors (Display P3 images, video, CSS
  `color(display-p3 ...)`) are clamped to sRGB, so on a P3 display they
  look less saturated than in Safari or Chrome.
- `display` draws them in the display's own color space, so those colors
  keep their saturation on a wide-gamut display. The snapshot shown while
  the palette or a menu covers a page is converted to sRGB before it is
  drawn, so they are clamped for as long as it shows.

In both, colors within sRGB look as they do in the terminals: Chromium
matches its output to the display as the rest of the window does.

Chromium reads it when it starts, with the first web pane, so a change
applies once Dreamer restarts.

```yaml
web:
  color: display
```

## tmux's prefix in web panes

`web.tmux_prefix` says whose tmux's prefix is while a web page has the
keys ([input.md](input.md#in-a-web-pane)):
- `true` (the default): Dreamer's. The prefix and the key after it do
  what they do in a terminal pane (prefix `z` zooms the pane, prefix and
  an arrow moves to another), and the prefix pressed twice gives the
  page one prefix key.
- `false`: the page's, like any other key. A web pane then takes no key
  for tmux; Dreamer's own shortcuts still work in it.

A change applies to the next key.

```yaml
web:
  tmux_prefix: false
```

## Memory

`memory:` chooses what keeps durable memory: `provider: sqlite` (the
default) keeps every memory in one SQLite database for the user on this
machine, `<data dir>/memory.sqlite`, where links are edges that recall
follows. The first time it reaches a scope, it copies in once what
`files` kept there, so memories from earlier versions carry over; the
files are left as they are ([memory.md](memory.md#moving-from-files)).
`provider: files` keeps one markdown file per memory and a `MEMORY.md`
index, under `<config dir>/memory/` for the user and `.dreamer/memory/`
in a project. `provider: kosmonaut` keeps the same on a Kosmonaut server (a build with
the `kosmonaut` feature). A change applies to the next memory call. See
[memory.md](memory.md).

```yaml
memory:
  provider: sqlite
  sqlite:
    path: ~/.local/share/dreamer/memory.sqlite   # default: <data dir>/memory.sqlite
  # provider: kosmonaut
  # kosmonaut:
  #   url: grpc://memory.example:7687    # grpc://host:port, or unix:/path
  #   tls: true                          # default; false only to localhost
  #   token_env: KOSMONAUT_TOKEN         # the variable holding the token, in dreamerd's environment
  embedder:                              # optional, for sqlite and kosmonaut; without it, no vectors
    kind: static                         # static, local, or openai
    path: ~/models/words.vec             # static: word vectors, word2vec text format
    # kind: local
    # command: [my-embedder, --json]     # local: JSON texts in, JSON vectors out
    # dimension: 384
    # timeout: 30s                       # default
    # kind: openai
    # model: text-embedding-3-small      # openai: OpenAI's embeddings API
    # key_env: OPENAI_API_KEY            # the variable holding the key, in dreamerd's environment
    # url: https://api.openai.com/v1     # default; https, or http to localhost only
    # dimension: 512                     # optional; the model's own length by default
    # timeout: 30s                       # default; each request
```

The embedder used to be under `memory.kosmonaut.embedder`. That key is
still read for now, and `dream config check` prints a note saying to
move it; setting both is an error.

`sqlite.path` and `embedder.path` are absolute or start with `~/`. The `openai`
key is read only from the environment variable `key_env` names, never
from a file or keychain, and so is the Kosmonaut server's token
(`token_env`); a `token:` key is refused. See
[memory.md](memory.md#embedders) for what each embedder does, and
[memory.md](memory.md#kosmonaut) for the Kosmonaut server.

## Agent providers

The Claude Code and Codex CLIs need no settings. The API adapters are
used only when configured here, and only when chosen: by name
(`--provider claude-api`), or as `default`. They are never a fallback.
See [providers.md](providers.md).

```yaml
providers:
  default: claude              # claude, codex, claude-api, or openai-api; default: the first ready CLI
  claude_api:                  # the Claude Messages API (metered)
    model: <model id>          # required: there is no built-in model
    key: env                   # env (ANTHROPIC_API_KEY), env:NAME, or keychain
    max_tokens: 4096           # 1 to 200000
  openai_api:                  # the OpenAI Chat Completions API (metered)
    model: <model id>
    key: keychain              # env (OPENAI_API_KEY), env:NAME, or keychain
    base_url: https://api.openai.com/v1   # https, or http on this machine
```

A key never goes in this file: `key` only says where to read it. With
`keychain`, the key is read from the OS keychain under service `dreamer`
and account `claude-api` or `openai-api`. Store it there yourself, for
example `security add-generic-password -s dreamer -a claude-api -w` on
macOS, or `secret-tool store --label dreamer service dreamer account
claude-api` on Linux.
