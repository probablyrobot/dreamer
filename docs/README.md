# Dreamer documentation

Dreamer lets you and your agent harness build a working environment around
a task. Start with a shell and a conversation, add native apps or web
interfaces, work on this machine or another over SSH, and keep the setup
when it becomes useful.

## Start here

1. [Install Dreamer](install.md).
2. [Get started](getting-started.md): connect a harness and make a first tool.
3. [Build an environment](build-an-environment.md): assemble a project
   workbench, use it remotely, and save it.
4. [Understand how it works](overview.md): execution, permissions, and
   what survives closing or restarting each part.

## Find your way

| You want to… | Read |
| --- | --- |
| Use the harness you already know | [Agents](agents.md), then [MCP setup](mcp.md) |
| Make a native tool, web app, or whole workbench | [Apps](apps.md) |
| Find something already built | [The app catalog](app-catalog.md) |
| Work on a server over SSH | [Remote hosts](remote.md) |
| Save a layout or your whole setup | [Workspaces](workspaces.md), [The environment](environment.md) |
| Change the look and behavior | [Settings](settings.md), [The desktop](desktop.md) |
| Understand what an agent may do | [Grants](grants.md) |

The guides below lead into detailed references. You do not need to learn
the internals to use Dreamer. When a page names a program, these are the
four installed together:

| Program | What it is |
| --- | --- |
| `dreamer` | The desktop app. It draws each tmux pane as its own surface. |
| `dreamerd` | The daemon. It drives tmux, mirrors every pane, and runs agents, jobs, and extensions. It starts on demand and keeps working when the window is closed. |
| `dream` | The command line for inspecting and controlling the environment, including app tools and the MCP server. |
| `dreamer-termapp` | The runtime for apps that live in panes. |

## Using Dreamer

| Page | What it covers |
| --- | --- |
| [Installing Dreamer](install.md) | Install, update, uninstall, packages for each system |
| [Getting started](getting-started.md) | Your harness, running work, a first app, and a saved setup |
| [Build an environment](build-an-environment.md) | A project workbench, from an improvised tool to a repeatable layout |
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
| [Apps](apps.md) | What apps are, and a walk from a first app to window apps and pinned apps |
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
