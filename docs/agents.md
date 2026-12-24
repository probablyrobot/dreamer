# Agents

Your harness is a collaborator in the environment. It can inspect the
work running in your panes, run checks, build an app to make the results
clearer, and arrange the tools around the task. Dreamer supplies the
shared workspace and its API; the harness supplies the conversation and
model, using its own login.

You can work in the harness's terminal interface, connect an MCP client
from another application, or put a daemon-managed conversation inside an
app. Choose the path that suits how you want to work. Deeper integration
needs a supported protocol; running an arbitrary CLI in a pane alone does
not give it Dreamer's tools.

## Three ways to work with an agent

| Way | What it is | Use it for |
| --- | --- | --- |
| **An agent in a pane** | The agent's own terminal interface, running in a pane like any program. Usually in the *drawer*, a pane that slides up at the bottom of the window. | Everyday work: ask, review, let it run commands beside your shells. |
| **An agent session** | A conversation the daemon runs, with no terminal of its own. Apps show it and write to it. It keeps going when no window is open. | Chat apps, monitors, anything scripted. See [Agent sessions](agent-sessions.md). |
| **A one-shot run** | One prompt, one answer: `dream agents ask`. | A quick question from a shell or a script. See [Agent providers](providers.md). |

The program that does the work is called a **harness**. Dreamer knows
these:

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

Install pi once, then open the harness drawer:

```sh
dream agents update      # download pi into Dreamer's data directory
dream drawer show        # or press Cmd-J (macOS) or Ctrl-Shift-J (Linux) in Dreamer
```

The drawer is a tmux pane at the bottom of the window that runs the
harness's own terminal interface
([desktop.md](desktop.md#the-harness-drawer)). Each tmux session has its
own.

The first time, pi has no login. The drawer shows the reason and runs
pi's own login for the `openai-codex` provider (a ChatGPT Plus or Pro
subscription). pi starts once the login is ready. To use a Claude Pro or
Max subscription instead, see [The base model](pi.md#the-base-model).

To run pi in a pane of your choice instead of the drawer, run it there:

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
starts). The drawer then runs `claude`, `codex`, or `opencode` from the
daemon's `PATH`, as you would run it in a shell. A drawer that is
already running keeps its harness: press Cmd-Shift-J (Ctrl-Alt-Shift-J
on Linux) or run `dream drawer new --yes` to start a fresh one.

Two more steps give that CLI Dreamer's tools and instructions:

```sh
claude mcp add dreamer -- dream mcp --level elsewhere   # or: codex mcp add dreamer -- ...
opencode mcp add --global dreamer -- dream mcp --level elsewhere   # for opencode
dream skills install                                    # Dreamer's skills, for all three CLIs
```

[mcp.md](mcp.md#connect-claude-code-codex-or-opencode) explains the
first. Without it, a Claude Code, Codex, or opencode in the drawer works
as it does in any terminal and cannot see your other panes. An
[agent session](agent-sessions.md) that the daemon runs gets the tools without
this step.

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
  Claude Code, Codex, or opencode in the drawer, of every agent
  session's harness, and of delegated and `dream agents ask` runs.
- Except in the drawer, no model turn starts without a login. You get
  the reason and the command that logs in
  ([No model turn without a login](pi.md#no-model-turn-without-a-login)).
  Claude Code, Codex, and opencode in the drawer show their own login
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

- **pi** started by `dream agents pi` (and so the drawer) runs at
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
change the exit status.

## The harness drawer

The drawer ([desktop.md](desktop.md#the-harness-drawer)) runs the harness
in a tmux pane: its own terminal interface, as you would run it in a
shell. The daemon starts it the first time a session's drawer is asked
for.

- **Which program.** `agents.default` names the harness. With a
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
  update`) and closes on Enter. The next use starts the harness again.
- **Working directory:** that of the focused pane in the window it is
  first shown in.
- **Environment.** The pane gets `DREAMER_RUNTIME_DIR`,
  `DREAMER_STATE_DIR`, `DREAMER_DATA_DIR`, and `DREAMER_CONFIG_DIR`, so
  `dream` and Dreamer's tools inside the harness reach this daemon, and
  `DREAMER_DRAWER` with the session id (`$N`). For pi,
  `PI_CODING_AGENT_DIR` is `agents.pi.agent_dir`, else Dreamer's pi
  profile, `<data dir>/pi-profile`, created if missing.
- **Tagged in tmux.** The pane carries the user option
  `@dreamer_drawer_for` with its session id, so a restarted daemon finds
  it again, and other tmux clients can see which pane it is.
- **Never put to sleep.** While the pane exists the tier policy treats
  it as followed, so a hidden drawer keeps its mirror
  ([settings.md](settings.md#pane-tiers)).
- `drawer.toggle` is for the user's own clients only: an app or agent
  grant cannot call it.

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
