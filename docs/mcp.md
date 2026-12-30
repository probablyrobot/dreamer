# MCP

The Model Context Protocol (MCP) lets an agent reach the workbench
from a pane or another application on the same machine. Ask it to find
the terminal running a server, follow the next error, or build an app
to track the errors you care about.

`dream mcp` serves tools over standard input and output. The client
starts it with a [level of access](#choose-what-the-agent-may-do).
The daemon checks requests against that grant. The [app tools](#app-tools)
also let an agent check a package and show you a preview before you
decide whether to install it.

A daemon-managed [agent session](agent-sessions.md) gets its server
automatically. For Claude Code, Codex, or opencode that you run yourself,
including with [`dream agents open`](agents.md#a-harness-in-a-pane),
use the setup below or [the Dreamer plugin](#the-dreamer-plugin) where
supported. Dreamer's [pi profile](pi.md) includes its own tools.

## Connect Claude Code, Codex, or opencode

Claude Code:

```sh
claude mcp add dreamer -- dream mcp --level elsewhere
```

Codex:

```sh
codex mcp add dreamer -- dream mcp --level elsewhere
```

opencode (`--global` writes it to opencode's own configuration, for every
project):

```sh
opencode mcp add --global dreamer -- dream mcp --level elsewhere
```

Each command stores a stdio server named `dreamer` whose command is
`dream` with the arguments `mcp --level elsewhere`. For another MCP
client, or to write the entry by hand, the JSON form is:

```json
{
  "mcpServers": {
    "dreamer": {
      "command": "dream",
      "args": ["mcp", "--level", "elsewhere"]
    }
  }
}
```

and the Codex form, in `~/.codex/config.toml`:

```toml
[mcp_servers.dreamer]
command = "dream"
args = ["mcp", "--level", "elsewhere"]
```

`dream` must be on the client's `PATH`, or give its full path. The
server connects to the running daemon and starts it if it is not
running.

`dream agents check` shows whether the registration works: whether the
harness connects to the server, and at which level
([agents.md](agents.md#check-that-a-harness-can-use-dreamer)).

Codex passes an MCP server only a few of its own environment variables.
If you run Dreamer with `DREAMER_RUNTIME_DIR` or another `DREAMER_*`
variable set, give it to the server too (`codex mcp add --env
DREAMER_RUNTIME_DIR=... dreamer -- dream mcp ...`).

## The Dreamer plugin

The repository is also a plugin marketplace. The `dreamer` plugin bundles
this MCP server (at the `elsewhere` level) with Dreamer's three skills:
`dreamer-config`, `dreamer-manage`, and `dreamer-apps`.

Claude Code:

```sh
claude plugin marketplace add probablyrobot/dreamer
claude plugin install dreamer@dreamer
```

Codex:

```sh
codex plugin marketplace add probablyrobot/dreamer
```

Then install `dreamer` from the plugin list (`/plugins`).

The plugin runs the `dream` on your `PATH`, so install Dreamer first. If
you only want the skills, `dream skills install` writes them without a
plugin.

## Choose what the agent may do

The options decide the server's [grant](grants.md), which the daemon
checks on every call:

```sh
dream mcp --level observe                        # read, search, and watch; never act
dream mcp --level own                            # also act in panes the agent created
dream mcp --level elsewhere                      # also act in your panes, after you approve
dream mcp --level elsewhere --web-inspect        # also read and drive pages in web panes
dream mcp --level own --hosts devbox,buildbox    # also reach these two hosts, at the same level
dream mcp --level observe --hosts all            # also read on every host
dream mcp --level own --describe                 # print what these options give, and serve nothing
dream mcp --method terminal.read --pane %3       # only reading pane 3
dream mcp                                        # no options: your full authority
```

Use a `--level` for an agent. Without any option the server holds the
authority of the user who started it, and nothing asks before it acts.
[Narrowing](#narrowing) lists every option and the methods each level
holds.

At the `elsewhere` level, an action on a pane the agent did not create
waits for your answer, for up to 60 seconds, before it runs or fails; see
[Act levels and approvals](grants.md#act-levels-and-approvals).
`dream approvals` lists what is waiting. Answer with `dream approvals
allow ID` (add `--pane` to stop asking for that pane) or `dream approvals
deny ID`.

## Terminal tools

These are the tools an agent uses to see and work with terminals. Each
acting tool goes through the act level of the server's grant
([grants.md](grants.md#act-levels-and-approvals)).

| Tool | Does | API |
| --- | --- | --- |
| `terminals_list` | Every pane: session, window, command, directory, title, size, tier, time since its last output, and whether this session created it | `terminal.list` |
| `terminal_read` | A pane's screen as text, or with `lines` the last N lines of history and screen | `terminal.read` |
| `terminal_search` | A regular expression (or plain text) over one pane's or every pane's newest lines (every pane but the one the server runs in, `TMUX_PANE`, which shows the agent's own question and answers; name it in `panes` to search it), bounded in lines, matches, bytes, and time | `terminal.query` |
| `terminal_watch` | Wait until a pattern appears in a pane's new output, the pane goes quiet for `quiet_ms`, or (`exit`) its program ends, or the timeout (default 30 s, at most 10 min). Returns `matched`, `quiet`, `exited`, `closed`, or `timeout`, the matching line, and a job's exit status | `terminal.watch` |
| `terminal_run` | Run a command (`argv`, or `command` through `/bin/sh -c`) as a job in a new window, or a pane split from `split`, which this session then owns; wait for it (default 60 s) and return its exit status and output. A run that ends within the wait closes its window or pane once the output is returned, unless `keep` is set; one that outlasts the wait keeps going in its window, for the session to follow and close. If the pane is gone before its output was read (someone closed it, or its window or session), the answer comes at once with `output_lost` set | `terminal.run` |
| `terminal_send` | Type `text`, paste `paste`, and press `enter` in a pane, under this session's interaction lease on it. Once a person types into that pane, the session refuses to type there again | `leases.acquire`, `terminal.input` |
| `layout_split` | Split a pane, optionally running an exact program; this session owns the new pane | `actions.submit` |
| `layout_select` | Select a pane or a window | `actions.submit` |
| `layout_rename` | Rename a window or a session | `actions.submit` |
| `layout_move` | Move a pane into another window or a new window of its own | `actions.submit` |
| `layout_zoom` | Toggle a pane's zoom | `actions.submit` |
| `layout_close` | Close a pane or a window; outside what this session created, this always asks | `actions.submit` |

`terminal.watch` and `terminal.run` read the pane's mirror the way taps
do, every 50 ms and only when something changed, so they never hold up
the pane. A pattern in `terminal_watch` matches lines written after the
watch starts (and the line being written, such as a prompt); quiet
counts from the pane's last output, which may be before the watch.
`exit` means the pane's program ended: a job's or run's program, or a
program whose pane tmux reports dead.

## Collector tools

Collectors are standing rules in the daemon that turn terminal output into
rows ([collectors.md](collectors.md)). An agent sets one up once and asks
for what it gathered later, instead of re-reading scrollback.

| Tool | Does | API |
| --- | --- | --- |
| `collector_create` | Start a collector: a `preset` (`errors`, `test-failures`, `commands`, `urls`, `paths`) and/or `from`, `when`, `capture`, `keep`, `per_second`, as in a definition. Parts given replace the preset's; the name defaults to the preset's | `collect.create` |
| `collector_query` | A collector's rows, oldest first, filtered by `panes`, exact `fields` values (an object, such as `{"test": "a"}`), `since_s` (the last N seconds), and `after` (a row id); or with `group_by` the count of rows per value, most first | `collect.query` |
| `collector_list` | Each collector's definition, state, counts, followed panes, and last error | `collect.list` |
| `collector_stop` | Stop a collector (its rows stay); with `delete`, remove it and its rows | `collect.stop` |

Collectors only read, so act levels do not govern them: at every level,
`observe` included, the agent may create, query, and stop collectors.
They need `all_panes` unless `from` lists only panes in scope
([collectors.md](collectors.md#grants)). MCP has no way to wake an agent
when a row arrives; an agent asks with `collector_query` and `after` (the
last row id it saw). Dreamer's pi extension does wake its agent
([agents.md](pi.md#dreamers-tools-inside-pi)).

## App tools

An agent builds a pane app ([termapp.md](termapp.md#building-an-app))
with the same steps as `dream app`, then opens it for the user. The
`dreamer-apps` skill describes the loop, the TypeScript API, and the
components.

| Tool | Does | Through |
| --- | --- | --- |
| `app_new` | A working package from a template (`name`; `template`: `table`, `form`, `monitor`, `browse`, `chat`, `window`, or `web-rust`; `dir`, default the name) | `dream app new` |
| `app_check` | Build `app.ts` and check the package: `ok`, the grant it needs, and `problems`, each with `file`, `line`, `column`, and `message` | `dream app check --json` |
| `app_preview` | The app drawn from its fixtures: `mode` `text` (default; `size` WxH) returns the screen as text; `mode` `image` returns a PNG as the desktop draws it | `dream app preview --text`; for an image `apps.launch`, `apps.tree`, `apps.capture`, `actions.submit` |
| `app_test` | Replay `fixtures/events.jsonl` and compare each screen: `ok` and what differs; `update` records the screens drawn now | `dream app test` |
| `app_install` | Check, preview, and install the package; every version installed stays in the registry. Returns the installed `name` | `dream app install` |
| `app_versions` | The versions of an app (`id`) in the registry, with which is installed | `dream app versions --json` |
| `app_search` | The apps of the app repositories that match `words`, each with its id, version, tier, kind and origin ([app-catalog.md](app-catalog.md)) | `dream app search --json` |
| `app_info` | One version (`id`, `version`; default the installed one): manifest, grant, hash, source, size | `dream app info --json` |
| `app_rollback` | Install the version installed before, or `version` (`name`) | `dream app rollback --json` |
| `app_remove` | Uninstall `name`; its versions stay in the registry | `dream app remove --json` |
| `app_prune` | Drop versions that are not installed and not in the last `keep` saves | `dream app prune --json` |
| `app_launch` | Open an installed app (`name`) with the grant it declares: beside the pane the server runs in (`TMUX_PANE`, the chat's pane), beside `beside`, or in a `new_window`. Returns the new `pane`, which this session owns | `apps.launch` |

- **Directories.** `dir` is a package directory inside the apps
  directory: `DREAMER_APPS_ROOT` when set, else the working directory the
  server was started in (the harness's). A relative `dir` is taken from
  there. A path with `..`, or one that leaves the directory through a
  symbolic link, is refused; the tools read and write nothing outside it
  except the installed copy in Dreamer's apps directory.
- **Check problems.** `app_check` returns `ok`, `needs` (the grant the
  manifest asks for), and `problems`, each with `file`, `line`, `column`,
  and a `message` that names the fix where it can (``did you mean
  `table`?``). A syntax error has no entry in `problems`; it is in
  `error`, with its place. The check compares calls it can identify by name with the
  manifest's `capabilities`. The host also checks calls at runtime,
  including methods chosen dynamically.
- **Text, then image.** The text preview needs no daemon and works
  everywhere. The image preview needs a running Dreamer window: without
  one it fails at once with `no Dreamer window is running; --png needs
  one`, before opening anything. With one, it opens the preview in a new
  window of its own, waits until the desktop has drawn it, takes the
  image, and closes the window again.
- **Grants.** Checking, previewing as text, and testing need no level.
  Installing needs a grant that may launch apps (`apps.launch`, given
  from `own` up); at `observe` it is refused. Launching is an
  `apps.launch` call the daemon checks: the app's grant must be within
  the server's, beside a pane the server did not create it asks the user
  at `elsewhere` and is refused at `own`, and in a new window it only
  creates ([grants.md](grants.md#agents-and-apps)). An image preview
  launches and closes its own pane, so it needs `own` too.

## Browser tool

| Tool | Does | Through |
| --- | --- | --- |
| `browser_open` | Open an address in Dreamer's [browser](web-panes.md#the-browser), in a new web pane or in the web pane `pane`. Returns the `pane` and the `url`. Details below | `web.open`, `web.navigate` |

`browser_open` in full:

- **`url`** is a URL, or what a person would type into an address bar,
  such as `example.com` or `localhost:3000`.
- **Where it opens:** a new web pane beside the pane the server runs in;
  beside `beside`; in a `new_window`, which this session then owns; or,
  with `pane`, in that web pane.
- **Without Dreamer Web:** a new pane waits while the desktop adds
  [Dreamer Web](web-panes.md#dreamer-web) (or offers it). If it is not
  there and will not be, the call fails with the reason and the pane is
  closed.

The page runs in the user's desktop, with no Dreamer API; the agent
reads it with the page tools below, when its grant allows. Not at the
`observe` level; splitting or loading into a pane the session did not
create waits for the user's approval at `elsewhere` and is refused at
`own` ([grants.md](grants.md#act-levels-and-approvals)).

## Page tools

An agent reads and drives the page of a web pane, or of a web app's
pane, as the user's Dreamer window shows it
([desktop.md](web-panes.md#agents-and-pages)). Each needs `web.inspect` in
the server's grant, which an agent's grant holds only when given:
`dream mcp --level LEVEL --web-inspect`, or an agent session's grant that
lists it ([grants.md](grants.md#reading-and-driving-pages)).

| Tool | Does | API |
| --- | --- | --- |
| `web_read` | The page's `url`, `title`, and `text`; with `tree`, its accessibility tree as `nodes` (`node` id, `depth`, `role`, `name`, `value`) | `web.read` |
| `web_click` | Click an element named by `node` (from the tree) or `selector` (CSS, its first match) | `web.click` |
| `web_type` | Type `text` into the element named by `node` or `selector` (focused first), else where the page's focus is; `submit` then presses Enter | `web.type` |
| `web_screenshot` | The page as Chromium draws it, as image content | `web.screenshot` |

Clicking and typing act on the pane: refused at `observe`, at `own`
allowed in the web panes the session opened, and at `elsewhere` asked
for elsewhere. The clipboard is never used. With no Dreamer window
running, or one that does not show the pane, the tool fails and says
so.

## Memory tools

Durable memory ([memory.md](memory.md)) lets an agent keep facts across
sessions and harnesses. The context of each call is the server's working
directory (or `cwd`, if given), which picks the project, and the agent
session in `DREAMER_SESSION_ID`, if set.

| Tool | Does | API |
| --- | --- | --- |
| `memory_recall` | Memories matching `query` (none: the newest), best first; optional `scope` and `limit` | `memory.recall` |
| `memory_remember` | Keep `text` with its `kind` (`user`, `feedback`, `project`, `reference`) and `scope` (`user`, `host`, `project`, `session`); optional `title`, `description`, `links` | `memory.remember` |
| `memory_forget` | Delete the memory `id` | `memory.forget` |

Recall and remember are in an agent's grant at every level; forget from
`own` up ([memory.md](memory.md#grants)).

## Other tools

| Tool | Does | API |
| --- | --- | --- |
| `list_panes` | Sessions, windows, and panes, here or on `host` | `tmux.topology` |
| `list_runs` | Agent runs here and on connected hosts (`hosts`), with evidence | `agents.runs` |
| `read_pane` | A pane's screen and up to 500 lines of history, here or on `host` | `terminal.read` |
| `list_hosts` | The remote hosts Dreamer knows, and whether each is connected | `hosts.list` |
| `check_job` | A job's record: state, exit status, window, here or on `host` | `jobs.get` |
| `list_jobs` | Every managed job's record, here or on `host`: id, program, state (`running`, `succeeded`, `failed`, `killed`, `lost`), exit status or signal, and pane | `jobs.list` |
| `create_pane` | Split a pane, optionally running an exact program | `actions.submit` |
| `start_job` | Run an exact program as a job in its own window, here or on `host` | `jobs.start` |
| `send_input` | Type text into a pane, exactly as given, under the session's interaction lease on it. Once a person types into that pane, the session refuses to type there again | `leases.acquire`, `terminal.input` |
| `move_panes` | Gather panes into one window with a given name, existing or new; one action record per move | `tmux.topology`, `actions.submit` |
| `find_lines` | Which panes' recent lines contain some text, with the lines, here and on connected hosts (`hosts`). Like `terminal_search`, it leaves out the server's own pane unless `panes` names it | `terminal.query` |
| `check_action` | An action's record and outcome | `actions.get` |
| `cancel_job` | Stop a managed job | `jobs.cancel` |
| `watch_lines` | Install a filter that reports (and optionally marks) lines matching some text in panes, from now on | `filters.manage`, content read |
| `list_filters` | The filters this session may manage, with their counts | `filters.manage` |
| `stop_filter` | Remove a filter an app installed | `filters.manage` |

Each of these tools, and each terminal and collector tool, is one call
to the daemon over an ordinary connection. The
daemon checks the connection's grant and the target exactly as for any
other client ([grants.md](grants.md)), so MCP bypasses nothing. A refused
or failed call comes back as a tool error whose text is the daemon's
message. Results are JSON, as structured content and as text.

## Connected hosts

Every tool acts on the machine the server runs on, and a pane id means a
pane of that machine. Seven tools can also reach a
[connected host](remote.md), in two ways:

| Parameter | Tools | What happens | The grant needs |
| --- | --- | --- | --- |
| `host`: one connected host's name | `list_panes`, `read_pane`, `start_job`, `check_job`, `list_jobs` | That one call is forwarded to the host's daemon as a `hosts.call`, checked there against the server's grant, and the result says which `host` answered | The tool's own method, `hosts.call`, the host named, and every pane |
| `hosts`: names, or `"*"` for every live host the grant names | `find_lines`, `list_runs` | The daemon asks those hosts in the same call and names the host of each result | The tool's own method, the hosts named, and every pane |

No other tool takes a host: typing, running, the layout, collectors,
filters, apps, the browser, pages, and memory are local. `list_hosts`
names the hosts and says which are connected; it needs `hosts.list`.

- **A level reaches no host.** A server registered with `--level` alone
  lists the `host` tools, because they work here, and refuses a call
  that names a host. `hosts` on `find_lines` and `list_runs` is refused
  the same way.
- **`--hosts` names the hosts.** `dream mcp --level own --hosts devbox`
  holds everything `dream mcp --level own` holds, plus `hosts.list`,
  `hosts.call`, and the host `devbox`. Several names are separated by
  commas, and `--hosts all` is every host Dreamer knows, now or later.
  It adds to whichever methods the other options give, so nothing is
  restated and no tool is lost. A call for a host the grant does not
  name is refused, and the refusal gives the command that adds it. A
  grant that names panes (`--pane`) needs `--all-panes` as well, which
  also puts every pane of this machine in scope.
- **On the host, the same grant applies.** The call travels with the
  server's grant, and the host's daemon checks it as it checks a call
  from a connection of its own with that grant: the methods, the act
  level, and approvals
  ([grants.md](grants.md#act-levels-and-approvals)). At `observe` the
  server lists and reads panes and jobs on a host and starts nothing
  there. At `own` it starts jobs there, and the panes it created on a
  host are its own for as long as this machine stays connected to that
  host. At `elsewhere` an action in one of the host's other panes waits
  for an approval on the host, which is answered there
  (`dream approvals` on the host).
- **Only what the grant allows here is forwarded.** `hosts.call` adds no
  method: a server whose grant lacks `jobs.start` starts no job on a
  host either, and `tools/list` holds a `host` tool only when the grant
  allows that tool's own method.
- **The host needs API 1.96.** A host whose daemon is older cannot check
  a grant. A call for it from a narrowed server is refused before it is
  sent, with `dream hosts upgrade NAME` as the way to update the host.
  `hosts` on `find_lines` and `list_runs` asks such a host as before,
  since those two only read.
- **Pages stay separate.** `--hosts` gives no page access. Reading and
  driving pages takes `web.inspect` (`--web-inspect`); a page at a host's
  loopback address takes `web.forward`, and pages loaded through a host
  take `web.proxy`, which only `--method` gives
  ([grants.md](grants.md#reaching-a-hosts-loopback)).
- **Each host's result is its own.** Running a check on two hosts is two
  `start_job` calls and two `check_job` calls, and one can fail while
  the other succeeds; nothing spans hosts atomically.

`--hosts` with no name, as registered with Dreamer 0.30.0, means
`--hosts all`. Such a registration keeps working and reaches the same
hosts; what it may do on them is now what its level and methods allow,
where before it was everything. `dream agents check` says so for a
registration written that way.

### See what a registration reaches

`dream mcp OPTIONS --describe` prints what the server would hold with
those options, and serves nothing. Add `--json` for the same as JSON.

```
$ dream mcp --level own --describe
dream mcp --level own
  grant:   level own; every pane; no host
  methods: tmux.topology, terminal.list, terminal.read, ...
  hosts:   devbox (live), buildbox (not connected)
  `host`:  check_job, list_jobs, list_panes, read_pane, start_job: refused, this grant lacks `hosts.call` and a host named
           to add it and keep the rest of this grant: dream mcp --level own --hosts NAME
           (NAME: a host's name, several with commas, or `all` for every host)
           (a call forwarded to a host is checked by its daemon against this grant: the methods, the act level and approvals apply there too)
  `hosts`: find_lines, list_runs: refused, this grant names no host
  local:   the other 37 tools act on this machine only
  pages:   `web.inspect` not held: reading and driving pages in web panes
           `web.forward` not held: a page at a host's loopback address
           `web.proxy` not held: pages loaded through a host
```

With `--hosts devbox` the grant line ends in `hosts devbox`, and the
`host` line reads `each call is forwarded to the host it names (of
devbox), and checked there against this grant`.

The lists of tools come from the tools' own parameters, and hold only
the tools the grant lists. `dream agents check` says the same about the
command a harness has registered
([agents.md](agents.md#check-that-a-harness-can-use-dreamer)), and the
server tells its client in the instructions of `initialize`.

### Add hosts to a registration

Register the command `--describe` printed in place of the current one,
with the hosts' names for `NAME`. A harness stores the command, so
remove the entry and add it again:

```sh
claude mcp remove dreamer
claude mcp add dreamer -- dream mcp --level own --hosts devbox

codex mcp remove dreamer
codex mcp add dreamer -- dream mcp --level own --hosts devbox
```

For opencode, or an entry written by hand, add `"--hosts"` and
`"devbox"` to the entry's arguments. An
[agent session](agent-sessions.md#grants) takes its grant from whoever
creates it, so no option of this server widens it.

### When a call for a host fails

The tool error is the daemon's message and what to do next:

- **The grant does not reach the host:** ``devbox: terminal.read:
  `hosts.call` is not in this connection's grant``, or ``host `devbox`
  is not one this connection's grant names``, then that nothing ran on
  the host, the command that adds the host and keeps the rest of the
  grant, and that the host's daemon checks a forwarded call against the
  same grant.
- **The grant does not allow it on the host:** the host's own refusal,
  such as ``this connection only observes; it may not start a job in a
  new window``.
- **The host is not connected:** ``host `devbox` is not connected:
  connect it with `dream hosts connect devbox` ``, then that nothing ran
  and that `list_hosts` shows the hosts and why one is not connected. A
  profile in `hosts.yaml` that has not been connected since the daemon
  started gets the same message.
- **The name is no host:** ``no host named `devbox` ``, with the same
  advice.
- **The host is too old to check a grant:** ``the daemon on `devbox` has
  an API older than 1.96, and cannot check this connection's grant``,
  with `dream hosts upgrade devbox`.

## Listed tools

`tools/list` holds only the tools the server's grant lets it call, so an
agent does not spend its turns on calls that would be refused. A tool is
listed when the grant allows each API method in its row above (by name
or as `service.*`; the page tools through `web.inspect`, the filter tools
through `filters.manage` with content read) and its act level allows
acting: at `observe` no acting tool is listed, and `browser_open` and
`app_launch` need `own` or `elsewhere`. `hosts.call` lists no tool by
itself: a tool that takes `host` is listed when the grant allows the
tool's own method. The app tools that need no
daemon (`app_new`, `app_check`, `app_preview`, `app_test`,
`app_versions`, `app_info`, `app_search`) are always listed, and `app_install`,
`app_rollback`, `app_remove` and `app_prune` when the server may
install. The server reads
its grant once it has narrowed, so an agent session's grant counts too.

Calling a tool that is not listed is still refused by the daemon, with a
tool error saying why.

## Narrowing

`--method` (repeatable), `--pane %N` (repeatable), `--all-panes`, and
`--level` narrow the server's connection with `grants.narrow` before any
tool runs: the connection then holds exactly that grant and can never
widen it again. Without them, the server holds the authority of the user
who started it.

`--level observe|own|elsewhere` gives the connection an agent's grant:
every pane (unless `--pane` names some), the act level, and, unless
`--method` names others, the methods of the terminal tools. At `observe`
those are `tmux.topology`, `terminal.list`, `terminal.read`,
`terminal.query`, `terminal.watch`, `jobs.get`, `jobs.list`,
`actions.get`, `actions.list`, `agents.runs`, `collect.create`,
`collect.list`, `collect.query`, `memory.recall`, `memory.list`,
`memory.get`, and `memory.remember`; `own` and `elsewhere` add
`terminal.input`, `terminal.run`, `actions.submit`, `jobs.start`,
`jobs.cancel`, `collect.stop`, `memory.update`, `memory.forget`,
`apps.launch`, `apps.tree`, `apps.capture`, `web.open`, `web.navigate`,
`daemon.status`, and `daemon.version`. `--web-inspect` adds `web.inspect`, for the
[page tools](#page-tools), to whichever of these the grant holds, and
`--hosts NAME[,NAME...]` names the hosts the grant reaches (`--hosts
all`, or `--hosts` with no name: every host) and adds `hosts.list` and
`hosts.call`, for [connected hosts](#connected-hosts). A narrowed grant
without `--hosts` reaches no host, also when `--method hosts.call` lists
the method. Neither option narrows anything by itself: `dream mcp
--hosts` holds your full authority on this machine and every host, like
`dream mcp`, and `dream mcp --hosts devbox` with no level and no method
is refused, because nothing would limit it to that host.

`--describe` (with `--json` for JSON) prints the grant the other options
give, the hosts Dreamer knows, and which tools act where, then exits
([See what a registration reaches](#see-what-a-registration-reaches)).

## How it works

The server is built on the official Rust SDK for MCP (`rmcp`, pinned in
the [dependency baseline](dependency-baseline.md)), which speaks MCP
protocol versions up to 2026-07-28. It holds one ordinary connection to
the daemon, so the daemon works the same with no MCP client at all.
