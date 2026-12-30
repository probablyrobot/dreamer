# Dreamer documentation

Dreamer is an agentic workbench and application framework built on tmux.
The fastest way to understand it is to put something in a terminal,
ask an agent for a better way to see it, and use the result.

[The manifesto](manifesto.md) tells the story behind Dreamer. These
guides are for the moment you want to try it.

## Start here

| If you're here to… | Follow this path |
| --- | --- |
| Spend ten minutes with Dreamer | [Install it](install.md), [open a harness and make a pane](getting-started.md), then [learn the desktop](desktop.md). |
| See how a whole window becomes an app | [Build a training workbench](build-an-environment.md) with simulated data, then [adapt it](apps.md). |
| Bring your own agent | [Choose a harness](agents.md), [connect its tools](mcp.md), and [decide what it may do](grants.md). |
| Build a tool other people rely on | [Choose an app model](apps.md#four-ways-to-write-one), [design the views](app-design.md), then [test and package it](apps.md#from-an-experiment-to-production). |
| Drive Dreamer from a program | Try the [CLI](cli.md) or [JSON-RPC](api.md#json-rpc-endpoint), then connect [events](events.md), [actions](actions.md), and [messages](messages.md). |
| Run on a different machine | [Connect over SSH](remote.md), [check a workspace on that host](workspaces.md#before-you-bring-one-up-on-another-machine), and [carry your setup with you](environment.md). |

## Find your way

A **pane** is a place to put a terminal, a harness, a native app view,
or a web page. A tmux **window** arranges panes together and appears as
a tab on the desktop. A **session** holds those windows on one host.
A **workspace** is the recipe for making a session again.

[How Dreamer works](overview.md) explains what happens when you close
a pane, lose a connection, or restart the server. When the guides name
a program, these are the four you'll meet.

| Program | What you use it for |
| --- | --- |
| `dreamer` | Work in the native desktop on macOS or Linux. |
| `dream` | Inspect and control the workbench, build and install apps, and connect agents through MCP. |
| `dreamerd` | Keep track of panes, jobs, agents, and host connections in the background. It starts on demand. |
| `dreamer-termapp` | Run apps, publish native views to the desktop, and draw text interfaces in tmux. |

## Using Dreamer

| Page | What it covers |
| --- | --- |
| [Manifesto](manifesto.md) | Why the workbench itself should be yours to build |
| [Installing Dreamer](install.md) | Install, update, uninstall, packages for each system |
| [Getting started](getting-started.md) | Your harness, running work, a first app, and a saved setup |
| [Build an environment](build-an-environment.md) | A training shell, a collector, and three views that follow the same experiment |
| [How Dreamer works](overview.md) | tmux, the daemon, the desktop, apps, agents, permissions, and a glossary |
| [The desktop app](desktop.md) | Panes, tabs, windows, keys, the palette, find, a harness in a pane |
| [Web panes](web-panes.md) | Web pages in panes: opening them, the browser controls, remote pages, and the Chromium component |
| [Settings](settings.md) | Every key in `dreamer.yaml`: fonts, themes, links, clipboard |
| [Input](input.md) | Keys, mouse, selection, copy and paste, scrolling |
| [Key schemes](key-schemes.md) | `dream keys`: a well-known set of tmux key bindings (Oh my tmux, tmux-sensible, tmux-pain-control, Zellij's manner) on Dreamer's tmux server, and back to your own |
| [Workspaces](workspaces.md) | Describe a tmux session in a file and bring it up |
| [The environment](environment.md) | Your setup, versioned: save and restore it, keep it in your own repository, set up another machine from it |
| [dream](cli.md) | The command-line interface |
| [Remote hosts](remote.md) | Work on another machine over SSH |
| [Images](images.md) | Images in the terminal (Kitty graphics protocol) |
| [Terminal compatibility](terminal-compatibility.md) | Which terminal features work, and how each is tested |

## Agents

| Page | What it covers |
| --- | --- |
| [Agents](agents.md) | The three ways to work with an agent; choosing one, logins, what it may do |
| [pi](pi.md) | The agent Dreamer installs: its login, profile, and tools |
| [Agent sessions](agent-sessions.md) | Conversations the daemon runs for apps and scripts |
| [MCP](mcp.md) | Let an agent read and drive your panes through `dream mcp` |
| [Grants](grants.md) | What a connection may do, and how approvals work |
| [Memory](memory.md) | Facts kept across agent sessions |
| [Agent providers](providers.md) | How Dreamer reaches a model through the CLIs you have |
| [Processes and agent runs](processes.md) | Which agents are running where |

## Automating and extending

| Page | What it covers |
| --- | --- |
| [Filters](filters.md) | Act on lines as they appear in panes |
| [Collectors](collectors.md) | Turn terminal output into rows you can query |
| [Scripts](scripts.md) | Small sandboxed Luau programs inside the daemon |
| [Jobs](jobs.md) | Long-running programs in their own tmux windows |
| [Host usage](usage.md) | CPU, memory, load, and uptime, for meters and charts |
| [Apps](apps.md) | Build a first native app, add views, open a whole window, and ship a versioned package |
| [Designing apps](app-design.md) | How to make an app clear and pleasant: layout, wording, tones, states, charts, keys; what `dream app check` advises |
| [The app catalog](app-catalog.md) | App repositories, searching them, tiers, and installing what you find |
| [Apps: the reference](termapp.md) | The manifest, every component, the script API, views and instances, packages |
| [The app process protocol](app-protocol.md) | Apps that draw their own view, and the Rust SDK |
| [Extensions](extensions.md) | Programs the daemon supervises, in Rust or any language |

## Reference

For people writing a client, an extension, or Dreamer itself.

| Page | What it covers |
| --- | --- |
| [dreamerd](daemon.md) | The daemon: lifecycle, socket, logs, service |
| [API schema](api.md) | The typed API every client uses |
| [Wire protocol](wire.md) | How clients talk to the daemon |
| [Topology](topology.md) | Sessions, windows, and panes as the daemon reports them |
| [Actions](actions.md) | Typed changes to tmux, and the action ledger |
| [Events](events.md) | The log of what changed |
| [Messages](messages.md) | Structured messages between connections |
| [Effects and replies](effects.md) | Titles, bells, clipboard writes, and query replies |
| [Pane mirrors](mirrors.md) | The daemon's copy of every pane's terminal state |
| [Taps](taps.md) | Bounded views of panes for monitors and agents |
| [tmux cold attach](tmux-bootstrap.md) | How a mirror starts from a pane already running |

## Developing Dreamer

| Page | What it covers |
| --- | --- |
| [Building Dreamer](building.md) | Prerequisites, build, tests, the repository layout |
| [Packaging](packaging.md) | Building packages, signing, and making a release |
| [Changelog](../CHANGELOG.md) | What changed in each version |
| [Dependency baseline](dependency-baseline.md) | Every pinned toolchain and native dependency |
| [Desktop internals](desktop-internals.md) | Frame scheduling, the renderer, and window checks |
| [Mac gate guest](mac-gate-guest.md) | Run window checks in a virtual Mac |
| [Linux desktop gate](linux-desktop-gate.md) | Evidence that windows render on a real Linux display |
