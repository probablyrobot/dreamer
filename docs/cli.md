# dream

Use `dream` to inspect a workbench, arrange panes, connect hosts, and
build applications from a shell or script. You can work headlessly.
Commands that need tmux go through [`dreamerd`](daemon.md), which
starts on demand.

Start with `dream ls` and substitute an actual pane ID for `%3` in the
examples. The last two pane commands change the layout and run work,
so choose a shell where you want that to happen.

```sh
dream ls                           # sessions, windows, and panes
dream read %3 --history 200        # a pane's text
dream act split %3 -h -- htop      # a new pane beside %3, running htop
dream act send %3 'make test' --enter
dream status                       # is the daemon running, and what does it drive
dream doctor                       # when something is wrong
```

`dream` with no arguments prints every command. `dream --version` prints
the version. Most commands that print take `--json`. For an operation
without a dedicated command, [`dream rpc`](api.md#json-rpc-endpoint)
accepts a JSON-RPC request. To give an agent tools, start with
[`dream mcp`](mcp.md) and choose its permissions.

**Which tmux server.** A command that starts `dreamerd` takes the tmux
options the new daemon should use: `-L name` (or `--tmux-socket name`) or
`--tmux-socket-path PATH` for the server, and `--tmux PATH` for the tmux
program. Without them, the daemon drives the server `tmux.server` names
in `dreamer.yaml`: Dreamer's own (`tmux -L dreamer`) unless you choose
another, and `-L default` is your default tmux server
([daemon.md](daemon.md#commands)). It runs `tmux` from `PATH` or
`DREAMER_TMUX`. If a running daemon drives a
different tmux server, the command refuses and suggests `dream shutdown`.

## Panes and actions

These commands start `dreamerd` if it is not running, except
`dream actions`, which needs a running daemon.

| Command | Effect |
| --- | --- |
| `dream ls [--json]` | Sessions (`$N`), windows (`@N`), and panes (`%N`), with sizes, programs, process IDs, and pane generations. `*` marks the active window or pane |
| `dream read %PANE [--history N] [--json]` | A pane's text from the daemon's [mirror](mirrors.md): up to N lines of scrollback, then the screen |
| `dream mirrors [--json]` | Every pane's mirror: state, tier, size, and journal |
| `dream tier %PANE hot\|warm\|cold` | Set a pane's [tier](mirrors.md#tiers) |
| `dream act <action> … [--key K] [--json]` | Run one typed action and print its observed outcome |
| `dream actions [ID] [--limit N] [--json]` | The action ledger, newest first, or one action |

Actions:

```text
dream act split  %PANE [-h|-v] [--percent N | --cells N] [--cwd DIR] [-- PROGRAM ARGS...]
dream act resize %PANE [--width N] [--height N]
dream act select %PANE | @WINDOW
dream act zoom   %PANE
dream act rename @WINDOW | $SESSION NAME
dream act send   %PANE TEXT [--enter] [--generation G]
dream act keys   %PANE KEY... [--generation G]
dream act kill   %PANE | @WINDOW
```

- `split -h` places the new pane beside the target; `-v`, the default,
  places it below.
- A program after `--` runs as an exact argument vector, not through a
  shell.
- `send` delivers the text byte for byte. `--enter` appends a carriage
  return.
- `keys` takes tmux key names (`Enter`, `C-c`, `Up`).
- `--generation G` refuses the input if the pane's process has been replaced
  since `dream ls` showed generation `G`.
- `--key K` makes the action idempotent: repeating it with the same key
  returns the first result instead of running again.

The exit status is 0 when the action completed, 1 when it failed or was
refused (the output says why), and 3 when the outcome is unknown. See
[actions.md](actions.md).

## Daemon

| Command | Effect |
| --- | --- |
| `dream ensure-running [tmux options]` | Start `dreamerd` unless it is running |
| `dream status [--json]` | Process, socket, log, clients, heap in use, version, and tmux endpoint state |
| `dream usage [--host NAME] [--json]` | The CPU, memory, load, and uptime of this machine, or of a connected host ([usage.md](usage.md)) |
| `dream status --perf [--json]` | The same, then performance diagnostics: stage timings, traffic counters, and queue depths |
| `dream diagnostics on\|off\|reset [--json]` | Turn performance diagnostics on or off, or zero them; see [daemon.md](daemon.md#diagnostics) |
| `dream version` | Client and daemon versions and build family |
| `dream shutdown` | Stop `dreamerd`. tmux keeps running |
| `dream restart [tmux options]` | Stop `dreamerd` and start this version's; tmux and its sessions keep running |
| `dream doctor` | Diagnostics: directories and their permissions, socket, startup lock, ledger summary, daemon, and tmux link. Never starts the daemon |
| `dream service install [--no-start] [tmux options]` | Install an optional per-user service (systemd on Linux, a launch agent on macOS) that keeps `dreamerd` running from login; `--no-start` only writes its definition |
| `dream service status` | Whether the service is installed and running |
| `dream service uninstall [--no-stop]` | Unload the service (unless `--no-stop`) and remove its definition |

`status`, `diagnostics`, and `shutdown` need a running daemon and never
start one. See [daemon.md](daemon.md) for files, directories, lifecycle,
and [running as a service](daemon.md#running-as-a-service).

## Remote hosts

| Command | Effect |
| --- | --- |
| `dream hosts connect NAME DESTINATION [--dream PATH] [--remote-tmux PATH] [--remote-socket NAME \| --remote-socket-path PATH]` | The local daemon connects to the daemon on `DESTINATION` over SSH and keeps the connection |
| `dream hosts connect NAME` | Connect to the profile of that name in `hosts.yaml` ([remote.md](remote.md#profiles)); with no such profile, `NAME` is the destination, as in `ssh NAME`. `--auto-reconnect` or `--manual` overrides its policy (also for a destination given directly) |
| `dream hosts verify NAME [--wait]` | Run your own `ssh` to the host in this terminal so you can answer its questions (host key, passphrase), then connect the coordinator. See [remote.md](remote.md#first-connection) |
| `dream hosts install NAME [--artifacts DIR] [--yes] [--wait]` | Install this version's server on the host after showing the plan; see [remote.md](remote.md#installing-a-server) |
| `dream hosts upgrade NAME [--artifacts DIR] [--yes] [--allow-older] [--wait]` | Install, restart the host's daemon on the new version (tmux keeps running), and reconnect; see [remote.md](remote.md#upgrading-a-server). A Dreamer the host has from a system package is not replaced: the plan says so and names the command that updates it there ([remote.md](remote.md#a-host-with-its-own-dreamer)) |
| `dream hosts reconnect NAME` | Connect again now, also after a failure that is not retried automatically |
| `dream hosts list [--json]` | Every host, its state, the remote daemon, the key exchange and cipher OpenSSH negotiated for a live one ([remote.md](remote.md#encryption)), and why a host is not live |
| `dream hosts call NAME METHOD [JSON]` | Forward one typed call, for example `dream hosts call devbox tmux.topology`, and print the remote result as JSON |
| `dream hosts disconnect NAME` | Close the SSH connection. The remote daemon and its tmux keep running |

See [remote.md](remote.md) for what runs where.

## Apps

[Apps](apps.md) explains what these are for; the details of each step are
in [termapp.md](termapp.md#building-an-app).

**Building a package**

| Command | Does |
| --- | --- |
| `dream app new NAME [--template T] [--dir DIR]` | Write a working package to start from. `T` is `table` (the default), `form`, `monitor`, `browse`, `chat`, `window`, or `web-rust` |
| `dream app build PATH [--json]` | Build what its `[build]` names: its Rust crate to WebAssembly for its pages ([termapp.md](termapp.md#pages-in-rust-webassembly)) |
| `dream app check PATH [--json]` | Validate a package and say what grant it needs |
| `dream app types DIR` | Write the editor declarations into a package; for a page in Rust, the bridge's module into its crate (`src/dreamer.rs`) |
| `dream app preview PATH [--text] [--size WxH] [--view NAME]` | Draw it once from `fixtures/`, as text, with no daemon |
| `dream app preview PATH --open [--session $N]` | Open a live preview in a new tab; it reloads as you save |
| `dream app preview PATH --png FILE [--session $N \| --level L]` | Write the desktop's drawing of it as a PNG |
| `dream app test PATH [--update] [--size WxH]` | Replay `fixtures/events.jsonl` and compare each screen with `fixtures/expect/` |
| `dream app pack PATH [-o FILE] [--json]` | Check it, then write it as one file, `<id>-<version>.dreamerapp` |

- `PATH` is the package's directory or its `app.toml`. `check` also
  reports type mistakes in a script app's `app.ts`
  ([termapp.md](termapp.md#types-and-dream-app-check)).
- `--png` needs a running desktop and says so when there is none. With
  `--level observe|own|elsewhere` the image is taken as an agent at that
  level would take it: on a connection narrowed to that grant, in a
  preview pane of its own.
- `test --update` records the screens instead of comparing them
  ([termapp.md](termapp.md#testing-an-app)).

**Installing**

| Command | Does |
| --- | --- |
| `dream app install PATH [--name NAME] [--dev]` | Check it, record its version, and install it. `PATH` is a folder or a `.dreamerapp` file. Says which variables the app reads from your shell (`[process] env`), and starts its running instances (a pinned app's, a window app's) again with the new version |
| `dream app install ID[@VERSION] [--name NAME]` | Install from the local registry: the newest version this Dreamer runs, or `VERSION` |
| `dream app install URL[#REF] [--app NAME]... [--all] [--yes] [--name NAME]` | Install from a [git repository](termapp.md#apps-from-a-git-repository): its only app, the apps named (by folder or id), or `--all`; with several apps and neither, each is offered on the terminal and you answer for it. `REF` is a branch, a tag or a commit; without it, the default branch. Lists what each app asks for and what it runs, then asks; `--yes` answers where there is no terminal |
| `dream app search [WORDS...] [--json]` | The apps of the app repositories, each with its id, version, tier, kind and origin ([app-catalog.md](app-catalog.md)) |
| `dream app repo add URL[#REF] [--name NAME]` | Look in a git repository of apps too. Nothing of it is installed or run |
| `dream app repo list [--json]`, `update [NAME...] [--quiet]`, `remove NAME` | The app repositories; fetch them again (`--quiet` leaves out the counts); stop looking in one |
| `dream app install ID [--yes]` | When this machine does not hold `ID`: install it from the app repository that has it, asking first |
| `dream app repo registry [URL\|none\|default]` | Read the app registry at `URL`, say which one is read, read none, or read Dreamer's own again, which is the one read unless you say otherwise ([app-catalog.md](app-catalog.md#the-registry)) |
| `dream registry entry\|check\|build` | For a registry's maintainers: write an app's index file, check submissions, and generate the catalog ([app-catalog.md](app-catalog.md#keeping-a-registry)) |
| `dream app verify PATH\|NAME\|ID\|URL [--app FOLDER] [--no-review] [--with claude\|codex] [--timeout SECONDS] [--json]` | A report on an app, kept by its package's SHA-256 and shown at install and update: what code checks found, and what an agent on your own login found reading its files ([app-catalog.md](app-catalog.md#reports)) |
| `dream app update [NAME...] [--dry-run] [--yes]` | Fetch the repository each app was installed from and install what changed: every such app, or the ones named. `--dry-run` only says what would change. Asks before installing, for each app when several changed |
| `dream app list` | Installed packages, and which differ from their package |
| `dream app versions ID [--json]` | The versions the registry holds, which one is installed, and which are yanked |
| `dream app info ID[@VERSION] [--json]` | One version (default the installed one): its title, hash, size, source, the Dreamer it needs, and the grant it asks for. `--json` adds the manifest |
| `dream app rollback NAME [VERSION] [--json]` | Install the version that was installed before this one, or `VERSION` from the registry. A second `rollback` returns to the one you left |
| `dream app remove NAME [--json]` | Uninstall it. Instances of it the daemon runs are stopped; a pane that already shows it runs until closed. Its versions stay in the registry |
| `dream app prune [--keep N] [--json]` | Drop the versions that are not installed and that none of the environment's last `N` saves holds (default 20). Says what it removed and how many bytes |
| `dream app publish ID[@VERSION] [--json]` | Run the checks publishing will need and send nothing: publishing is [not available yet](termapp.md#prepared-for-publishing) |
| `dream app sync` | Unpack each installed package whose folder is missing or edited |

- An install puts the package in `<config dir>/packages/` and its files
  in `<config dir>/apps/`. Every version installed stays in the registry,
  so `rollback` and `install ID@VERSION` can install it again.
- `NAME` is the installed name; these commands also take the app's id.
- A folder with hand edits that an install, a rollback or a remove would
  replace is kept as `apps/.edited-NAME/`.
- An earlier Dreamer kept one replaced version in `apps/.last-good/`.
  The first `install`, `rollback` or `sync` moves it into the registry as
  the version installed before, and removes that folder.
- `prune` without an environment keeps only what is installed.
- A version names one set of files: the same id and version with other
  files is refused. `--dev` records the next `VERSION-dev.N` instead,
  which is what you want while working on an app.
- `sync` also records apps an earlier Dreamer installed, and keeps an
  edited folder as `apps/.edited-NAME/`. The daemon runs it when it
  starts and when a package changes
  ([termapp.md](termapp.md#the-local-registry)).

**Running**

| Command | Does |
| --- | --- |
| `dream app launch NAME [--session $N \| --beside %N] [--new]` | Run an installed app in a new tab, or in a pane beside `%N`, with the grant it declares. A window app keeps to one window: launching it again selects that window, starts the app again in place after a new install, or replaces the window when its layout changed; `--new` opens another ([termapp.md](termapp.md#window-apps)) |
| `dream app start NAME [--json]` | Run it as an [instance](termapp.md#app-instances): no pane, supervised by the daemon |
| `dream app ps [--json]` | The instances running: state, process, restarts, and views |
| `dream app view INSTANCE [VIEW] [--beside %N \| --session $N]` | Show an instance's view in a new [view pane](termapp.md#view-panes) |
| `dream app stop INSTANCE` | Stop an instance |
| `dream app window show NAME [--json]` | A window app's layout in force, and where it comes from |
| `dream app window edit NAME` | Edit your own copy of the layout |
| `dream app window reset NAME` | Remove your copy; the package's is used again |

- `launch` of a window app (a package with `window.yaml`) opens its whole
  window, with its terminals in the current directory; `--beside` is
  refused for it. `launch --request` prints the `apps.launch` parameters
  as JSON, for a client that launches on its own connection.
- `view` shows the main view when `VIEW` is left out, beside the pane
  you are in unless you say where.
- Your layout is `windows/<app id>.yaml` in the configuration directory.
  `edit` copies the package's there when you have none, opens it in
  `$VISUAL` or `$EDITOR`, and checks it; it applies to windows opened
  afterwards. A layout that does not validate is shown by `show` as not
  used, with why ([termapp.md](termapp.md#window-apps)).
- An app that ships with Dreamer, such as `dreamer.notifications`, is
  launched by name with no install ([apps.md](apps.md#apps-that-ship-with-dreamer)).

`dream app run APP_ID [--method METHOD]... [--all-panes | --pane %N...] [--session $N]
[--ttl-ms N] [--name NAME] -- PROGRAM [ARGS...]` starts a program in a new
tmux window as a registered app. The program gets a single-use ticket, and
once it registers it may call only the listed methods, on its own pane
unless `--all-panes` is given. See [grants.md](grants.md). An app that
should exchange messages needs `--method 'messages.*'` (see
[messages.md](messages.md)).

## Bridge

`dream bridge --stdio [tmux options]` carries the daemon's protocol over
standard input and output. It is the fixed command a coordinator runs on a
remote host through `ssh -T`; you do not normally run it yourself.

- It connects to the user's daemon socket, starting `dreamerd` with the
  given tmux options if nothing answers.
- It copies bytes both ways and never parses or rewrites them, so the
  handshake (protocol version, build family) happens between the two real
  peers ([wire.md](wire.md)).
- Standard output carries protocol bytes only. Every diagnostic goes to
  standard error, including "could not start dreamerd".
- It ends when its standard input ends (after giving the daemon two seconds
  to finish) or when the daemon closes the connection. A daemon it started
  is detached from it: closing the bridge or the SSH connection leaves the
  daemon, tmux, and every pane running.

## Extensions

`dream extensions [--json]` lists the supervised extensions from
`extensions.yaml` and their state; `dream extensions restart NAME` starts
one again now. See [extensions.md](extensions.md).

## MCP

`dream mcp [--level observe|own|elsewhere] [--method M]... [--pane %N]...
[--all-panes] [--web-inspect] [--hosts NAME[,NAME...]|all]` serves
Dreamer's tools to an MCP client on standard input and output. `--hosts`
names the remote hosts the server's grant reaches (`all`, or no name:
every host); on a host the grant's level and methods apply as they do
here. With `--describe [--json]` it prints what those options give and
which tools reach a connected host, and serves nothing. See
[mcp.md](mcp.md).

## Pinned panes

`dream pin list|show|hide` works the
[pinned panes](settings.md#pinned-panes) configured in `dreamer.yaml`.

| Command | Does |
| --- | --- |
| `list` | Every pin: what it runs, its side and size, the windows it is in (with its pane), and the windows it was closed in |
| `show [NAME]` | Add the pin to this window now, even one it was closed in or that was open before the pin came into force. Prints its pane, or that the window is too small for it |
| `hide [NAME]` | Close the pin's pane in this window. It is not added there again until shown |

`NAME` may be left out when one pin is configured. `--window @N` or
`--pane %N` names the window; without them, the pane the command runs in
(`TMUX_PANE`), and outside tmux the active window of the session most
clients are attached to. `--json` prints the reply.

## Open a harness

`dream agents open [--pane %N | --session $N|NAME] [--harness NAME]
[--json]` starts an agent harness in a new pane
([agents.md](agents.md#a-harness-in-a-pane)) and prints the pane (`%N`).
When the harness cannot start (its program is not installed, for one),
the pane is still opened and says why; the command prints the pane, then
the reason on standard error, and exits with a failure.

| Option | Does |
| --- | --- |
| `--pane %N` | Split that pane side by side and start the harness in the new one, in that pane's directory |
| `--session $N` or a session name | Start it in a new window of that session instead |
| `--harness NAME` | A harness from the settings (`pi`, `claude`, `codex`, `opencode`, or one of yours) instead of `agents.default` |
| `--json` | Print the daemon's answer: the pane, the harness, the command it was started with, and why it could not start, if it could not |

Without `--pane` or `--session`, the pane the command runs in
(`TMUX_PANE`) is split. Each run starts another harness. A tmux key of
your own can run it (for example `bind j run-shell "dream agents open
--pane '#{pane_id}'"` in your own tmux configuration).

## Check a harness

`dream agents check [HARNESS] [--json]` reports, for every harness in the
settings or the one named, whether its program is found, whether it is
logged in, whether Dreamer's tools are connected to it in a pane and at
which act level, and the command that takes the next step
([agents.md](agents.md#check-that-a-harness-can-use-dreamer)). It asks
each harness with the harness's own status commands, starts no model
turn, and changes nothing. `--json` prints `default`, `daemon.running`,
and one entry per harness in `harnesses`: `state` (`missing`,
`logged_out`, `not_connected`, `connected`, `failed`, or `not_verified`),
`summary`, `program`, `login`, `pane` (the tools' `state`, the evidence
in `detail` and `checked_by`, the registered `server` and `command`, the
`level`, and `capabilities.pages` and `capabilities.hosts`), `session`,
`next` (commands), and `then` (what to do after them).

## Web panes

`dream web ps [--json]` lists every web pane's page with what its process
uses and whether it runs
([web-panes.md](web-panes.md#pages-that-use-a-lot)):

```text
PANE   STATE              CPU    MEMORY  PAGE
%4     shown               3%   212 MiB  Grafana  http://localhost:3000/
%9     frozen            131%   640 MiB  Demo  https://example.com/demo
%12    unloaded             -         -  https://example.com/big
```

`dream web open URL [--session $N|NAME | --pane %N] [--json]` opens a web
page in a new tmux pane: a placeholder pane that Dreamer's desktop fills
with the page ([desktop.md](web-panes.md)). With `--pane` the
pane is split side by side; with `--session` the page gets a new window
there; with neither, the pane the command runs in (`TMUX_PANE`) is
split. It prints the new pane (`%N`). `http`, `https`, `file`, and `data`
URLs and `about:blank` are accepted, and so is an address as typed into a
browser's address bar (below); anything else is refused. Plain tmux
clients see the placeholder's text: the address. While Dreamer's desktop
is adding [Dreamer Web](web-panes.md#dreamer-web), or offers it in the new
pane, the command waits until it is there; it fails, and the pane is
closed, if Dreamer Web is turned off, its install fails, or the pane is
closed first. `dream browser` does the same.

`dream browser ADDRESS [--pane %N | --session $N|NAME] [--json]` opens
the address in Dreamer's [browser](web-panes.md#the-browser): a new web pane
beside the pane the command runs in (`TMUX_PANE`), or a new window in
`--session`. With `--pane %N` it loads the address in that web pane
instead, keeping its back and forward history. The address is a URL, or
as typed into the address bar: `example.com` is `https://example.com`,
`localhost:3000` (or anything with a port, or a loopback address) is
`http:`, and an absolute path is a `file:` URL. A search is not an
address: there is no search engine. It prints the pane (`%N`).

`dream browser clear` empties the browser's profile on this machine:
its cookies, logins, storage, and cache. While Dreamer's desktop has it
open (after its first web pane), the profile is emptied when the desktop
next starts its web panes, and the command says so.

### Dreamer Web

The desktop draws web pages with Chromium, which is not part of the
Dreamer package: it is a separate component, Dreamer Web, about 150 MB to
download and 330 MB installed on macOS, 160 MB and 380 MB on Linux
([desktop.md](web-panes.md#dreamer-web)). macOS on Apple Silicon and Linux
on x86-64 only so far. On macOS it is a zip, on Linux a gzipped tarball.

| Command | Does |
| --- | --- |
| `dream web install` | Uses a copy already on this machine in place, if there is one ([desktop.md](web-panes.md#dreamer-web)); otherwise downloads the Dreamer Web archive of this Dreamer's version, checks it against the `.sha256` published beside it, and installs it. It downloads from `DREAMER_WEB_URL` if set, else `web.url` in `dreamer.yaml`, else the GitHub release |
| `dream web install URL` | Downloads from `URL` (`https://`, `http://`, or `file://`): the archive's address, or a directory's that holds it; its `.sha256` must be beside it. Does not look for a copy on this machine |
| `dream web install ARCHIVE` | Installs from an archive you already have (a release asset, or one `cargo xtask package` built). Checked against `ARCHIVE.sha256` if that file exists |
| `dream web install DIR` | Installs from an unpacked component directory (`cargo xtask web bundle` builds one) |
| `dream web status` | Says which Dreamer Web is installed and where, and, for a copy used in place, where that copy is; fails, saying why and how to add it, when it is missing or is another version's |
| `dream web remove` | Removes it (for a copy used in place, only the link to it). Web panes then offer to add it again |

The desktop adds the component with the same installer, from a web
pane, the first-start offer, or the palette. Before installing, it checks
that the component is the one this Dreamer needs (its `component.json`
names the same Dreamer version and CEF release), on macOS that the
framework and each helper app pass `codesign --verify --strict`, and that
the helper loads the framework (or `libcef.so`) from where it sits; on
Linux that also finds every system library Chromium needs, or names the
missing one. It unpacks next to the installed copy and swaps it
in only when all of that passed; on any failure the installed copy stays
as it was. One install runs at a time per data directory; a second one
says so and stops. It goes in `web/` of Dreamer's data directory
(`DREAMER_DATA_DIR`, then `$XDG_DATA_HOME/dreamer`, then
`~/.local/share/dreamer`). Web panes waiting for it draw their pages once
it is installed; there is no need to restart Dreamer.

On a terminal, the download's progress counts up on one line. A
download that fails says from where, why (curl's message), and how to
point Dreamer at another place: `DREAMER_WEB_URL`, `web.url`, or a zip
you have.

## Approvals

`dream approvals [--json]` lists the actions agents are waiting to have
approved. `dream approvals allow ID` allows one, `dream approvals allow
ID --pane` allows it and later actions in the same panes (closing still
asks), and `dream approvals deny ID` refuses it. The desktop asks the
same question in its tab strip. See
[grants.md](grants.md#act-levels-and-approvals).

## Agent runs

`dream agents runs [--host NAME]... [--json]` lists Claude Code and Codex
runs here and on connected hosts. `dream agents hooks [--write FILE]`
prints, or adds to a settings file, the Claude Code hooks that report run
state. `dream hook claude` is the hook itself. See
[processes.md](processes.md).

`dream agents status [--json]`, `dream agents update [--version X.Y.Z]`,
and `dream agents rollback` show, install or update, and roll back the pi
that Dreamer installs in its data directory. Each takes `--harness pi`,
the only harness Dreamer installs. See
[agents.md](pi.md).

`dream agents pi [ARGS...]` starts pi the way Dreamer runs it: with
Dreamer's pi profile, checked first and restored to its last loading
version if it no longer loads. `dream agents profile
init|status|log|diff|revert|commit|check` show and manage that profile
and its history. See [agents.md](pi.md#dreamers-pi-profile).

`dream agents providers [--json]` shows whether Claude Code and Codex are
ready to run on your own login. `dream agents ask [--provider P]
[--method M]... [--pane %N]... [--all-panes] [--no-tools] [--max-turns N]
[--timeout SECONDS] [--allow-metered] -- PROMPT` runs a prompt on one of
them with Dreamer's tools. See [providers.md](providers.md).

`dream agents sessions` works with agent sessions in the daemon (see
[agents.md](agent-sessions.md)):

| Command | What it does |
| --- | --- |
| `dream agents sessions [--json]` | List sessions, open and closed |
| `dream agents sessions create [--harness H] [--cwd DIR] [--model M] [--name N] [--json]` | Start a session; the directory defaults to the current one |
| `dream agents sessions send ID TEXT [--wait]` | Send a prompt; with `--wait`, print the turn's events until it ends |
| `dream agents sessions events ID [--after N] [--follow] [--json]` | Print the transcript; with `--follow`, keep printing new events |
| `dream agents sessions approve ID APPROVAL [--option O]`, `deny ID APPROVAL` | Answer an approval request |
| `dream agents sessions cancel ID`, `resume ID`, `close ID` | Stop the running turn, start a detached session's harness again, or close the session |

`dream agents delegate --to claude|codex [--cwd DIR] [--timeout SECONDS]
[--json] [--result FILE] -- PROMPT` hands one task to Claude Code or Codex,
headless on its own login, and prints its answer (with `--json`, the
result as JSON). It is what pi's `claude_code` and `codex` tools run. See
[agents.md](pi.md#delegation-to-claude-code-and-codex).

## Jobs

A job is a program that runs in a tmux window of its own and keeps
running when the daemon stops. `dream jobs [--json]` lists jobs;
`dream jobs start [--cwd DIR] [--name NAME] -- PROGRAM [ARGS...]`,
`cancel ID`, and `artifacts ID` manage them. See [jobs.md](jobs.md).

## Collectors

`dream collect create -f FILE` starts a collector from a YAML or JSON
definition; `dream collect create NAME` takes the same from options:

| Part | Options |
| --- | --- |
| Panes (one) | `--all`, `--session NAME`, `--window @N`, `--pane %N` (repeat for more), `--command REGEX` |
| Trigger (one) | `--line REGEX` [`--ignore-case`], `--command-end`, `--idle MS`, `--bell`, `--exit`, `--every SECONDS` |
| Capture | `--field NAME=TEMPLATE` (repeat), `--json-line`, `--screen` or `--lines N`, `--before N`, `--after N` |
| Bounds | `--keep-rows N`, `--keep-for DURATION` (`30s`, `10m`, `2h`, `7d`), `--per-second N` |

`dream collect create --preset PRESET [NAME] [options]` starts one of the
shipped presets (`errors`, `test-failures`, `commands`, `urls`, `paths`),
named after the preset unless NAME is given. Each part given in options
(panes, trigger, capture, bounds) replaces the preset's part; see
[Presets](collectors.md#presets).

`dream collect list [--json]` shows each collector, its state, and its
counts. `dream collect query NAME [--pane %N]... [--field NAME=VALUE]...
[--since DURATION] [--after ID] [--limit N] [--group-by FIELD] [--json]`
prints rows (or counts with `--group-by`). `dream collect stop NAME
[--delete]` stops one, and with `--delete` removes its rows. `dream
collect save NAME` writes one's definition to `collectors/NAME.yaml` in
the configuration directory and declares it in `startup.yaml`, so the
daemon creates it by itself on every machine that uses your
configuration. See [collectors.md](collectors.md).

## Filters

`dream filters [list] [--json]` shows each installed filter: its state,
its counts, what it watches, and whether `startup.yaml` declares it.
`dream filters remove NAME` removes one. `dream filters save NAME` writes
one's definition to `filters/NAME.yaml` in the configuration directory
and declares it in `startup.yaml`, so the daemon installs it by itself
from then on. Filters are installed through the API (`filters.install`)
or declared; see [filters.md](filters.md#filters-that-start-with-the-daemon).

## Memory

`dream memory recall [QUERY...] [--scope SCOPE] [--limit N]` prints the
memories that match, best first, with their text. `dream memory remember
--kind KIND --scope SCOPE [--title T] [--description D] [--link L]...
TEXT...` keeps a new one and prints its id and file (`-` as the text reads
standard input). `list [--scope SCOPE] [--kind KIND]`, `get ID`, `update
ID [options]`, and `forget ID` do the rest. Every command takes `--json`,
`--cwd DIR` (default: the current directory, which picks the project), and
`--session ID` (default: `$DREAMER_SESSION_ID`). SCOPE is `user`, `host`,
`project`, or `session`; KIND is `user`, `feedback`, `project`, or
`reference`. `dream memory import [--scope SCOPE]` copies the memory files
into the provider in force (`sqlite` or `kosmonaut`), and `dream memory export [--scope
SCOPE]` copies the other way; both print what they copied. See
[memory.md](memory.md).

## Scripts

`dream scripts [--json]` lists loaded scripts; `dream scripts load NAME FILE
[--method M]... [--pane %N]... [--all-panes] [--event KIND]... [--call-ms N]`,
`reload NAME FILE`, `stop NAME`, and `check FILE` manage them. `dream
scripts save NAME` declares a running script in `startup.yaml`, so the
daemon loads it by itself from then on. See
[scripts.md](scripts.md#scripts-that-start-with-the-daemon).

## JSON-RPC

`dream rpc [tmux options]` speaks JSON-RPC 2.0 on standard input and
output, one JSON object per line, through the daemon's JSON-RPC socket
(see [api.md](api.md#json-rpc-endpoint)). It starts `dreamerd` if nothing
answers. Scripts in any language can drive the daemon with it:

```sh
echo '{"jsonrpc":"2.0","id":1,"method":"tmux.topology"}' | dream rpc
```

It ends like the bridge: when its standard input ends (after two seconds
for the last replies) or when the daemon closes the connection. Keep its
input open to receive notifications from subscriptions.

## Workspaces

| Command | What it does |
| --- | --- |
| `dream config-dir` | Print the configuration directory |
| `dream workspace list` | Workspace files, and whether each is valid |
| `dream workspace check NAME\|PATH` | Validate a workspace and show its windows and panes, with the grant of each app it opens (`app:`); an app that is not installed is an error naming the file and the app. Then [what the file names that this machine lacks](workspaces.md#before-you-bring-one-up-on-another-machine): directories, programs, apps, and pages, and the commands that were not checked. Nothing is run or created |
| `dream workspace up NAME\|PATH [-L socket] [--tmux PATH]` | Create the workspace's tmux session, launch its apps through the daemon, and print the `tmux attach` command for it. Missing directories, programs, and Dreamer Web are named on standard error first |
| `dream workspace save [SESSION]... [--no-commands] [--print] [--force] [-L socket] [--tmux PATH]` | Write every running session (or the ones named) as a workspace file named after it: windows, splits and their shares, and each pane's folder, title, foreground program and app. `--no-commands` leaves the programs out; `--print` shows the files instead of writing them. A file you wrote is not replaced without `--force` |
| `dream workspace restore [NAME]... [-L socket] [--tmux PATH]` | Bring up every workspace `save` wrote (or the ones named) whose session is not running; a running session is left as it is |

These work on workspace files and tmux directly, without the daemon. See
[workspaces.md](workspaces.md).

## Configuration and agent skills

| Command | What it does |
| --- | --- |
| `dream config check` | Validate every configuration file. Exits 1 on a problem, naming the file, key or line, and what is wrong. Also reports each agent harness: whether its program is there, and its login state |
| `dream config schema [--json]` | Every key of `dreamer.yaml`: kind and range, default, meaning, example, and whether it applies live |
| `dream themes` | Every theme, built in and yours, with a swatch and the one in force |
| `dream skills` (or `dream skills list`) | The agent skills that ship with Dreamer |
| `dream skills show NAME` | Print a skill |
| `dream skills install [--claude] [--codex] [--opencode]` | Write the skills to `~/.claude/skills/`, `~/.codex/skills/`, and opencode's `$XDG_CONFIG_HOME/opencode/skills/` (`~/.config/opencode/skills/` without it); all three by default: `dreamer-config` (configuring Dreamer), `dreamer-manage` (installing, updating, and operating it), and `dreamer-apps` (building pane apps). Dreamer's pi profile has them already |
| `dream skills status [--claude] [--codex] [--opencode]` | Compare the installed skills with the ones this version ships and write nothing: `up to date`, `out of date`, or `not installed` for each. Exits 1 when an installed one is out of date |

See [settings.md](settings.md#live-and-checked). The same skills, with
the MCP server, come as a plugin for Claude Code and Codex: see
[MCP](mcp.md#the-dreamer-plugin).

## The environment

[The environment](environment.md) is the guide, with a session from
start to a second machine. This section is the reference.

Your settings, themes, workspaces, apps and extensions, kept in the
configuration directory, can be versioned as one environment with git.
Dreamer runs your own `git`, with your name, email and credentials; it
never stores or asks for a password or token.

| Command | What it does |
| --- | --- |
| `dream env init [--name NAME] [--nested]` | Make the configuration directory a git repository and save it. A repository already there is adopted with its history; only `env.toml` and missing `.gitignore` lines are added and saved, and your other changes stay as they are. Inside another repository (dotfiles, say) it stops unless `--nested`. Running it again changes nothing |
| `dream env status [--json]` | What changed since the last save, by kind (settings, themes, workspaces, apps, extensions), and whether everything validates |
| `dream env save [-m TEXT] [--force]` | Check every file (as `dream config check` does, plus each workspace, `extensions.yaml` and each app), then save what changed, with your message or one made from the changes ("settings; workspace dev"). An environment that does not validate is not saved unless `--force` |
| `dream env log [-n N] [--json]` | Saves, newest first |
| `dream env diff [REV] [--patch] [--json]` | What changed since the last save, or since `REV` (a revision from `dream env log`); `--patch` shows the text |
| `dream env restore REV [--dry-run] [--json]` | Bring the files back to save `REV`; `--dry-run` lists what would change. Details below |
| `dream env check [--publish] [--json]` | Whether everything validates, as `save` checks it. With `--publish`, also the publish check below. Exits 1 on a problem |
| `dream env publish URL [--replace] [--allow PATH]...` | Set the remote (`origin`) to a repository you made, run the publish check, and send the saves. An `origin` that points elsewhere is replaced only when you say so: on a terminal you are asked, elsewhere pass `--replace` |
| `dream env push [--allow PATH]...` | Run the publish check, then send the saves the remote lacks |
| `dream env pull [--dry-run] [--json]` | Take the remote's saves. Details below |
| `dream env clone URL [--replace] [--json]` | On a machine with no environment, take one from a repository. Details below |
| `dream env take URL[#REF] [PATH...] [--replace] [--yes]` | Copy themes or workspaces out of another repository into this configuration: only the files named, asked first, checked, and never `dreamer.yaml`. With no `PATH`, list what the repository offers. [The environment](environment.md#a-theme-or-a-workspace-from-someone-else) has the details |
| `dream env approve [NAME...] [--all] [--yes] [--json]` | What a restore or a pull brought that this machine has not run, and so is off: list it, or approve it. See [approval on arrival](grants.md#approval-on-arrival) |
| `dream env revoke NAME` | Take an approval back: it is held again, and stopped |

`dream env restore REV` is careful about what it replaces:

- `REV` is checked first in a scratch copy. One that does not validate
  changes nothing.
- What is there now is saved first, as "Before restoring REV". The
  restore is a new save on top, so restoring that earlier save undoes
  it.
- Files the save lacks are removed. Files that are never versioned are
  left alone.
- A running Dreamer applies the result as it does any edit.

`publish`, `push` and `pull` run your own git with your own credentials.
Dreamer passes none and stores none, and git may ask you for a
passphrase as it would if you ran it. Changes you have not saved are not
sent; the command says how many there are.

The publish check reads every save the remote does not have yet, and
stops, sending nothing, when one holds:

| It finds | For example |
| --- | --- |
| A private file | `hosts.yaml`, or a file under `memory/` or `local/`, committed by hand |
| A path under your home directory | `/Users/you/code`; write `~/code`, or keep it in `local/` |
| A host from `hosts.yaml` | The host a profile connects to. A host shorter than four letters, and `localhost`, are not looked for |
| A private key | A `-----BEGIN ... PRIVATE KEY-----` line |
| A token, by its shape | GitHub (`ghp_`, `github_pat_`), `sk-` API keys, AWS access keys, Slack tokens |
| A random-looking value under a secret's name | `token:`, `password:`, `api_key:` and the like, with 20 or more characters. A key that names where the secret is (`token_env`), and a value such as `env:NAME`, are fine |

Each finding gives the file and line. Files over 1 MB and files that are
not text are not read.

- **Fix it** in the file and save again. If a save made before the fix
  still holds it, that save would be sent as history, and the check says
  so. Undo the saves not yet sent with
  the `git reset --soft SAVE` the check prints (your
  files stay as they are), then `dream env save`.
- **Or let the file through** with `--allow PATH`. The path is recorded
  in `env.toml` under `[publish]`, in a save of its own, so the exception
  is visible and travels with the environment. An allowed file is not
  checked at all.

A push the remote rejects because it has saves this machine lacks says
to `dream env pull` first.

`dream env pull` is careful in the same way as `restore`:

- What is here is saved first, as "Before pulling".
- The remote's saves and this machine's are merged by git, in a scratch
  copy that is checked before any file changes. A result that does not
  validate changes nothing.
- When both sides changed the same lines, the files are listed and
  nothing changes. Merge them with git, or bring one side's file back
  with `dream env restore`, then pull again.
- Files that are never versioned are left alone. A remote save that
  holds one of them (`hosts.yaml`, say) is refused, so this machine's
  copy is not overwritten.
- It needs git 2.38 or later.

`dream env clone URL` sets up a machine that has no environment:

```text
$ dream env clone git@github.com:you/dreamer-env.git
~/.config/dreamer is now the environment from git@github.com:you/dreamer-env.git: 14 save(s), at 3f2a91c Add the build bell
the extensions still need, on this machine:
  extension `notifier`: `notifier` is not on this machine; give `notifier` its `argv` in local/extensions.yaml
2 thing(s) arrived that this machine has not run; they are off until you approve them:
  ...
```

- The repository is cloned beside the configuration directory with your
  git and its credentials, and checked there. A repository that is not a
  Dreamer environment, that does not validate, or that needs a newer
  Dreamer changes nothing.
- A configuration directory that holds anything is refused. With
  `--replace` it is first moved aside, whole, to
  `<directory>.before-clone-<date>-<time>`, and the command says where.
  That includes its `local/` folder and `hosts.yaml`, which are this
  machine's: copy back what you still want.
- Apps are unpacked from their packages. Settings, workspaces and the
  theme apply at once; a running Dreamer takes them without a restart.
- Everything that runs with a grant (extensions, declared scripts,
  collectors, filters, apps) is held until you approve it
  ([Approval on arrival](grants.md#approval-on-arrival)).
- It lists what the extensions still need from this machine: a command
  that is not installed here, or a variable that is not set.
  `dream env status` keeps listing it until
  [`local/extensions.yaml`](extensions.md) gives it.

Never versioned: `hosts.yaml` (host names), `memory/` (your memory),
`local/` (what differs per machine), and `apps/`. Each installed app is
versioned as its package, `packages/NAME.dreamerapp`; its folder under
`apps/` is unpacked from it, so a restore or a pull that changes a
package changes the app. `dream env status` names installed apps whose
folder differs from their package. An environment saved by an earlier
Dreamer, with `apps/` in it, is brought up to date by the first
`dream app sync` (the daemon runs it when it starts), in one automatic
save. `env.toml` names the environment and the oldest Dreamer that
reads it.

**The lock.** `dream env save` also writes `env.lock`, which you never
edit. It says what the environment runs, by content: a line for each
installed app (its id, version, the SHA-256 of its package, and where
the package came from) and for each extension and declared script,
collector and filter (a hash of its file and its grant).

```text
{"schema_version":1,"dreamer":"0.16.3"}
{"kind":"app","name":"igor.windows","id":"igor.windows","version":"0.2.0","sha256":"9c1f…","source":"local"}
{"kind":"script","name":"build-bell","sha256":"41d0…","source":"local"}
```

- The same files give the same bytes, and the file is written only when
  an entry changes, so it does not churn: saving twice changes nothing.
- `dream env status` says when the lock is behind the files, and what
  differs ("script build-bell changed"). The next save brings it up to
  date.
- `dream env diff REV` adds what changed in words, from that save's lock
  to the files now: "app igor.windows 0.1.0 → 0.2.0". With `--json` the
  output is an object with `changes` and `locked`.
- `restore`, `pull` and `clone` check each app's package against the
  hash its lock names before anything is installed. A package that is
  not the one named stops the command, naming the app and both hashes,
  and nothing changes. A save from before there was a lock has nothing
  to check against.
- Each entry is a line of its own so that two machines' locks merge: a
  line in `.gitattributes` tells git to keep both sides' lines, and a
  pull then writes the lock again from the files, in a save of its own.

Changes Dreamer makes itself (an app installed or rolled back, a theme
kept from the palette) are saved on their own, unless `env.autosave` is
off (see [settings](settings.md#the-environment)).

You may use git in the directory yourself at any time. A save stops,
changing nothing, while no branch is checked out or a merge or rebase is
under way.

## Key schemes

| Command | What it does |
| --- | --- |
| `dream keys` (or `dream keys list`) | The key schemes (`oh-my-tmux`, `sensible`, `pain-control`, `zellij`): which is in use, and for each downloaded one the tag and commit |
| `dream keys use NAME` | Switch Dreamer's own tmux server to the scheme now, in every running session. The first time, a scheme from another project is fetched from its repository on GitHub, after saying what will be run and from where. Refused when Dreamer drives a tmux server that is not its own |
| `dream keys own` | Put back your own key tables, options and hooks, exactly as they were before a scheme was applied. Exits 1 and lists what differs if the server is not as recorded |
| `dream keys update [NAME]` | Fetch the newest version of the downloaded schemes, or of one. A scheme in use is applied again when its commit changed |
| `dream keys status` | What is in use and from which commit, and what the daemon last did about it |

The daemon applies the choice; with no daemon running it is kept and
applied when Dreamer starts. See [key schemes](key-schemes.md), which
also says which of a scheme's keys work in a Dreamer window today.

## Updating

| Command | What it does |
| --- | --- |
| `dream update` | Install the latest release over this one, in the same place |
| `dream update --check` | Say whether a newer release exists |
| `dream update --version V` | Install release `V`, an older one too |

`dream update` runs the release's own installer, so it applies to
installations made by the install script. It leaves one made by `apt`,
`dnf`, or `pacman` alone and says which package to get. It updates
the machine it runs on: on another host, run it there
([a host with its own Dreamer](remote.md#a-host-with-its-own-dreamer)). An installed
Dreamer Web is kept, and replaced only when the new version needs
another. See
[Installing Dreamer](install.md#update).
