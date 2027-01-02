# Changelog

What changed in each version of Dreamer, newest first. Numbers in
parentheses are pull requests in this repository. Each version from 0.8.0
on is a [release on GitHub](https://github.com/probablyrobot/dreamer/releases)
with its files; versions 0.1.0 to 0.7.0 were version changes in the tree
and have no release.

Under each version, "Internal" lists changes to the tests, the gate, the
benchmarks, and the release process that do not change what Dreamer does.

## Unreleased

- `dream web install` from an archive address that cannot be opened
  says so on macOS 27.3.1 too. That version's `curl` exits 0 for a
  `file://` address it could not open when told to retry, so the
  install went on and failed on the missing file with `No such file or
  directory`. A download that left no file is now a failed download,
  and says where the archive was looked for and what to set (#941).
  So is one that left an empty file, fewer bytes than the address said
  it has, an archive that does not match its checksum, or a checksum
  that did not come: each stops the install with the address and where
  else to get Dreamer Web (#946).
- tmux's prefix and a digit shows the tab that has that number in the
  window strip. With the windows of several sessions in the strip the
  tabs are numbered along it, while tmux counts each session's windows
  from the start, so the digit went to a window of the session shown
  or to none (`can't find window: 1`). There the desktop now answers
  the key from the strip: the tab with that number is shown, whichever
  session it is in, prefix `n` and `p` go along the strip as Next Tab
  and Previous Tab do, and a digit with no tab says so in the
  window's strip. Only keys whose binding is tmux's own `select-window -t :=N`,
  `next-window`, or `previous-window` are answered this way; a key
  bound to anything else still runs its binding. With one session
  nothing changes. `tmux.key_options` lists these keys as `windows`
  (API 1.100) (#940).
- tmux's prefix does in an app pane what it does in a terminal pane. A
  binding that asks (prefix `,` to rename the window, `x` to close the
  pane, `:` for a tmux command) is now asked and answered, also when
  the answer is typed without a pause; before, the question was dropped and nothing happened. What
  tmux says about a key, why a menu or a chooser is not drawn, and why
  a key could not be sent are now shown, and prefix `[` and
  `=` say that an app pane has neither copy mode nor the buffer list.
  The app's focused input gets none of these keys. The prefix twice
  gives the app one prefix key, as it gives a program or a page one.
  [input.md](docs/input.md#where-the-prefix-is-not-taken) lists where
  the prefix is not taken, and why (#942).
- tmux's question for a key (prefix `:` for a command, `,` and `$` to
  rename, `.`, `f`, the confirmations of `x` and `&`) is asked by the
  window, where tmux asks it: across the strip at the bottom in place
  of the tabs, or across the strip at the top when the server's
  `status-position` is `top`. It was drawn inside the pane that had the
  keys, in a different place for a terminal, a web page, and an app.
  It is now the same place from every kind of pane. The keys are the
  question's until it is answered or cancelled, and it is over when
  the keys leave the pane it was asked from. What tmux says about a
  key (the answer of a command typed at prefix `:`, why a key did
  nothing) shows in the same line for four seconds, and no longer in
  the pane or at the strip's right. `tmux.key_options` gives
  `status_position` (API 1.101) (#947).

## 0.32.0 (2026-12-30)

- The [README](README.md) and new [Dreamer manifesto](docs/manifesto.md)
  introduce Dreamer as an agentic workbench and application framework
  built on tmux. The [guides](docs/README.md) follow a tool from a
  first conversation to a tested, versioned application.
- [Build a training workbench](docs/build-an-environment.md) walks through
  the training monitor with simulated data. Follow a measurement from
  a shell into three native views, save the layout, and recreate it on
  an [SSH host, instance, or container](docs/remote.md#temporary-instances-and-containers).
- The [app guide](docs/apps.md#from-an-experiment-to-production) covers
  testing, permission review, distribution, and rollback. The Linux
  package descriptions, agent plugin, and pi profile now describe the
  workbench and its app tools. MCP and pi now explain how
  `dream app check` catches undeclared API calls before launch.

## 0.31.1 (2026-12-30)

- `dream hosts list` shows the encryption of each live host's connection
  as OpenSSH negotiated it: the key exchange, whether it is post-quantum
  (`mlkem768x25519-sha256`, `sntrup761x25519-sha512`), and the cipher. A
  connection whose key exchange is not post-quantum gets one more line
  saying to update OpenSSH on the host. With `--json` and in the API
  (1.99) these are `HostStatus.kex`, `cipher` and `kex_post_quantum`.
  Dreamer only reports: the daemon runs the connection's `ssh` with `-v`,
  reads the two lines that name the algorithms and discards the rest of
  that output; it does not read or change an SSH configuration and passes
  nothing that affects the negotiation. When ssh reports nothing (a
  connection shared through `ControlMaster`, or an older daemon) the
  line says `not known`. `docs/remote.md` has a section on the
  transport's encryption and on requiring a post-quantum key exchange in
  your own `~/.ssh/config` (#931).
- Six places where the CLI and its documentation disagreed are put
  right. `dream agents open` exits with a failure when the harness did
  not start: it still opens the pane, which says why, and prints the
  pane, and the reason now goes to standard error (with `--json`, the
  answer is printed as before and the command fails too). `dream app
  list` shows the version an app was recorded as, so an app installed
  with `--dev` is `0.1.0-dev.1` there as in `dream app versions` and
  `dream app info`, not its manifest's `0.1.0`; a folder edited by hand
  still shows what its own manifest says. `dream config schema` lists
  the keys of a `pinned:` item (`pinned[].run`, `pinned[].side`, and
  the rest) and the fields of a harness of your own
  (`agents.NAME.protocol`, `command`, `model`, `mode`), in the text and
  with `--json`. `dream` and `dream web` list the same five `dream web`
  commands (`open`, `ps`, `install`, `status`, `remove`). `dream themes`
  says a theme applies at once, as it does, where it said it applied
  when dreamerd starts (#923).

Internal:

- The CLI's tests remove their `drm-*` directories from the temporary
  directory: the registry and verify tests never did, and a test whose
  daemon was still shutting down could leave its directory behind
  (#923).
- The gate waits until its guest sees the programs the host has just
  built before a stage starts there. A stage sometimes failed in under a
  second with "dreamer: No such file or directory" after the host had
  linked the program anew (#636).
- The gate's on-screen stages build one set of packages, so the host
  no longer links `dreamer` anew between stages, and the guest's wait
  for a program reads the file instead of asking whether it is there:
  the first wait did not catch a stage that failed the same way (#636).
- Remote acceptance through real OpenSSH checks that the key exchange
  and cipher in the host's status are the ones `ssh -v` names for the
  same destination (#931).

## 0.31.0 (2026-12-28)

- A Dreamer window follows the tmux server's key tables, as a tmux
  client does. A key bound without a prefix (`bind-key -n`) runs its
  binding instead of reaching the program, in terminal panes and app
  panes. A repeating key (`bind-key -r`) repeats without the prefix for
  tmux's `repeat-time`. A mode entered by a key (`switch-client -T`)
  holds until a key leaves it, and its name shows where the `prefix`
  label does. So the four key schemes of `dream keys` work whole in a
  Dreamer window, `zellij` with its modes among them, and so do your
  own such bindings, on this machine and in a host's window with the
  host's tables. tmux runs every binding itself: the window keeps the
  key table and gives it back with each key, and nothing is added to a
  tmux configuration. tmux's own defaults bind no key without a prefix,
  so with such a configuration no key is taken from programs. Keys
  typed while a key is at tmux wait for its answer and are handled in
  order, and a key that turns out to be unbound reaches the program
  before the keys typed after it. Dreamer's own shortcuts come first.
  `tmux.key_tables: false` keeps to the prefix and one key after it.
  Not followed: the mouse bindings of the root table (Dreamer handles
  the mouse itself), and these keys in a web pane, where the prefix and
  one key after it work and the page has the rest. In a mode the label
  is the mode's name alone; the list of what the next key can do is the
  prefix's. The API is 1.98: `KeyOptions.root`, `PrefixKey.table` and `repeating`,
  and `PrefixKeyResult.table`, `repeat_ms`, `unbound` and `active_pane`
  (#921).
- `dream keys` switches Dreamer's own tmux server to a well-known key
  scheme, and back to your own, in the sessions that are running.
  `dream keys use NAME` applies one of four: `oh-my-tmux`, `sensible` and
  `pain-control`, which are fetched from their projects' repositories on
  GitHub the first time (over HTTPS with your `git`, at the newest
  version tag or the default branch's head, the commit recorded and
  shown, after saying what will be run), and `zellij`, a tmux
  configuration with modes entered by a key, shipped with Dreamer.
  Before a scheme is applied the daemon records the server's key tables,
  options, hooks and the names in its environment; `dream keys own` puts
  exactly that back and says so, or lists what differs. The record is
  made once, before the first scheme, and kept until you are on your own
  keys again, so going back works after the daemon or the tmux server
  was started again, after a scheme's files were deleted, and after a
  scheme failed half way (which goes back by itself); with the record
  lost, the server is set from tmux's defaults and `tmux.conf`, and the
  command says so. The choice is kept across server and daemon starts,
  and `dream keys update` fetches newer versions only when asked. Only Dreamer's own server is ever
  changed: with `tmux.server: default` the command refuses, and
  `tmux.conf` is never rewritten. In a Dreamer window a scheme's keys
  work after the prefix, one key at a time; keys bound without a prefix,
  repeating keys and modes work in a plain tmux client until the desktop
  follows key tables. See docs/key-schemes.md. (#921)
- Moving between panes needs no tmux. Cmd-Alt and an arrow (Ctrl-Shift
  and an arrow on Linux) focuses the pane on that side of the focused
  one, here and in tmux, from a terminal pane, an app pane, and a web
  pane, and in a host's window. The four commands are in the Window menu
  and the palette ("Focus the pane to the left" and so on). Of several
  panes on one side the one focused last is taken; at the window's edge
  nothing moves (tmux's own prefix and an arrow wraps around); from a
  zoomed pane the pane on that side is focused and the zoom ends. On
  Linux a program in a pane no longer gets Ctrl-Shift with an arrow.
  The `prefix` label that shows after tmux's prefix lists, half a second
  later, what the next key can do: the arrows move, `z` zoom, `c` new
  tab, `%` and `"` split, `x` close, `,` rename, `[` copy mode. The keys
  are the tmux server's own (the host's in a host's window), so a key
  you bound shows as yours and a command you unbound is left out; a key
  pressed sooner shows nothing new, and `window.prefix_hint: false`
  turns the list off. `tmux.key_options` names those keys in `everyday`
  (API 1.97); a host with an older daemon keeps the plain label.
  Nothing is added to tmux's key tables or your configuration (#920).
- tmux's prefix works while a web page has the keys. The prefix of the
  pane's tmux server (the host's in a host's window) is Dreamer's there,
  as its own shortcuts are, and the key after it runs tmux's binding as
  in a terminal pane: prefix `z` zooms the web pane, prefix and an arrow
  moves to the pane on that side, and a binding that asks (prefix `x`)
  is asked in a strip over the page. A `prefix` label shows there while
  the key is awaited. The prefix twice gives the page one prefix key,
  and prefix `]` types tmux's newest buffer into the page's focused
  field; prefix `[` and `=` say that a page has no copy mode and no
  buffer list. `web.tmux_prefix: false` leaves the prefix to pages. On
  macOS the prefix must be pressed with Control (tmux's default is); on
  X11 a page still keeps every key (#907). An installed Dreamer Web is
  replaced by this update (#919).
- An agent's grant holds on a remote host as it does on this machine,
  and reaches only the hosts it names. A call that `dream mcp` or an app
  forwards to a host (`hosts.call`) now travels with the caller's grant,
  and the host's daemon checks it as it checks its own connections: at
  `observe` an agent lists and reads panes and jobs on a host and starts
  or changes nothing there, where before `hosts.call` gave it the user's
  full authority on every connected host. `dream mcp --hosts
  NAME[,NAME...]` names the hosts a server reaches and `--hosts all`
  reaches every host; a call for another host is refused with the
  command that adds it. For a registration made with 0.30.0: `dream mcp
  --level L --hosts` (no name) keeps working and means `--hosts all`,
  now at level `L` on the hosts too; `--method hosts.call` without
  `--hosts` no longer reaches a host; and `hosts.call` forwards only the
  methods the grant allows here, so a `host` tool is listed only when
  the grant holds the tool's own method. `hosts` on `find_lines` and
  `list_runs` asks only the hosts the grant names, so a server
  registered with `--level` alone no longer searches connected hosts.
  `dream agents check` and `dream mcp OPTIONS --describe` say which
  hosts a registration reaches. A host whose daemon is older than this
  version cannot check a grant: a narrowed connection's call for it is
  refused with `dream hosts upgrade NAME`. The desktop and your own
  `dream` commands act on hosts as before. `hosts.call` for a profile
  that is not connected says so and how to connect it, in place of `no
  host named`. The API is 1.96: `Grant.hosts`, `grants.call`, and the
  API version in `daemon.version` (#909).
- The agent skills cover what Dreamer gained in 0.29 and 0.30:
  `dream agents check` and what its answers mean, `dream agents open`
  and that the harness drawer is gone, `dream mcp --hosts` and
  `--describe` with what a call on a host may do, what `dream workspace
  check` reports that a machine lacks, a message tmux puts over a pane,
  `dream web ps`, and what an image preview needs on Linux. They no
  longer say that `dream config schema` lists a pinned pane's keys
  (#922).

Internal:

- The web smoke presses tmux's prefix inside a page, through AppKit on
  macOS and given to the window on Wayland: the prefix and `z` zoom and
  unzoom the page's pane, the prefix twice gives the page one prefix
  key and the page sees no other key of those pressed, and the prefix
  and an arrow focus the pane beside it. The gate counts the four
  checks as the group `web prefix`; on X11 they are reported as not run
  (#919).
- The workspace smoke presses the shortcut for a pane beside the focused
  one and the one back, waiting for focus here and tmux's active pane to
  follow, then presses tmux's prefix and waits for its label to list
  `z zoom`. A daemon test splits a private tmux window in four and
  checks the pane on each side, the edges, and each pane zoomed. The
  web smoke waits after the prefix in a page for the pane's label to
  list `z zoom`, a fifth check of the group `web prefix` (#920).
- The workspace smoke binds, on its private tmux server, a key without
  a prefix and a key that enters a mode, presses them in a terminal
  pane, and checks that the binding ran, that the program got no such
  key, that the mode's name shows, and that an unbound key leaves the
  mode. Tests with real daemons and tmux servers follow the `zellij`
  scheme's modes key by key, a repeating key, and a host's root-table
  key (#921).

## 0.30.0 (2026-12-27)

- A harness can tell which of Dreamer's tools reach a remote host and
  what its registration lacks to use them. `dream mcp OPTIONS --describe`
  prints the grant the options give, the hosts Dreamer knows, the tools
  that take `host` or `hosts` (read from the tools' own parameters), and
  that every other tool acts on this machine; `dream agents check` says
  the same for the command a harness has registered, and the server
  tells its client when it connects. A call for a host that the grant
  does not reach, or for a host that is not connected, now ends with
  what to do: the command that adds `hosts.call` and keeps the rest of
  the grant, or `dream hosts connect NAME`. `dream mcp --hosts` adds
  `hosts.list` and `hosts.call` to whichever methods the other options
  give, as `--web-inspect` adds pages; no level's methods change, and
  page access (`web.inspect`, `web.forward`, `web.proxy`) is not part of
  it. `dream agents check` reports a registration with `hosts.call` and
  named panes as not reaching hosts, which is what the daemon decides,
  and no longer calls `dream mcp --web-inspect` narrowed (#884).
- A workspace split whose children all have a percentage may total 100%:
  `size: 70%` beside `size: 30%` is accepted and gives those shares. The
  check refused every total of 100%, so one child had to be left without
  a size. A total above 100% is still refused, and so is 100% beside a
  child with a cell size or without a size (#885).
- `dream agents check [HARNESS] [--json]` shows whether each harness can
  use Dreamer: its program is found, it is logged in, Dreamer's tools are
  connected to it in a pane and at which act level, and the command that
  takes the next step. A connection is reported only from a handshake:
  Claude Code's own check of its servers (`claude mcp get`), or, for
  Codex, the registered `dream mcp` started and asked for its tools.
  Anything else, a custom agent included, is "not verified". The check
  starts no model turn, reads no credentials, and changes no harness's
  settings. `dream config check` points to it (#882).
- `dream workspace check` says what a workspace needs that the machine it
  runs on does not have, without running or creating anything: the
  directories its panes start in, the programs `exec`, `shell`, and `run`
  name, the apps it opens, and the pages that cannot be drawn until
  Dreamer Web is installed. A command a shell has to interpret (a
  pipeline, a variable, a substitution, a builtin) is listed as not
  checked. The report names the machine. `dream workspace up` and
  `restore` print the missing directories, programs, and pages before
  they create the session, and create it as before (#883).
- `dream app preview DIR --png FILE` works on Linux: the desktop writes
  the image of a pane there too. A window on X11 is read with
  ImageMagick's `import`; a window on Wayland is captured with `grim`
  under Hyprland or sway, which say where the window is. When a tool is
  missing, or the Wayland compositor is another one, the answer says so.
  Before, a Linux desktop answered that it captures panes on macOS only
  (#609).
- A page written in Rust calls the API with records of its own: the
  `web-rust` template writes `wasm/src/dreamer.rs` into the crate, a
  module generated from the API schema with one async function per
  method (`dreamer::tmux::topology(&params).await`), each a call of the
  page's bridge under the app's grant. `dream app types DIR` writes it
  again for a package built with `rust-wasm`. `examples/apps/particles`
  uses it, and on an isolated page (`[web] isolated = true`) moves its
  particles with workers that share memory. `dream app check` says, as
  advice, what isolation costs when the package also uses `web.allow` or
  a frame; `dream app publish` checks that a built page is its sources';
  and a crate's `rust-toolchain.toml` and `.cargo/config.toml` count
  among the sources a build is checked against. The docs say what a page
  may use: memory, workers, package size, and how a module starts (#798).
- The frame around the focused pane no longer covers the edge of the
  pane's last column. It was the pane's border: it moved the rows a pixel
  right and down and was painted over their last pixel column, so a
  character in the last column lost its right side, plainly so with a
  small font on a 1x display. The frame is now drawn in the gap between
  panes, and a focused pane's rows are where an unfocused one's are (#904).
- On Linux the renderer places runs of plain text without shaping them, as
  it has on macOS since 0.27.0. On a Ryzen 9 3900X with an RTX 2070 at
  5120x2160, with 15 of 16 panes printing text, the terminal's paint per
  frame (p95) went from 34 to 23 ms on Wayland and from 19 to 13 ms on
  X11, and a key's echo from 73 to 45 ms and from 43 to 34 ms.
  `DREAMER_RENDER_ASCII=off` shapes every run as before (#488).
- A message tmux puts over a pane is shown. tmux shows the output of
  `run-shell`, and `'…' returned 1` when a command it ran for a hook
  failed, in the window's active pane, in its view mode, which the
  desktop does not draw: the pane looked as usual, and since 0.29.1 the
  first key typed removed a message nobody had seen. Now a banner across
  the top of the pane has the end of the message (its last eight lines)
  and says that typing in the pane dismisses it, in a host's window as
  in this machine's. Once it is dismissed, the tab strip says its last
  line ("tmux showed: …") for half a minute (#890).
- A pane in tmux's copy mode or choose tree, started by another tmux
  client, is marked with a banner in a host's window too; only the
  attach command is left out there (#890).
- A focus change or a mouse event in a pane that tmux has in a mode no
  longer goes to tmux as keys of that mode. With tmux's emacs mode keys
  the first byte of such a report, Escape, ended the mode, and other
  bytes could run the mode's bindings (#890).
- The API is 1.95: `Pane.mode_text` has what tmux shows in a pane whose
  `mode` is `view-mode` (#890).
- The harness drawer is removed, with Cmd-J and Cmd-Shift-J
  (Ctrl-Shift-J and Ctrl-Alt-Shift-J on Linux), the View menu's Harness
  Drawer item, and `dream drawer`. A harness is an ordinary pane: the
  palette's "Open harness beside this pane" and "Open harness in a new
  window", or `dream agents open [--pane %N | --session $N|NAME]
  [--harness NAME]`, start the configured harness (or a named one)
  wherever you want it, more than one at a time, and in a host's window
  the host's own. Neither palette command has a shortcut (#889).
- `drawer:` in `dreamer.yaml` no longer does anything. A file that still
  has it is accepted; `dream config check` notes the key, and `dream
  config schema` no longer lists it (#889).
- Harness panes an older version parked in the tmux session
  `_dreamer_drawers` are moved, still running, into a new window of the
  session each belonged to when the daemon connects, and that session is
  removed. One whose session is gone stays in an ordinary session named
  `harness` (#889).
- A harness pane is no longer special: one that nothing shows goes Cold
  when quiet, under the tier policy, like any pane, and `dream workspace
  save` saves it like any pane (#889).
- In pi, `@pane` and `/pane` attach the pane that was active in pi's
  window before pi's own (tmux's last pane) instead of the pane the
  drawer came from. `DREAMER_DRAWER` is no longer set (#889).
- The API is 1.94: `agents.open` starts a harness in a new pane, and
  `Pane.last` marks a window's previously active pane. `drawer.toggle`
  and `drawer.status` remain and always fail with `precondition`;
  `Session.holding` and `Pane.drawer_of` remain and are never set (#889).
- A tmux window that had the desktop's size and lost it gets it back. A
  daemon that had restarted, or had attached to tmux again, could leave a
  window at 80x24 as soon as another window of its session was sized,
  and nothing asked for the size again until the desktop's window was
  resized or showed another tmux window. Now the daemon gives every
  window its owner's size again when it attaches to the same tmux server
  anew, and the desktop that owns a window's size asks for it again when
  tmux shows another: a second later, and less and less often, up to
  twice a minute, if the size keeps being lost. A desktop that does not
  own the size never does, so two desktops showing one window still
  cannot take it from each other (#891).
- A large paste into one pane no longer holds up the other panes of its
  mirror worker while it is encoded. Encoding takes time in proportion to
  the text, 20 to 43 ms for 8 MiB on a Ryzen 9 3900X, and the worker did
  it itself: the echo of a key typed into another of its panes waited
  that long, once for each paste. A paste over 64 KiB now takes only the
  pane's bracketed-paste mode from the worker and is encoded on a thread
  of its own (#636).
- When the daemon does not answer in the time allowed after it was
  started, the error says what the socket last answered and whether the
  process started for it still runs, which tells a daemon that never
  opened its socket from one that opened it and stopped (#636).

Internal:

- The Linux desktop gate runs the web smoke the macOS gate runs, on
  Wayland and on X11, where it captured one page before: Dreamer Web
  added the five ways, a page moved with its pane, input in the page, a
  web app, the browser, an agent's page tools, a page that ends or stops
  responding, pages through a host, and `web.color`. Each group of checks
  is reported by itself, and a check that cannot be made on a backend is
  printed as not run with its reason. `cargo xtask web smoke [--x11]`
  runs it alone on Linux (#903).
- The web smoke clicks its first link until the page changes, and says
  how many clicks that took. The click is made as soon as the page has
  loaded, and the gate's `web` stage failed there three times in eight
  runs with the page unchanged (#636).
- The Linux desktop gate runs the preview check on Wayland and on X11: a
  template app and the charts example drawn as images by the desktop in
  both schemes, and a save shown in the pane within a second. The images
  stay in `target/gate/linux-desktop/preview-<backend>/` (#609).
- The web smoke's WebAssembly stage also checks that the example's
  workers move its particles in shared memory and that its Rust code
  reaches the bridge, and prints what a page may use in Dreamer's
  Chromium (`smoke: web wasm limits:`): how far a module's memory grows,
  how many workers start, and the time to fetch and compile a module of
  8 MiB (#798).
- `cargo xtask gate linux-desktop --headless` runs the Linux desktop gate
  on a display of its own: a headless sway with its own Xwayland, drawn
  by the machine's GPU, so the session can be locked or in use. Its
  report is `<commit>-headless.json`, and says so. `cargo xtask headless-display -- COMMAND` runs any command there,
  such as the GUI bench, whose result then names the display.
  `cargo xtask screenshot` and the gate's web runs capture under sway as
  well as Hyprland (#898).
- A scene's desktop (`cargo xtask screenshot`, the gates' web runs) is not
  reopened after the scene ends. Each web run of the Linux desktop gate
  left a desktop, its daemon and its Dreamer Web processes running (#899).
- Tests with a real daemon and tmux cover a pane's feed that gives up
  resynchronizing and follows again (`DREAMER_TEST_LOSE_FEEDS` makes the
  daemon lose each subscription before its checkpoint), and a view's
  size request that fails and is applied when made again (#891).
- A failed on-screen smoke's last lines are in the gate's failure
  message, from standard error, standard output, and the desktop's log,
  where the desktop sends its standard error when a pipe reads it. A stage
  that failed in a guest says what it wrote last there. The input smoke
  that runs out of time names the step it was waiting for, and the
  workspace stage builds `dreamer-termapp` itself (#871).
- The test of the gate keeping a command's last lines no longer expects
  a line of standard error to come after the lines of standard output.
  The two are read apart, and the test failed once in the Linux job when
  the error line came first and was dropped as the oldest (#871).
- The test of a subscriber that stops reading waits for the end of the
  output before it reads. It waited for a marker that the typed command
  line itself showed, so now and then it read along with the output,
  never fell behind, and failed with no end to its stream. Three other
  tests had the same marker in the line they typed. The test of a
  generated monitor package prints what `dream app install` said when it
  fails (#636).

## 0.29.1 (2026-12-25)

- On macOS the desktop no longer ends with `uncaught foreign exception`
  when Chromium hands an event back to the application, as it does with a
  key a web page left for the menu bar. Chromium's work ran inside a GPUI
  update, so the menu could not be validated: GPUI panicked, and the panic
  could not pass through AppKit. That work now runs between GPUI's
  events, and while Dreamer quits, where it must run inside GPUI, such
  events are not delivered (#888).
- A pane whose view could not resynchronize is started over, after a
  second and then after longer waits, up to half a minute, until it
  follows again. It used to stop for good after five tries in a row (a
  second or two of a daemon or a host losing tmux), black or stale, and
  read as "catching up" until the window was reloaded. The tab strip now
  says "N panes not updating; trying again" for such panes (#888).
- A size the desktop asked for a tmux window is asked for again until
  tmux shows it: three times a second apart, as before, then less and
  less often, up to twice a minute. A request that failed, or three that
  changed nothing, used to be the last, and the window stayed at the
  size tmux gave it (80x24 on a host whose daemon had just attached)
  until the desktop's window was resized. A view that does not own the
  window's size still stops asking (#888).
- Typing reaches the program of a pane that tmux has put in its view
  mode. tmux uses that mode to show that a hook's command failed
  (`'…' returned 1`) and gives the pane's keys to it; the desktop drew
  the program's screen as usual, so the pane looked fine and took no
  typing, and some keys opened a tmux prompt nobody could see, which held
  up the daemon's other tmux commands. Now a key, text, or a paste, and
  the `send_input` and `send_keys` actions, leave view mode first, and
  the daemon's log says what tmux was showing. Copy mode started from
  another tmux client is left as it is (#887).

Internal:

- The gate runs nothing with `TMUX` or `TMUX_PANE` set, so no tmux command
  it starts can act on the server the gate was started from (#876).
- On macOS the gate keeps the display awake and the user marked as active
  while it runs. The screen saver used to cover the later on-screen
  stages when nobody was at the Mac (#876).
- The tests' tmux servers, and the gate's, remove their socket file when
  they stop. tmux leaves it, and tens of thousands had gathered beside
  the developer's own socket (#876).
- The macOS gate can open its windows in a virtual Mac. With
  `git config dreamer.gate-guest NAME`, everything is still built on the
  Mac, and the on-screen stages, the package stage's launch, and a
  release's packaged web pages are drawn in the tart guest `NAME`, so
  the Mac's screen can be locked or in use. The report names the guest
  for each such stage (#855).
- A push or a pull request that changes only the project's own
  documentation (`docs/`, the Markdown files at the top, `LICENSE`,
  `NOTICE`) builds and tests nothing: the push gate runs its policy,
  plugin, and formatting checks, and the pull request's Linux job is
  skipped. Before, only the commit gate skipped them.

## 0.29.0 (2026-12-22)

- A job's pane is set to stay before its program starts. A program that
  ended at once could take its pane, and its output, with it if the
  daemon was slow to tell tmux to keep the pane. If the pane cannot be
  kept, the job is not started and `jobs.start` or `terminal.run` says
  why (#868).
- `terminal.run` answers at once when its pane is gone and says the
  output was lost (`output_lost`). Before, it waited ten seconds and
  answered with no output. The API is 1.93 (#868).
- Typing in one pane is no longer held behind a large paste into
  another. A paste goes to tmux in lines of 2 KiB, not 16 KiB; tmux
  finishes a line before it does anything else, which took about 88 ms
  for the larger lines on the development Mac. `InputResult.batches` is
  eight times larger for the same paste (#873).
- `dream app` shows every option its commands take: `--session` for
  `app view` and `app preview --png`, `--pane`, `--ttl-ms` and `--name`
  for `app run`, `--timeout` for `app verify`, and `--quiet` for
  `app repo update` (#866).
- The documentation says what a pane app does when the daemon restarts
  (it keeps running and reconnects with the grant it had), lists
  `apps.open_window` among the owner's methods, and covers a window
  app's `env`, its default name, and that one pane must show a view
  (#864).

Internal:

- A release can notarize with an App Store Connect API key file
  (`--notarize-key`, `--notarize-key-id`, `--notarize-issuer`), which
  works while the Mac's screen is locked; the keychain profile cannot be
  read then (#860).
- The build report's macOS SDK field is the SDK's version, or "unknown"
  with the reason. In the 0.28.2 report it held a line of `xcodebuild`
  output (#861).
- Tests, the gate, and the desktop's on-screen checks type into a shell
  only when it is at its prompt. Typed earlier, the terminal's echo
  could share a line with the output a check compares (#863, #869,
  #872).
- The Kosmonaut test server is ready when it says it listens. A
  connection its port accepted could come from something else, so a test
  went on before the server had bound (#870).
- The pressure tests run one at a time and no longer time each other,
  and the test of a pane that stays paused uses a smaller backlog (#873).
- The test of a run in its own pane no longer depends on how fast the
  daemon keeps the pane (#862, #868).

## 0.28.2 (2026-12-21)

- A window open on two desktops takes its size from the one you are using.
  Before, the first desktop to open it kept the size, so on a smaller
  screen the panes reached past the window's edge.

Internal:

- The test of tmux's prefix in a host's window turns tmux's automatic
  window renaming off, so a window renamed after its program a moment
  late no longer fails it.

## 0.28.1 (2026-12-20)

- tmux's prefix works in a window that shows a host reached over SSH. The
  prefix is the host's own, the key after it runs on the host, and a
  binding that asks is asked in the pane: prefix `,` renames the host's
  window. Copy mode uses the host's `mode-keys`, and prefix `]`, prefix
  `=` and the middle button paste the host's buffers. Before, the prefix
  and the key after it were typed into the program (#848).

## 0.28.0 (2026-12-19)

- Symbols take the renderer's fast path on macOS too: dashes, quotes,
  bullets and the ellipsis, arrows, geometric shapes, and Braille
  patterns. So do underlined and struck-through runs. With 15 busy panes
  of a full-screen program's output, paint went from 15 to 7.5 ms and
  typing from 29 to 17 ms at the 95th percentile on the development Mac.
- Image animations play (Kitty graphics, `a=f` and `a=a`): each frame is
  drawn when it is due, with no output from the program, in panes
  somebody views.
- An image shows in a pane that was not resized since the daemon began
  following it. Before, such a pane showed no images at all.
- `dream skills status` says whether the agent skills installed for
  Claude Code, Codex and opencode are the ones this version ships, and
  `dream skills install` writes only those that are missing or differ and
  says which. The install script and `dream update` report the same.
- The agent skills cover what Dreamer gained since they were last
  written: pages in Rust built to WebAssembly and what the build needs,
  packing an app, installing from a git repository, updating apps from
  repositories, pinned panes, Dreamer's own `tmux.conf`, what does not
  apply live, the install script's options, Dreamer Web on Linux,
  opencode, and the plugin. They no longer say to uninstall an app by
  deleting its folder.
- A web page whose process crashes is reloaded, at most twice in five
  minutes; after that its pane says what happened and has a Reload
  button. A page that ran out of memory gets one reload, and a page on a
  tab you are not looking at is reloaded when its pane is next shown.
- A web page that stops responding is noticed within about twenty
  seconds, whether or not anybody types at it: its pane offers Wait or
  Stop page. One nobody sees is given one more wait and then stopped.
- Hidden web pages that keep a processor busy are frozen, and unloaded
  when they hold 1 GiB of JavaScript memory or stay busy though frozen.
  They run, or load, again when their pane is shown. A page you are
  looking at is never touched: its pane only says that it is heavy. App
  pages, pages with a download running, and pages an agent is using are
  left alone.
- `dream web ps` lists every web pane's page with its state, its main
  thread's processor time and its JavaScript memory (`web.usage`, API
  1.91).
- When Chromium fails in a way that closes the window, Dreamer opens
  again by itself, at most once in ten minutes; tmux sessions are not
  affected either way. After two such ends in ten minutes, web pages
  wait for a "Load web pages" button instead of loading on their own.
  `DREAMER_NO_REOPEN=1` turns the reopening off.
- With screen frames on, the daemon keeps one copy of each image's
  pixels instead of two. Under a stream of images in 16 panes its peak
  memory was 303 to 337 MiB on the development Mac, where 0.26.0 peaked
  at 428 to 594 MiB (265 MiB with frames off).

## 0.27.0 (2026-12-17)

- On macOS the renderer places runs of plain text without shaping them,
  once it has seen the font shape the same neighbours into the same
  glyphs. The placed glyphs of a run are painted in one layer, which is
  what made this path slower than shaping before. With 15 busy panes of
  plain text, paint went from 7.5 to 4.7 ms and typing from 17.6 to
  7.0 ms at the 95th percentile on the development Mac. Linux keeps it
  off until it is measured there; `DREAMER_RENDER_ASCII` sets it (#834).
- Box-drawing and block characters take the same path, so full-screen
  programs gain as well: with 15 busy panes of such output, paint went
  from 24 to 15 ms and typing from 52 to 29 ms (#839).
- A collector that looks at a pane while its output scrolls no longer
  reports a line as missed or twice (#835).
- The install and packaging pages say how to add Rust's WebAssembly
  target when Dreamer came from a `.deb`, `.rpm` or Arch package (#838).

Internal:

- Three tests wait for what they compare, and two print what tmux and
  the daemon knew when they time out (#836).
- A run whose working directory cannot be read is tested on macOS with a
  stand-in `lsof`. The Linux test looked before the process had made
  itself unreadable and so never checked anything; it now waits, and the
  pull request job fails if the case cannot be made (#837).
- The full workflow builds the headless programs on a host with no
  display libraries, and runs `install.sh` against a real rustup to see
  it add the WebAssembly target (#838).

## 0.26.0 (2026-12-16)

- pi's Dreamer extension has `app_search`, so an agent on pi can search
  the app catalog as one on `dream mcp` can (#822).
- Several pinned panes in one window keep their configured sizes when
  one of them is added, hidden, shown or sized. A share such as `30%` is
  of the whole window for every pin (#823).
- A window closes when the last pane of your own in it closes, instead
  of staying as a tab that holds only pinned panes. That includes the
  tab `dream app preview` opens (#824).
- `dream config check` says apart a pinned app that cannot run and a
  file with a problem (#826).
- Installing the server on a host that has a per-user desktop install
  says, before you agree and in the result, that the server takes its
  place and how to install the desktop again (#825).
- Dreamer Web removes the copies of the app's bundle that versions up to
  0.25.0 left in your temporary folder, once they are a day old (#828).
- A pane that outran its mirror and could not be attached again is
  tried again, after 2 s and then later each time up to 32 s. Before,
  its subscribers received neither records nor an end (#831).
- On macOS a web pane's view leaves the window before its page closes.
  An installed Dreamer Web is replaced by this update (#827).

Internal

- The build report says how the macOS server archive is signed (#829).
- The lagged-subscriber test prints what the daemon knew when no end
  arrives (#832).

## 0.25.1 (2026-12-15)

- Dreamer Web no longer leaves a copy of the app's bundle in your
  temporary folder each time it starts. Each copy was the size of the
  app, and they were never removed. Copies left by earlier versions stay
  until you delete them (macOS: the `dev.dreamer.Dreamer.code_sign_clone`
  folder beside your user cache folder). An installed Dreamer Web is
  replaced by this update (#818).
- The install script adds Rust's `wasm32-unknown-unknown` target where
  rustup is installed, so `dream app build` can build a web app written
  in Rust. It never installs Rust, and `--no-rust-target` leaves the
  target out (#820).

Internal

- `app-model` is published as `dreamer-app-model`, and the gate refuses a
  published crate that depends on an unpublished one (#816).
- A CLI test that fails on a `dream` command prints the daemon's log
  (#817).
- The gate's web smoke fails when a run leaves a copy of the app's bundle
  behind (#818, #819).

## 0.25.0 (2026-12-13)

- The app registry: one list of apps from many authors, kept as a git
  repository of index files. `dream app search` shows its apps as
  `reviewed` or `listed`, and `dream app install ID` fetches the commit
  an entry names and checks the package's SHA-256 before it asks
  anything. An id's namespace belongs to its owner's hosting account. A
  registry whose history was rewritten, or whose list lost a version, is
  refused. A version the registry took back as malicious is held until
  you release it; other revocations warn. Dreamer reads its own registry,
  <https://github.com/probablyrobot/dreamer-registry>, unless
  `dream app repo registry none` or another address says otherwise, and
  `dream registry entry|check|build` are the tools for keeping one (#813).
- `dream app verify` reports on an app before you install it: checks of
  what it asks for, the hosts it reaches, its files and its id, and a
  review by Claude Code or Codex under your own login. The report is kept
  by the package's SHA-256 and shown when that package is installed or
  updated (#812).
- The state directory is made private to you whichever command makes it
  first. After `dream app repo add` had made it, holding an app for
  approval was refused (#813).
- `CHANGELOG.md` lists what changed in every version (#811).

## 0.24.0 (2026-12-13)

- A web app's page can be written in Rust and built to WebAssembly:
  `[build] builder = "rust-wasm"` in `app.toml`, `dream app build`, the
  `web-rust` template, and `[web] isolated = true` for a cross-origin
  isolated page with shared memory. `examples/apps/particles` is one (#800).
- App repositories and search: `dream app repo add|list|remove|update`,
  `dream app search`, and `dream app install ID` from the repository that
  has it. The daemon refreshes the catalog daily unless `catalog.refresh`
  is off, and agents get an `app_search` tool (#806).
- An update of an app from a repository says what the new version asks for
  that the installed one did not, and ids that start with `dreamer.` are
  accepted only from Dreamer's own repository (#805).

Internal

- The gate builds its WebAssembly example with a pinned `wasm-bindgen`
  (#808).
- The query test accepts output that follows a prompt (#759).

## 0.23.0 (2026-12-12)

- Claude Code installed by its native installer is found as a run (#783).
- A window on a host that cannot be reached says why and offers the way
  back (#785).
- A page an agent opens in a tab of its own loads there, and the tab in
  view stays (#790).
- A host install plan says what it leaves of a packaged Dreamer (#788).
- A reloaded declared script is no longer listed with the problem its
  reload settled (#793).
- The main connection stops counting for window sizes with its last sized
  window, and a daemon asked for while the last one stops is started
  (#794).
- The pages on window apps and pins say what the commands do (#792).

Internal

- The Linux desktop gate records a locked session as not run, and the
  install smoke allows a system copy that is linked already (#787).
- The pressure test says where its one slow round trip per reattach comes
  from (#795).

## 0.22.0 (2026-12-11)

- A pane keeps room above and below its rows inside its frame (#777).
- An update keeps Dreamer Web unless the web engine changed (#779).

## 0.21.0 (2026-12-11)

- A tmux window keeps its size when the last Dreamer window leaves and no
  terminal is attached (#765).
- A click in a web page no longer crashes the desktop on Wayland (#763).
- The desktop keeps its standard error and panics in `dreamer.log` when
  started from a launcher (#761).
- A window with no session says why, and what to do (#767).
- The loopback is read as Chromium reads it, and a host's page never loads
  from this machine's own (#770).
- `install.sh` writes Dreamer's skills for the agents that are installed,
  and an update brings them up to date (#772).
- `install.sh` and the README state the requirements, and the installer
  says when tmux is missing or older than 3.8 (#769).
- The bottom strip is always drawn, and the panes keep clear of both
  strips (#774).

## 0.20.4 (2026-12-10)

- The bottom strip is one name and then every window of the machine
  (#756).

Internal

- The workspace smoke steps through both sessions' windows, as the strip
  does (#758).

## 0.20.3 (2026-12-10)

- A window outside the daemon's main session is sized through its own
  session's client (#749).
- The top strip switches machines; sessions sit with the windows at the
  bottom (#750).
- A host's app panes are drawn natively, as local ones are (#751).

Internal

- The pinned-app test waits for a pane's view tag, not only its pin tag
  (#746).
- The hosts test asks its own address for bytes both ways before relying
  on it (#754).

## 0.20.2 (2026-12-10)

- A pane app takes its pane back after the daemon restarts (#741).

## 0.20.1 (2026-12-10)

- A process app's named views have their pages resolved like its main view
  (#736).

Internal

- The gate, the release, and the tests give the same result on any machine
  (#738).

## 0.20.0 (2026-12-09)

- An app's settings and the repository it follows travel with the
  environment (#729).
- `dream env take`: a theme or a workspace from another repository (#731).
- Nothing of a repository runs before the user agrees to install it
  (#733).
- `dream` is found on a host whose SSH `PATH` lacks it, and a name alone
  connects (#727).
- Apps from a repository are chosen one at a time on a terminal (#726).

## 0.19.0 (2026-12-09)

- Apps install from a git repository, and update from it (#724).

## 0.18.5 (2026-12-08)

- A window closes when the last shell exits, instead of moving on to a new
  session (#721).
- A mirror worker no longer sleeps on an urgent message it was just sent
  (#720).

Internal

- Pressure tests time every round trip and name a hung call (#719).
- The taps test's slow reader backs its tap up however the output is paced
  (#718).

## 0.18.4 (2026-12-08)

- Stopping an app instance closes the panes that showed it (#714).
- A burst of pane output is handled as few records, not dozens (#715).
- The mirror router steps aside under steady output, and input asks one
  worker (#716).

## 0.18.3 (2026-12-07)

- The line of a divider drag stays where the gap will be (#711).

## 0.18.2 (2026-12-06)

- Names are edited in place, and the machine in view is a filled tab
  (#705).
- The system font for the window's controls, menus on tabs, and plainer
  tabs (#706).
- A workspace pane can be a web page (`web:`), and a saved session keeps
  its pages (#707).
- Installing an app restarts its running instances; named shell variables;
  calmer agent notifications (#708).
- More room for the terminals, pages that do not take the keys, and page
  apps that fill their pane (#709).

Internal

- Each Kosmonaut test server gets a port of its own (#704).

## 0.18.1 (2026-12-06)

- An installed Dreamer Web for another version is updated at the start
  (#700).
- Sessions are named after the machine, and the desktop renames them
  (#701).
- `dream workspace save` and `restore`: the running sessions as workspace
  files (#702).

## 0.18.0 (2026-12-05)

- Hosts and sessions on top, windows at the bottom, and a host shown in
  the same window (#690).
- A host's web pages can load through the host (`hosts.proxy`,
  `web.proxy`), when its profile says so (#692, #694).
- Forwards and the host proxy get 2 MiB of credit per stream, so one
  download fills the link (#695).
- Switch between this machine and hosts from the keyboard (#696).
- A host's window draws its lines in that host's color (#697).
- A window size that tmux did not take is asked for again (#693).
- Panes no longer free each other's image textures (#687).
- A tmux hook that waits during capture is refused, not mirrored with a
  gap (#688).
- `install.sh` closes the data directory before adding Dreamer Web (#685).

Internal

- The Kitty reply is read across `od` lines, and the workspace size wait
  says what it saw (#686).
- The web smoke says what the web app's page is when it never lists the
  panes (#698).

## 0.17.3 (2026-12-04)

- A pinned pane's `run:` command is typed as written (#679).
- `install.sh` adds Dreamer Web unless `--no-web` (#682).
- `install.sh` installs a pacman package on Arch and Omarchy, and a fresh
  install gets a 0700 data directory (#681).
- Panes are two pixels apart, and `window.pane_gap` changes it (#683).

## 0.17.2 (2026-12-04)

- `install.sh` adds Dreamer Web with `--web` and keeps it up to date on an
  update (#675).
- A hidden page gives the keyboard back (#676).
- `agents.approvals: never` lets agents act on any pane without asking
  (#677).

## 0.17.1 (2026-12-03)

- View panes ask for the whole view after a daemon restart (#672).
- For app authors: a design guide, advice in the check, component
  guidance, and two pattern templates (#673).

## 0.17.0 (2026-12-03)

- `dream env clone`: an environment onto a machine with none (#665).
- `env.lock`: what the environment runs, by content, checked before a
  restore installs it (#666).
- Prepared for publishing: reserved sources, a signature field, and
  `dream app publish` (#667).
- The environment in the command palette (#669).
- Agent runs close their window once the output is read (#670).
- Documentation and skills for the environment (#668).

## 0.16.3 (2026-12-03)

- `dream env publish`, `push`, and `pull`, with a check of what would
  leave the machine (#660).
- The tab strip and the palette ask when an agent waits for approval
  (#661).
- What a restore or a pull brings is off until approved (#662).
- `dream app versions`, `info`, `rollback` to any version, `remove`, and
  `prune` (#663).

Internal

- The release finds the tag's workflow run by listing recent runs (#658).

## 0.16.2 (2026-12-02)

- `startup.yaml`: scripts, collectors, and filters the daemon loads by
  itself, with `dream scripts save`, `dream collect save`, and
  `dream filters` (#652, #655).
- Extensions get a per-machine overlay, and `~` and `${env:VAR}` in
  commands (#650).
- tmux prefix keys that ask a question are asked in the pane (#644).
- Launching a window app again keeps to one window (#645).
- `dream` ends quietly when its output pipe closes (#646).
- `tmux.conf` sets csi-u, so pi does not warn (#649).
- An install restarts the server through launchd too, and says why when it
  cannot (#656).
- Documentation: what survives a daemon restart, and who may manage
  filters (#651); long table rows reworked (#647).

Internal

- Build attestations for the x86-64 Linux files (#642).
- A failed dependency download is tried again, whatever the failure
  (#648).
- The pressure test says how a failed run got there (#653).

## 0.16.1 (2026-12-01)

- Line charts: series, axes, and a legend, drawn natively and in a
  terminal (#630).
- Host usage: `system.usage`, one sampler, and `dream usage` (#631).
- Harness notifications: the event, the list, and `dreamer.notifications`
  (#632).
- Examples and a template: `train-monitor`, `usage`, and
  `--template window` (#633).
- Documentation: an overview, a getting-started tour, an apps guide, a
  shorter agents guide, and window apps and pinned panes in the apps skill
  (#629, #635).

Internal

- Two timing races in tests, and a CI step that hid a failed download
  (#638).

## 0.16.0 (2026-11-30)

- Pinned panes: `pinned:` adds programs and web pages to every new window,
  and they keep their size (#614, #615, #616).
- Apps have named views, each its own tree from the same state (#617).
- App instances that the daemon runs and supervises with no pane, and view
  panes that show one view of an instance and send it input (#618, #619,
  #620).
- Window apps: `window.yaml` opens one window of views and terminals by
  role, and a layout changed by hand is kept in `windows/<app id>.yaml`
  (#621, #624).
- In a workspace, `app:` on a pane runs a pane app, and on a window a
  window app (#625).
- Pinned apps: one instance, and a view pane of it in every window (#626).
- Pinned panes are drawn quietly, and pins are in the palette (#627).
- Instances and view panes come back after a daemon restart (#628).

## 0.15.2 (2026-11-29)

- An older daemon left running after an upgrade is restarted, and an
  update restarts the running server (#589, #592).
- A frame follows the cursor when nothing else changed, and a frame after
  a keystroke is not held to the frame interval (#590, #591).
- Panes take turns on a mirror worker, so a flooding pane cannot hold back
  another's echo (#594).

## 0.15.1 (2026-11-29)

- A local app registry; installed apps are rebuilt from their package
  (#583).
- Keys are never encoded with Kitty keyboard flags, since panes are behind
  tmux (#585).
- Dreamer's own tmux server reads `tmux.conf` in Dreamer's configuration
  directory (#586).
- Typed text queued behind a request goes in one request (#587).

## 0.15.0 (2026-11-28)

- Dreamer drives its own tmux server; the default server is opt-in (#580).
- The environment: `env.toml`, the ignore list, `dream env init`,
  `status`, `save`, `log`, `diff`, and `restore`, and an automatic save
  when Dreamer changes it (#570, #573, #575, #577).
- Apps get semantic versions, namespaced ids, and `[package]` metadata,
  and `dream app pack` makes deterministic packages (#578, #579).
- On macOS, held keys repeat instead of opening the accent picker (#572).
- A pane that keeps outrunning its mirror stays paused and catches up
  lazily; the worker lane is bounded in records (#550, #574).
- tmux output lines are decoded in place (#549).

## 0.14.0 (2026-11-27)

- Busy panes switch to screen frames and back on interaction; frames are
  on by default above 512 KiB/s (#540, #544).
- Mirrors hand records to VT workers in batches (#546).

Internal

- A benchmark that compares Dreamer with other terminals (#541, #542).
- Measurement results and design documents are kept out of the repository
  (#547).

## 0.13.0 (2026-11-26)

- opencode is a built-in harness (#532).
- Screen frames for a pane subscription, and a frame-backed pane view
  (#538, #539).

Internal

- The memory benchmark checks the bound on the footprint on macOS (#531).

## 0.12.1 (2026-11-26)

- Kitty placeholder cells are painted blank (#527).
- Every run is shaped by default; the ASCII fast path is opt-in (#528).

Internal

- The gate finds the theme-switch marker in color-managed captures (#526).
- The release staples a copy when the bundle in the work tree refuses the
  ticket (#530).

## 0.12.0 (2026-11-26)

- Web panes on Linux, with Dreamer Web as a component loaded at run time;
  Linux packages on x86-64 include web panes (#505, #521).
- A host's server is installed from the release when no archive is at
  hand, and there is a macOS server archive (#523).
- A script that feeds a filter its own match trips the breaker (#509).
- Kept workspace panes no longer lose the output of a program that exits
  at once (#510).
- Text and meta taps keep their pane out of the Cold tier (#524).
- Linux executables ship without debug info (#522).

Internal

- Tests for capture races, a restarted tmux server, detached runs, and
  Kitty placeholders and keyboard (#525).
- The web install smoke covers the offer's Add, Later then the pane
  button, and a copy on the system (#520).
- A preview window that is off screen is not run, not a failure (#512).
- The memory benchmark records the daemon's physical footprint (#516).
- Warnings from Rust 1.100 cleaned up, keeping the 1.99.1 pin (#519).

## 0.11.0 (2026-11-25)

- SQLite is the default memory, and Kosmonaut is out of the lock file
  (#501).
- ASCII runs are placed without shaping only when every five-symbol window
  was seen drawn plain (#500).
- `dreamerd` and the crates under it are on crates.io (#503).
- The README has screenshots, and private references are gone (#498).

## 0.10.0 (2026-11-24)

- Documentation for the public repository, an installer for macOS and
  Linux, `dream update`, and an agent plugin (#496).
- `dream`, `dreamer-sdk`, and the crates under them are on crates.io
  (#493, #495).
- `ghostty-sys` links a pinned, hash-checked prebuilt `libghostty-vt`
  from outside the repository (#494).

## 0.9.0 (2026-11-23)

- `.deb` and `.rpm` packages for Ubuntu, Debian, Fedora, and RHEL (#489).
- ASCII runs are drawn without shaping where the shaper would draw the
  same (#491).

Internal

- The release retries GitHub calls, survives a dropped connection, and
  has `--resume` (#490).
- The GUI benchmark has no unfocused-window frame limit and records focus
  (#486).

## 0.8.0 (2026-11-23)

The first release with files on GitHub.

- Every release is Developer ID signed and notarized (#484).
- One tmux control client per session, so panes in every session stream,
  and each client mutes the panes it does not carry (#466).
- The daemon never attaches to a holding session, and a pane it gets no
  output for is not reported Live (#465).
- A host-wide memory ceiling for Warm mirrors, `tiers.warm_memory`; the
  journal and held-output budgets count memory, not payload bytes (#472,
  #474).
- Replicas build frames as the view takes them, and the mirror router
  drains held output on a steady timer (#467, #471).
- Agents searching every pane leave out their own (#464).
- `hosts.unforward` returns once the port is closed (#473).

Internal

- Benchmarks for pane tiers, memory under sustained output, slow
  extensions, and remote key-to-echo latency (#468, #469, #470, #475,
  #476, #477, #481, #482).
- `cargo xtask screenshot` on Linux under Hyprland (#483).

## 0.7.0 (2026-11-22)

- `fetch` in TypeScript apps, to the hosts the manifest lists (#413).
- Dreamer Web can be added from a pane, at first start, or on demand, and
  web panes have downloads (#415, #416).
- Web panes are color matched: `web.color` (#421, #430).
- Kosmonaut as a memory provider, embedded or as a server, and memory
  embeddings through OpenAI when configured (#419, #426, #447).
- Codex sessions wait for Dreamer's tools, which are approved and reach
  the right daemon (#429, #459).
- ACP agents get a configured session mode (#451).
- `dream app check` names calls outside the app's capabilities (#432).
- `dream mcp` lists only the tools its grant allows, and adds `list_jobs`
  (#455).
- Operator steps on a connected host settle (#453).
- `dreamerd` started from Finder takes `PATH` from the login shell (#428).
- Unfinished pastes are dropped after a while and capped in total (#454).
- Script budgets count CPU time (#420).

Internal

- Benchmark results carry the revision and the machine; workloads heavy
  in escapes and images; daemon path timings (#456, #457, #458).

## 0.6.0 (2026-11-19)

- Web panes follow their pane, hide with their tab, and take keys, an
  input method, the mouse, and edit commands (#398, #399).
- Web apps: `ui.web`, the web view, and the bridge (#400, #401).
- The browser: web panes with an address bar on demand (#403).
- Agents can inspect web pages and preview web apps (#404).
- Web pages of a remote host load through a forward on its SSH connection
  (#406).
- Dreamer Web: Chromium as a separate component, added with
  `dream web install` (#409).

Internal

- Most Linux checks run before a push, with one CI job per pull request
  (#397).

## 0.5.0 (2026-11-18)

- Windows without a title bar, when configured (#393).
- Web panes on macOS through CEF (#394).

## 0.4.0 (2026-11-18)

- Several windows on their own sessions, and a short OS menu (#389).
- Agent sessions for Claude Code, Codex, and any ACP agent (#390).
- Memory for agents and in the chat (#391).

## 0.3.0 (2026-11-18)

- TypeScript apps: `app.ts` runs in QuickJS in the app host, with
  `dreamer.d.ts` and type errors in `dream app check` (#378, #382).
- `dream app new`, templates, text previews, `dream app test`, and live
  and image previews through the running desktop (#384, #385).
- Agents build apps: app tools in `dream mcp` and the pi extension (#386).
- More components in both renderers: text, input, status, bound streams,
  a transcript, a composer, and terminal and image embeds (#374, #381,
  #387).
- The app process protocol and the SDK's view builder (#377).

## 0.2.0 (2026-11-17)

- Extensions and scripting: grants, events, messages, a JSON-RPC endpoint,
  supervised extensions with a Rust SDK, and sandboxed Luau scripts
  (#196, #204, #208, #209, #212, #215, #219, #222).
- Reading terminals: taps, `terminal.query` across panes and hosts,
  filters and triggers, decorations, and collectors (#226, #230, #233,
  #234, #353, #359).
- Jobs backed by tmux, with exit status and artifacts (#235).
- Pane apps: `dreamer-termapp`, native panels, app panes in the layout,
  the app builder, and a keyed view tree with patches (#237, #238, #250,
  #282, #362, #368).
- Agents: providers on the user's own login, runs across hosts, agentic
  panes, `dream mcp`, interaction leases, the harness drawer, managed pi,
  and agent sessions in the daemon (#241, #244, #251, #259, #269, #349,
  #356, #357).
- Remote hosts: profiles, reconnect, streams that resume after SSH loss,
  installing and upgrading a host's server, and services (#168, #170,
  #181, #182, #183, #188).
- Themes are files in three formats, configuration applies on save, and
  the palette previews themes (#277, #278, #279).
- Find in a pane, classic tmux copy mode, and the clipboard through tmux
  buffers (#284, #352, #365).
- Pane tiers: unfollowed panes go Cold on their own, with an attach limit
  (#286, #288).
- A memory API with a files provider (#366).
- The macOS menu bar and standard shortcuts, the application icon, and
  built-in color schemes and fonts (#167, #186, #189, #199).

Internal

- The release flow: one command, both lanes, and the build report; Linux
  archives built in containers and checked on fresh machines (#291, #297).
- The protocol matrix, the headless and GUI benchmarks, and pixel evidence
  in the gate (#273, #285, #286, #293).

## 0.1.0 (2026-11-13)

- The foundations: tmux control mode, the Ghostty terminal engine through
  `libghostty-vt`, the wire protocol, `dreamerd`, and the `dream` CLI
  (#75, #78, #86, #96, #98, #99).
- Daemon pane mirrors with an ordered journal, subscriptions with replay,
  and client replicas (#102, #104, #108, #109).
- Live panes in the desktop: damage-driven frames, keyboard, input method,
  paste, mouse, scrollback, selection, hyperlinks, Kitty images, titles,
  bells, and the clipboard (#112, #121, #122, #126, #127, #128, #132,
  #135, #137).
- The workspace window: tabs, panes laid out from tmux, split dragging,
  zoom, the command palette, and workspace layouts from YAML (#93, #145,
  #149, #150, #151).
- Remote: `dream bridge --stdio` and a coordinator that connects to remote
  daemons over SSH (#157, #158, #163).
- Packages: the macOS app, an Arch Linux package, and a generic Linux
  tarball with `install.sh` (#114, #117).
