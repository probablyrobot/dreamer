# How Dreamer works

Dreamer is a terminal built on tmux. This page explains the parts, how
they fit together, and the words the rest of the documentation uses. Read
it once and the other pages will make sense faster.

## The short version

- **tmux runs your programs.** Sessions, windows, and panes are real tmux
  objects. Dreamer never replaces tmux; it drives it.
- **A daemon watches and guards them.** `dreamerd` talks to tmux, keeps an
  up-to-date copy of every pane's screen, and decides who may read or
  touch what.
- **The desktop app draws them.** `dreamer` shows each pane as its own
  surface in a window. Closing the window stops nothing.
- **Everything else is a client of the daemon:** the `dream` command,
  apps that live in panes, and agents. They all use the same API, each
  with its own permissions.

```text
  you                                            your programs
   |                                                   |
   v                                                   v
+----------+        +------------------+        +--------------+
| dreamer  | <----> |     dreamerd     | <----> |     tmux     |
| (window) |        |   (the daemon)   |        | sessions,    |
+----------+        |                  |        | windows,     |
+----------+        | - mirrors panes  |        | panes        |
|  dream   | <----> | - checks grants  |        +--------------+
|  (CLI)   |        | - runs apps,     |
+----------+        |   agent sessions,|
+----------+        |   jobs, filters  |
| apps and | <----> |                  |
| agents   |        +------------------+
+----------+
```

## The four programs

| Program | What it does |
| --- | --- |
| `dreamer` | The desktop app. Each window shows one tmux session: its tmux windows as tabs, each pane as a terminal (or an app, or a web page). |
| `dreamerd` | The daemon. One per user. It starts by itself when something needs it and keeps running when the window is closed. |
| `dream` | The command line. Almost anything the window can do, `dream` can do from a shell or a script. |
| `dreamer-termapp` | The app host. It runs an app inside a pane and draws it as text, so the app also works in a plain terminal. |

You install them together and rarely think about them separately. The
one worth remembering is the daemon: when something looks stuck,
`dream status` tells you what it is doing.

## tmux, and which tmux

Dreamer keeps its sessions on **its own tmux server** (`tmux -L
dreamer`), so the tmux you may already use in another terminal is left
alone. Because the panes are real tmux panes:

- your programs keep running when you close the window, quit the app, or
  restart the daemon;
- `tmux -L dreamer attach` shows the same sessions from any terminal;
- tmux keys, tmux commands, and tmux configuration all still work.

You can point Dreamer at another tmux server instead
([settings.md](settings.md#tmux-server)).

## What the daemon adds

- **Mirrors.** The daemon keeps a copy of each pane's terminal state: the
  screen, the scrollback, the colors. This is why a window can show a
  pane that has been running for hours without replaying its output, and
  why an agent
  can read a pane's text without attaching to it.
  ([mirrors.md](mirrors.md))
- **Permissions.** Every connection to the daemon holds a *grant* that
  says what it may do. Yours can do everything. An app or an agent gets
  a narrow one. ([Permissions in one minute](#permissions-in-one-minute))
- **Things that run without a window.** Agent sessions, jobs, filters on
  pane output, collectors that turn output into rows, and apps the
  daemon supervises.
- **Remote hosts.** The daemon reaches another machine's daemon over
  plain SSH, so its panes appear beside your local ones.
  ([remote.md](remote.md))

## What survives what

| When this happens | Your shells and programs | Agent sessions | Apps |
| --- | --- | --- | --- |
| You close the window or quit the desktop app | Keep running | Keep running | Keep running |
| The daemon restarts (`dream restart`, an update) | Keep running | The conversation is kept; the session resumes when you next use it | An app instance that has a view pane open comes back by itself, and its panes reconnect. A simple pane app keeps running and reconnects by itself with the grant it had |
| tmux itself stops, or the machine reboots | End | The conversation is kept | End; a [workspace](workspaces.md) file brings your layout back |

## Apps

An app is a small program that shows something other than a terminal in
a pane: a table of test failures, a form, a chart, a chat. You describe
its interface once, and it is drawn twice: natively by the desktop, and
as text by the app host for any plain terminal.

There are a few ways an app appears:

| You want | Use | It is |
| --- | --- | --- |
| One app in one pane | A **pane app** | The simplest kind. Its program runs in the pane it is shown in. |
| The same app in several panes | **Views** of an **instance** | The daemon runs the app once, with no pane of its own. Each pane shows one of its views. |
| A whole window laid out for one task | A **window app** | An instance plus a window: some panes show its views, others are ordinary terminals it can read. |
| Something in every window | A **pinned pane** | A program, a web page, or an app (a pinned app) that the daemon adds at a side of each new window. |

[Apps](apps.md) builds a first app in a few minutes and grows it into a
window app.

## Agents

Dreamer does not ship a model. It runs the agent programs you already
have, each with its own login, and gives them a careful way to see and
drive your terminal. There are three ways an agent meets Dreamer:

1. **An agent in a pane.** pi, Claude Code, Codex, or opencode runs in a
   pane like any program, usually in the *drawer* at the bottom of the
   window. Through Dreamer's tools it can read other panes, run
   commands, and arrange the layout, within the level you chose.
2. **An agent session.** The daemon runs the agent with no terminal of
   its own, and apps show the conversation. This is how a chat app or a
   monitor works.
3. **A one-shot run.** `dream agents ask` sends one prompt and prints the
   answer. Some apps and delegated tasks do the same.

[Agents](agents.md) explains all three.

## Permissions in one minute

- Whoever can open the daemon's socket is you, and you can do everything.
- An **app** gets only what its package declares: certain methods, on
  certain panes. `dream app check` shows what that is before you install
  it.
- An **agent** gets an *act level*:

  | Level | The agent may |
  | --- | --- |
  | `observe` | Look: list, read, search, and watch panes |
  | `own` | Also act in panes and windows it created itself |
  | `elsewhere` | Also act in your panes, asking you first |

- Nothing an agent or app sends can widen its own grant, and no terminal
  output can either.

[Grants](grants.md) has the details, and `dream approvals` answers a
waiting request.

## Where things live

| What | Where |
| --- | --- |
| Settings, themes, workspaces, installed apps | `~/.config/dreamer/` ([settings.md](settings.md)) |
| The daemon's log and records | Its state directory; `dream doctor` prints the paths |
| Your sessions | Dreamer's tmux server: `tmux -L dreamer ls` |

The configuration directory can be saved and restored as one unit with
`dream env` ([cli.md](cli.md#the-environment)).

## Words used in these pages

| Word | Meaning |
| --- | --- |
| Session, window, pane | tmux's own: a session holds windows, a window holds panes. In the desktop, a tmux window is a tab. |
| Daemon | `dreamerd`, the background program everything talks to. |
| Mirror | The daemon's copy of one pane's terminal state. |
| Grant | What one connection to the daemon may do. |
| Act level | How far an agent may act: `observe`, `own`, or `elsewhere`. |
| Approval | A question the daemon asks you before an agent acts in one of your panes. |
| App | A program that draws an interface in a pane instead of a terminal. |
| App host | `dreamer-termapp`, which runs an app and draws it as text. |
| Instance | An app the daemon runs once, with no pane of its own, for several panes to show. |
| View | One named screen of an app. A view pane shows one view of an instance. |
| Window app | An app that opens a whole tmux window: views plus terminals. |
| Pinned pane | A pane the daemon adds to every new window. |
| Harness | The agent program a session runs: pi, Claude Code, Codex, opencode, or an ACP agent. |
| Drawer | The pane at the bottom of a window that holds your agent. |
| Agent session | A conversation with an agent that the daemon runs, with no terminal of its own. |
| Provider | A way to run one prompt on a model, through a CLI you are logged in to. |
| Workspace | A file that describes a tmux session, so it can be brought up again. |
| Filter, collector | Rules that act on pane output: a filter reacts to lines, a collector turns them into rows. |

## Where to go next

- [Getting started](getting-started.md): the first ten minutes.
- [The desktop app](desktop.md): the window, keys, and palette.
- [Apps](apps.md): build something for a pane or a window.
- [Agents](agents.md): run an agent and decide what it may do.
