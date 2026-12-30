# How Dreamer works

Think of two panes side by side. In one, a program prints a measurement.
In the other, a point appears on a graph. You can move the graph, close
it, or ask an agent to change what it shows, all while the program keeps
running.

Three decisions make this possible. tmux owns the running programs and
their layout. Dreamer's server gives agents and apps a way to observe
and act on them. The desktop can draw a pane as a terminal, native
components, or a web page. Together they form a workbench you can
program while you're using it.

[Build the graph yourself](build-an-environment.md) or read on to see
how the parts fit together.

## The short version

- **The harness works with you.** It uses its own model and login, and
  can reach Dreamer's tools through MCP or a supported session adapter.
- **tmux runs your terminal programs.** It owns sessions, windows, panes,
  and layout. They continue when the desktop closes.
- **The daemon makes the work accessible.** It exposes terminal state,
  jobs, apps, conversations, and remote hosts through a permission-scoped API.
- **The desktop draws the environment.** It renders terminals and native
  app views, and hosts Chromium pages on supported platforms.
- **Your files describe what to keep.** App packages, workspace recipes,
  settings, and scripts can be versioned together.

## How the pieces work together

Sharing a window is a layout choice. Sharing information is a separate
decision. Choose the smallest connection that does the job.

| What you want | How to do it |
| --- | --- |
| Read documentation beside a shell | Open a [web pane](web-panes.md). An ordinary page gets no Dreamer API bridge. |
| Follow numbers printed by a program | Use a [collector](collectors.md) to turn selected output into rows an app or agent can query. |
| Select a run in one pane and see its details in another | Give one [app instance](termapp.md#app-instances) two views of its state. |
| Tell independent tools a report is ready | Publish a [message](messages.md) to subscribers on the same daemon. |
| Follow changes to a job or a layout | Subscribe to [events](events.md) and query the current state when needed. |
| Have an agent open a tool or run a command | Connect a [harness](agents.md) and choose its [act level](grants.md#act-levels-and-approvals). |

The desktop, command line, apps, and agent tools meet at the same
[typed API](api.md). Here's how a request reaches the running work.

```mermaid
flowchart LR
    Human[You] --> Desktop[Dreamer desktop]
    Human --> Harness[Agent harness]
    Harness --> Tools[MCP tools]
    Desktop <--> Daemon[dreamerd]
    Tools <--> Daemon
    CLI[dream CLI] <--> Daemon
    Apps[App logic] <--> Daemon
    Daemon <--> Tmux[tmux: sessions and processes]
    Daemon <-->|SSH| Remote[Remote dreamerd and tmux]
```

A program can drive this system with the desktop closed. For example,
`dream ls --json` gives a script a list of sessions, windows, and panes.
An MCP client asks for `terminals_list`. A native app calls
`tmux.topology`. Each connection has its own grant.

## The four programs

| Program | What it does |
| --- | --- |
| `dreamer` | The desktop. A window shows a tmux session, with its windows as tabs and its panes as terminals, apps, or pages. |
| `dreamerd` | The background server. It starts on demand and manages mirrors, permissions, jobs, app instances, agent sessions, and host connections. |
| `dream` | The CLI, including app-building tools, the MCP server, and the SSH bridge. |
| `dreamer-termapp` | The app host. It runs packages, renders native components as a TUI, and publishes their views for the desktop. |

The desktop and headless tools are separate. A remote server needs no
window system or GPU. `dream status` reports the daemon's state.

## tmux, and which tmux

Dreamer uses its own tmux server by default, `tmux -L dreamer`. Your
existing default tmux server stays separate. You can choose another in
[settings](settings.md#tmux-server).

A session holds windows; a window holds panes. Dreamer follows that
layout and sends typed operations to tmux. Your editor, shell, build,
and terminal harness remain ordinary programs. Attach to the same work
from another terminal with `tmux -L dreamer attach`.

Terminal parsing uses the pinned public libghostty-vt API, and Dreamer's
renderer draws the result. tmux and the renderer each have supported
subsets; [terminal compatibility](terminal-compatibility.md) records them.

## What the daemon adds

A **mirror** is the daemon's copy of a pane's screen and retained
history. It lets a desktop display a running pane and an agent read its
text. Mirrors have resource budgets, and inactive panes can become cold;
Dreamer does not promise an unlimited archive of all output.

[Collectors](collectors.md) turn matching output into bounded tables.
[Filters](filters.md) react to lines, and [scripts](scripts.md) automate
work in the background. These observe the output without changing what
the program wrote or another tmux client sees.

[Jobs](jobs.md) keep records of managed commands. [Agent sessions](agent-sessions.md)
keep conversations for apps and scripts. [App instances](termapp.md#app-instances)
run shared logic for several views. Each can be useful while the desktop
is closed.

## Apps

An app is a package with a manifest and an interface for some part of
your work. It can be small enough to make during a conversation, or grow
into a workbench you use every day.

| Build with | What you get |
| --- | --- |
| A manifest or TypeScript | Dreamer's native components: tables, forms, charts, conversations, and more, with a TUI representation |
| A process in Rust or another language | The same components, driven through the app protocol by a program with OS access |
| A web page | HTML, CSS, and JavaScript, with an app-origin bridge to the API; Rust/Wasm can run in the page too |

A native app describes its view with Dreamer's components. The desktop
draws them, and the app host can render them as text for a tmux client.
Existing macOS and Linux GUI windows stay in their own applications.
For a browser interface, Chromium draws the page locally and plain tmux
shows a placeholder.

### One pane or a whole workbench

A **pane app** runs in the pane that displays it. An **instance** runs
once under the daemon and can publish several named **views**, each shown
in its own pane. A **window app** supplies a layout combining views with
ordinary terminals. A **pinned app** can appear at the side of each new
window.

[Apps](apps.md) takes you from a first native app to these larger forms,
and shows when to choose a web or process app.

## Agents

The **harness** is the agent program, such as pi, Claude Code, Codex, or
opencode. It owns the model interaction. Dreamer offers three ways to
work with one:

1. Run its terminal interface in a pane, beside your work.
2. Let the daemon run a conversation through a supported protocol, and
   show it in an app.
3. Send a single prompt through a configured provider.

These paths have different adapters and capabilities. Any terminal CLI
can run in a pane; an MCP client can use Dreamer's tools; a custom ACP
agent can be configured for managed sessions. Selecting a harness alone
does not connect every tool automatically. [Agents](agents.md) explains
the setup for each path.

## Permissions in one minute

A **grant** limits a connection's Dreamer API methods and targets.
Apps declare the capabilities they need; agents typically use an act level:

| Level | Through Dreamer's tools, the agent may… |
| --- | --- |
| `observe` | Read, search, and watch panes; use collectors and add memory |
| `own` | Also act in panes and windows it created |
| `elsewhere` | Also request actions in your panes, with approval by default |

The owner connection has full authority. An app or agent cannot widen its
own grant. Web inspection and access through remote hosts require
additional capabilities. [Grants](grants.md) covers the details and the
setting that changes approval behavior.

These grants govern the API. TypeScript app logic runs in a sandbox;
an external process app or terminal harness runs with the privileges of
the user who starts it. Its own file, shell, and network access are a
separate boundary.

## Local and remote

Your desktop can show sessions on your laptop, on a server in your
network, and on an [instance or container](remote.md#temporary-instances-and-containers)
you brought up this morning. Each session and its panes belong to one
tmux server. Each machine runs its own daemon and keeps its own files,
app installations, and harness logins.

The local daemon connects to remote daemons through system SSH. Terminal
state and native app views stream back to the desktop, which draws them
locally. A headless host needs no display server or GPU for Dreamer.
Chromium also runs locally. SSH forwarding makes the remote host's
loopback services available to the page, and a host profile can route
page requests through that host. [Remote hosts](remote.md) explains
setup and recovery.

## What survives what

| Event | What happens |
| --- | --- |
| Close the desktop | tmux programs, daemon-managed work, and app logic continue. Browser pages depend on the desktop and reload when shown again. |
| Lose SSH | Remote processes continue. Views reconnect when the link returns; failed actions are not replayed automatically. |
| Restart the daemon | tmux programs continue. Agent transcripts remain; conversations resume when used. Recorded app instances with surviving view panes start again, and pane apps reconnect. Instance memory is not automatically restored. |
| Close a pane | Its terminal program ends. Closing an instance's view is distinct from stopping the instance; window apps stop when their last view closes. |
| Stop tmux or reboot | The terminal processes end. Saved workspace recipes can recreate a layout and start commands; they do not resume process memory. |

## Where things live

Your **environment** is the configuration directory, normally
`~/.config/dreamer/`, together with the setup it describes. `dream env`
can version its settings, app packages, workspace files, and automation.
A **workspace file** describes a tmux session to create or recreate.

Project source, harness credentials, daemon state, and live processes
are separate from an environment save. Host profiles and memory are
excluded from environment versioning. Use `dream config-dir` for the
configuration path and `dream doctor` for the other paths.

[The environment](environment.md) covers saving and sharing;
[Workspaces](workspaces.md) covers layout recipes.

## Words used in these pages

| Word | Meaning |
| --- | --- |
| Session, window, pane | tmux's own: a session holds windows, a window holds panes. In the desktop, a tmux window is a tab. |
| Daemon | `dreamerd`, the background program everything talks to. |
| Mirror | The daemon's copy of one pane's terminal state. |
| Grant | What one connection to the daemon may do. |
| Act level | How far an agent may act: `observe`, `own`, or `elsewhere`. |
| Approval | A question the daemon asks you before an agent acts in one of your panes. |
| App | A package that supplies an interface for one pane or a whole window. |
| App host | `dreamer-termapp`, which runs packages, publishes views, and draws native components as a TUI. |
| Instance | An app the daemon runs once, with no pane of its own, for several panes to show. |
| View | One named screen of an app. A view pane shows one view of an instance. |
| Window app | An app that opens a whole tmux window: views plus terminals. |
| Pinned pane | A pane the daemon adds to every new window. |
| Harness | The agent program a session runs: pi, Claude Code, Codex, opencode, or an ACP agent. |
| Agent session | A conversation with an agent that the daemon runs, with no terminal of its own. |
| Provider | A way to run one prompt on a model, through a CLI you are logged in to. |
| Workspace | A file that describes a tmux session, so it can be brought up again. |
| Environment | Your settings, packages, workspace recipes, and automation, saved together in Dreamer's configuration directory. |
| Filter, collector | Rules that act on pane output: a filter reacts to lines, a collector turns them into rows. |

## Where to go next

- [Getting started](getting-started.md): your harness, work, and first app.
- [Build an environment](build-an-environment.md): put the pieces together.
- [The desktop app](desktop.md): the window, keys, and palette.
- [Apps](apps.md): build something for a pane or a window.
- [Agents](agents.md): run an agent and decide what it may do.
