# Agents

An agent in Dreamer can leave a working tool behind. Suppose you ask
why the same test keeps failing. Your agent can read the failure, run a
check in a pane you can watch, and make a view that groups the next
failures by test. Tomorrow you can open that view without asking the
question again.

The **harness** is the program you talk to. It handles the model and
login. Dreamer gives it a way to inspect the workbench and change it
within the [permissions you choose](#what-an-agent-can-see-and-do).
Running a CLI in a pane gives you its terminal interface. To use
Dreamer's tools, it also needs a connection.

For your first session, [open a harness](#start-an-agent) and
[check the connection](#check-that-a-harness-can-use-dreamer). If you
already talk to an agent in another application, you can
[connect it there](mcp.md).

## Three ways to work with an agent

| Way | What it is | Use it for |
| --- | --- | --- |
| **An agent in a pane** | The agent's own terminal interface, running in a pane like any program, opened wherever you want it. | Everyday work: ask, review, let it run commands beside your shells. |
| **An agent session** | A conversation the daemon runs, with no terminal of its own. Apps show it and write to it. It keeps going when no window is open. | Chat apps, monitors, anything scripted. See [Agent sessions](agent-sessions.md). |
| **A one-shot run** | One prompt, one answer: `dream agents ask`. | A quick question from a shell or a script. See [Agent providers](providers.md). |

Choose a harness for the kind of interaction you want.

| Harness | Program | Installed by |
| --- | --- | --- |
| `pi` (default) | pi | Dreamer, when you run `dream agents update` ([pi](pi.md)) |
| `claude` | Claude Code (`claude`) | You; found on `PATH` |
| `codex` | Codex (`codex`) | You; found on `PATH` |
| `opencode` | opencode (`opencode`) | You; found on `PATH` |
| any other name | An agent that speaks the Agent Client Protocol (ACP), by the `command` you give | You |

Which one a new session uses is a setting (`agents:` in `dreamer.yaml`).
A session that is already running keeps the harness it started with.

Every harness uses its own login. Dreamer never reads a harness's
credentials and never gives it an API key ([Logins](#logins)).

## Start an agent

Install pi once, then open your harness in a pane:

```sh
dream agents update      # download pi into Dreamer's data directory
dream agents open        # beside the pane you are in
```

`dream agents open` splits the pane and starts the harness's own
terminal interface in the new one. In the desktop, the palette has "Open
harness beside this pane" and "Open harness in a new window"
([desktop.md](desktop.md#a-harness-in-a-pane)). It is an ordinary pane:
open as many as you want, in any split or window, on this machine or in a
host's window.

The first time, pi has no login. The pane shows the reason and runs
pi's own login for the `openai-codex` provider (a ChatGPT Plus or Pro
subscription). pi starts once the login is ready. To use a Claude Pro or
Max subscription instead, see [The base model](pi.md#the-base-model).

You can also type the harness's command in any shell pane:

```sh
dream agents pi
```

`dream agents status` shows the installed release and the login state.

## Use Claude Code, Codex, or opencode

Install the CLI yourself, log in with it (`claude` or `codex` in a
shell, `opencode auth login` for opencode), and name it as the default
in `dreamer.yaml`:

```yaml
agents:
  default: claude      # or codex, or opencode
```

`dream config check` reports whether Dreamer finds the program and
whether it is logged in (opencode reports its login only when a session
starts). `dream agents open` and the palette's commands then run
`claude`, `codex`, or `opencode` from the daemon's `PATH`, as you would
run it in a shell. A harness that is already running is not replaced;
`dream agents open --harness NAME` starts another one beside it without
changing the default.

Two more steps give that CLI Dreamer's tools and instructions:

```sh
claude mcp add dreamer -- dream mcp --level elsewhere   # or: codex mcp add dreamer -- ...
opencode mcp add --global dreamer -- dream mcp --level elsewhere   # for opencode
dream skills install                                    # Dreamer's skills, for all three CLIs
```

[mcp.md](mcp.md#connect-claude-code-codex-or-opencode) explains the
first. Without it, a Claude Code, Codex, or opencode in a pane works
as it does in any terminal and cannot see your other panes. An
[agent session](agent-sessions.md) that the daemon runs gets the tools without
this step.

## Check that a harness can use Dreamer

A harness that starts and is logged in may still have none of Dreamer's
tools. `dream agents check` tells these apart for every harness in the
settings, or for the one you name:

```sh
dream agents check            # every harness
dream agents check claude     # one
dream agents check --json
```

```
Dreamer's daemon: running
Remote hosts: devbox (live)

claude (default)
  Dreamer's tools are connected at own: in a pane it can see your panes and act in the ones it
  creates.
  program:       /usr/local/bin/claude
  login:         ready
  in a pane:     tools connected at own: Claude Code connected to the server
                 registered as `dreamer`: dream mcp --level own
                 own: it may also type, run commands, and change the layout in panes it created.
                 Acting in your panes takes `elsewhere`.
                 pages: reading or driving a page in a web pane also needs `web.inspect`, which no
                 level includes; add `--web-inspect` to the registered command.
                 hosts: `host` on check_job, list_jobs, list_panes, read_pane, start_job is refused,
                 and so is `hosts` on find_lines, list_runs: reaching a connected host takes
                 `--hosts NAME[,NAME...]`, which names the hosts the grant reaches and adds
                 `hosts.call`; no level includes either. To add it and keep the rest of the grant,
                 register `dream mcp --level own --hosts NAME` in place of the current command
                 (NAME: a host's name, several with commas, or `all`). A call forwarded to a host is
                 checked by its daemon against the same grant, so the level applies there too, and
                 pages stay separate (`web.forward`, `web.proxy`). `dream mcp --level own
                 --describe` shows the whole grant and which tools act where.
  as a session:  the daemon gives each session Dreamer's tools, with the session's grant (`observe`
                 unless it is created with another); nothing is registered for it. `dream agents
                 sessions create --harness claude` starts one
  next:          dream agents open --harness claude
  then:          ask it to list your panes: the answer comes from Dreamer's `terminals_list` tool
```

Each harness gets one of these answers, and the command that takes the
next step:

| Answer (`state` in `--json`) | Means | Next |
| --- | --- | --- |
| `missing` | The program was not found | Install it (`dream agents update` for pi), or set `agents.NAME.command` |
| `logged_out` | The harness says it has no login | Its own login command (`claude auth login`, `codex login`) |
| `not_connected` | It runs and has no Dreamer MCP server: in a pane it works as in any terminal | The registration command (`claude mcp add dreamer -- dream mcp --level elsewhere`) |
| `connected` | A handshake with the registered server succeeded; the line names the act level (`observe`, `own`, `elsewhere`, or your full authority when the server has no option) | `dream agents open --harness NAME`, then ask the harness to list your panes |
| `failed` | The server is registered and did not answer | `dream status` |
| `not_verified` | Nothing above could be established | What the line says |

How each part is established:

- **Program and login** as in `dream config check`: the program is looked
  up, and the harness's own status command is asked (`pi auth check`,
  `claude auth status`, `codex login status`). opencode and a custom ACP
  agent have no such command, so their login is "not verified".
- **Tools in a pane** only from a handshake, never from the harness's
  name:
  - Claude Code checks its own servers: `claude mcp get dreamer` (or the
    server with `dreamer` in its name, such as the plugin's) starts the
    registered server and says whether it connected.
  - Codex lists its servers (`codex mcp list --json`) and does not start
    them outside a session, so `dream agents check` starts the registered
    `dream mcp` command itself, with the environment the registration
    gives it, and asks it for its tools. A registration that lacks a
    `DREAMER_RUNTIME_DIR` this shell has set is "not verified", because
    from Codex it would reach another daemon.
  - pi takes the tools from the extension in its profile and connects
    when it starts, so its line is "not verified" until you open it.
  - opencode's and a custom agent's list of servers is not read: "not
    verified", with the registration to add and the harness's own command
    that shows it.
- **The act level** is the `--level` of the registered command (for pi,
  `DREAMER_AGENT_LEVEL`, else `elsewhere`). The lines under it say what
  the level allows and that pages (`web.inspect`) and remote hosts
  (`--hosts`) are outside every level ([grants.md](grants.md)).
- **Hosts.** The line after the daemon's names the remote hosts Dreamer
  knows and whether each is connected. For a registered `dream mcp`, the
  `hosts:` line names the tools that take `host`, read from the tools'
  own parameters, and says whether the registration's options reach a
  connected host (hosts named with `--hosts`, and every pane), which
  hosts, and that the grant's level applies on them. When they do not,
  it gives the command to register in its place, which is the current
  one with `--hosts NAME` added, so the rest of the grant stays
  ([mcp.md](mcp.md#connected-hosts)). A registration with `--hosts` and
  no name reaches every host, and the line says so and how to limit it. In `--json`, `hosts` lists the
  hosts, `host_tools` the tools that take `host` and `hosts`, and each
  harness's `pane.capabilities.hosts` says whether its registration
  reaches them. pi's extension has no tool that takes a host.
- **As a session,** every harness gets the tools from the daemon, with
  the session's grant; no registration is involved
  ([Agent sessions](agent-sessions.md#grants)).

The check starts no model turn, reads no credential store, and changes
no harness's settings: it prints the command and you run it. When the
daemon is not running, no server is started to check, and the tools are
"not verified"; start it with `dream ensure-running`.

## Logins

- Each harness uses its own login: pi's `/login`, Claude Code's, Codex's,
  opencode's (`opencode auth login`). You log in with the harness, never
  with Dreamer.
- Dreamer never reads a harness's credential store. It asks the harness
  whether it is logged in (`pi auth check`, `claude auth status`, `codex
  login status`). opencode has no such question that does not list its
  stored credentials, so its login is reported when a session starts.
- Dreamer never falls back to a metered API key. It removes
  `ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN`, `OPENAI_API_KEY`, and
  `CODEX_API_KEY` from the environment of pi (`dream agents pi`), of
  Claude Code, Codex, or opencode that `agents.open` starts, of every
  agent session's harness, and of delegated and `dream agents ask` runs.
- No model turn starts without a login. You get the reason and the
  command that logs in
  ([No model turn without a login](pi.md#no-model-turn-without-a-login)).
  Claude Code, Codex, and opencode in a pane show their own login
  screen.
- A harness with your own `command` runs exactly as you wrote it, with
  the pane's environment. If you want it to use an API key, that is
  where to say so.

## What an agent can see and do

An agent reaches Dreamer through a [grant](grants.md) with an act level
([grants.md](grants.md#act-levels-and-approvals)):

| Level | The agent may |
| --- | --- |
| `observe` | List, read, search, and watch panes; use collectors; recall and remember |
| `own` | Also type, run commands, and change the layout in panes it created |
| `elsewhere` | Also act in your panes, after you approve each action or the pane |

- **pi** started by `dream agents pi` (and so by `dream agents open`) runs at
  `elsewhere`. Set `DREAMER_AGENT_LEVEL` to `observe` or `own` in its
  environment for less (`DREAMER_AGENT_LEVEL=observe dream agents pi`).
- **Claude Code, Codex, and opencode** hold what the `dream mcp` you
  registered was given (`--level`).
- **An agent session** holds the grant it was created with, at most its
  creator's. Created without one, it holds `observe`
  ([Grants](agent-sessions.md#grants)).

Approve or deny a waiting action in the Dreamer window, whose tab strip
shows the question with its answers, or with `dream approvals`. An agent's grant
cannot answer approvals.

To have your agents act without being asked (for example "close those
windows"), set `agents.approvals: never` in `dreamer.yaml`
([grants.md](grants.md#working-without-approvals)).

Reading and driving web pages needs one more entry, `web.inspect`
([grants.md](grants.md#reading-and-driving-pages)). Durable memory is
described in [memory.md](memory.md).

The grant limits what an agent does through Dreamer. The harness itself
runs with your privileges, like any program you start.

## Settings

```yaml
agents:
  default: pi                 # pi (default), claude, codex, opencode, or a name below
  pi:
    version: latest           # latest (default), or a release such as 1.5.2
    model: openai-codex/gpt-5.5  # optional; else the profile's provider and its default model
    agent_dir: ~/.pi/agent    # optional; else Dreamer's pi profile
    delegates: [claude, codex]  # default; the CLIs pi may hand tasks to, [] for none
    command: [pi]             # optional; run this pi instead of Dreamer's install
  claude:
    command: [claude]         # default
    model: opus               # optional
  codex: {}
  opencode:
    command: [opencode]       # default; sessions add `acp`
    mode: plan                # optional: the session mode, opencode's primary agent
  gemini:                     # any name: letters, digits, - and _
    protocol: acp             # required for a custom harness: pi, claude, codex, opencode, or acp
    command: [gemini, --experimental-acp]
    mode: default             # optional, ACP only: the session mode to set
  claude-opus:                # a second configuration of a built-in harness
    protocol: claude
    model: opus
```

- `default` must name `pi`, `claude`, `codex`, `opencode`, or a block
  under `agents`.
- `version`, `agent_dir`, and `delegates` apply to pi only. `delegates`
  lists `claude`, `codex`, both, or neither (`[]`); see
  [Delegation](pi.md#delegation-to-claude-code-and-codex).
- `protocol` says how Dreamer talks to the harness: `pi`, `claude`,
  `codex`, `opencode`, or `acp`. A built-in harness speaks its own (giving
  it is allowed but changes nothing; another value is refused). A custom
  harness must give one. With `acp` it also needs a `command`; with `pi`,
  `claude`, `codex`, or `opencode` and no `command`, it runs that program
  from `PATH` (pi: Dreamer's install). `opencode` is ACP with opencode's
  own start: its `command` is the opencode program, and sessions add
  `acp` to it.
- `mode` (ACP agents and opencode only) is a session mode the agent
  offers, set with `session/set_mode` when a session starts or resumes.
  Mode names are the agent's own. Some agents start in a mode that decides permissions
  themselves, so no approval ever reaches Dreamer; pick the mode that asks
  (for Claude Code's ACP adapter, `default`). For opencode, the mode is
  also its primary agent. A mode the agent does not offer stops the
  session from starting, with the modes it does offer.
- `command` is a program and its arguments. A bare program name is looked
  up on `PATH`.
- `model` is the model to ask for, as the harness names it. Without it
  the harness uses its own default. opencode takes no `model`: its model
  comes from its own configuration and the mode you pick.
- An unknown key, or a key that does not apply to that harness, is
  refused with its key path (for example `agents.pi.modle`), and the
  settings in force stay.

`dream config schema` lists every key. `dream config check` also reports
each harness: whether its program is there, and its login state by the
harness's own status command (`pi auth check`, `claude auth status`,
`codex login status`), and, for a custom harness, the protocol it speaks.
An ACP agent, opencode included, reports its login when a session
starts; for opencode the line says to log in with `opencode auth login`,
and no opencode command is run. These lines are information; they do not
change the exit status. Whether a harness has Dreamer's tools is
shown by [`dream agents check`](#check-that-a-harness-can-use-dreamer).

## A harness in a pane

`agents.open` (`dream agents open`, and the desktop's palette commands)
starts a harness in a new tmux pane: its own terminal interface, as you
would run it in a shell. With a pane, that pane is split side by side;
with a session, the harness gets a new window named after it. The new
pane is selected. Each call starts another harness; none is replaced.

- **Which program.** `agents.default` names the harness, unless the call
  names another one from the settings. With a
  `command`, that program and its arguments run exactly as given (no
  shell). Without one, pi runs only through `dream agents pi`, which
  checks Dreamer's pi profile (restoring the last good one if a change
  broke loading), shows the login step when pi has no login
  ([pi.md](pi.md#no-model-turn-without-a-login)), removes API-key variables,
  and passes `agents.pi.model`; it uses the managed install
  (`agents/pi/current/pi`), else `pi` on the daemon's `PATH`. When `dream`
  is not found beside `dreamerd` (or in `DREAMER_DREAM`), the pane says so
  instead of starting pi. `claude`,
  `codex`, and `opencode` (its terminal interface) are looked up on the
  daemon's `PATH`, and run without API-key variables. A custom ACP agent
  runs its `command`.
- **When it is missing,** the pane says so (for pi: run `dream agents
  update`) and closes on Enter; the answer carries the same reason.
- **Working directory:** that of the pane it was opened beside, or of the
  session's active pane for a new window.
- **Environment.** The pane gets `DREAMER_RUNTIME_DIR`,
  `DREAMER_STATE_DIR`, `DREAMER_DATA_DIR`, and `DREAMER_CONFIG_DIR`, so
  `dream` and Dreamer's tools inside the harness reach this daemon. For pi,
  `PI_CODING_AGENT_DIR` is `agents.pi.agent_dir`, else Dreamer's pi
  profile, `<data dir>/pi-profile`, created if missing.
- **On a host.** The daemon that answers reads its own settings and
  starts its own programs, so in a host's window the harness is the
  host's, with the host's `dream` and login.
- **A pane like any other.** Nothing marks it in tmux. It is saved with a
  workspace, and the [tier policy](settings.md#pane-tiers) treats it as
  it treats every pane.
- `agents.open` is for the user's own clients only: an app or agent
  grant cannot call it.

Versions up to 0.29 had a harness drawer (Cmd-J, `dream drawer`, and
`drawer:` in the settings). It is gone:

- A daemon that finds harness panes an older version parked in the tmux
  session `_dreamer_drawers` moves each into a new window of the session
  it belonged to, named after its harness, and removes that session. A
  parked harness whose session no longer exists stays in an ordinary
  session named `harness`. Every harness keeps running.
- A `dreamer.yaml` that still has `drawer:` is read as before; the key
  does nothing, and `dream config check` notes it.
- `drawer.toggle` and `drawer.status` remain in the API and always fail
  with `precondition`, naming `agents.open`.

## Notifications

Agents working in several panes need a way to get your attention.
Dreamer collects what they tell you in one list:

| Kind | When |
| --- | --- |
| `notification` | The agent said something to you |
| `permission` | It is waiting for your permission |
| `turn_end` | It finished its turn and is waiting for you |
| `ended` | Its run ended |
| `stale` | It stopped reporting while working or waiting for permission |

Each one names the harness, its session, the pane it runs in when it
runs in one, and one line of text.

The list holds what still needs you:

- **One item per finished turn.** A turn's end reported twice is one
  `turn_end`, and the harness's "waiting for your input" a minute later
  is that same item, with those words, not a second one. A subagent
  finishing is not a turn's end.
- **Gone once answered.** When a session goes back to work, its
  `turn_end`, `permission`, `notification` and `stale` items are dropped.
  `ended` stays until you clear it.
- **Never stale while it waits for you.** A session that finished its
  turn is idle, not stale, however long it waits.
- **In words.** An `ended` item says how: "closed by the user", "logged
  out", "session cleared", or "ended".

**Where they come from.** Claude Code reports through its hooks: run
`dream agents hooks --write ~/.claude/settings.json` once
([processes.md](processes.md#instrumented-runs-claude-code-hooks)).
[Agent sessions](agent-sessions.md) report by themselves: a request for
approval, and the end of each turn.

**Seeing them.** Dreamer ships an app for it, `dreamer.notifications`.
Pin it and every window has the list at its side:

```yaml
# dreamer.yaml
pinned:
  - app: dreamer.notifications
    side: right
    size: 30%
```

Newest first. Enter goes to the pane of the selected one; `c` clears the
list. It also runs in a pane of its own: `dream app launch
dreamer.notifications`.

**For your own tools.** `agents.notifications` returns the last 100,
newest first (pass the `latest` you were given as `after` to get only
newer ones), and `agents.clear_notifications` forgets them. Every new one
is also an `agents.notification` [event](events.md), with its id, kind,
and pane, so a client can follow them without polling. Notifications are
kept in memory: a restarted daemon starts with none.

## Skills

Dreamer ships short guides, called skills, that teach an agent how to
configure Dreamer, operate it, and build apps for it. pi has them from
the start. For Claude Code, Codex, and opencode:

```sh
dream skills install      # all three; or --claude, --codex, --opencode
dream skills              # list them
```

Claude Code and Codex can also take them as a plugin, together with
Dreamer's MCP server ([install.md](install.md#set-up-your-agents)).

## Memory

Agents can keep facts across sessions: what a project uses, what you
prefer, what was decided. It is stored on your machine unless you point
it elsewhere, and an agent reads and writes it only through its grant. [Memory](memory.md)
explains what is kept and how to look at it.

## More

- [pi](pi.md): the install, its login, Dreamer's profile for it, and
  handing tasks to Claude Code or Codex.
- [Agent sessions](agent-sessions.md): the API, the events, and how each
  harness is driven.
- [MCP](mcp.md): every tool an agent gets, and how to connect a client.
- [Grants](grants.md): exactly what each level allows.
- [Agentic panes](termapp.md#agentic-panes): an app with an agent inside.

## Not yet

- An automatic check for a newer pi release. `dream agents update`
  installs the newest release when you run it.
- `/selection` in pi: attaching the desktop's current selection. (An
  app's `composer` attaches it, as tmux's newest buffer.)
