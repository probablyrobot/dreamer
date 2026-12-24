# Dreamer

<img src="packaging/icons/linux/128.png" width="96" height="96" alt="Dreamer icon: a halftone moon">

A terminal for macOS and Linux where your shells, your agents, and small
apps share one workspace.

Dreamer draws every [tmux](https://github.com/tmux/tmux) pane as its own
native surface. tmux still owns your sessions, so they outlive the window
and everything that works in tmux works here. Around that, Dreamer adds
what a plain terminal lacks: agents that can see and drive panes with your
permission, panes that hold apps and web pages, and a daemon that keeps
watching your output when the window is closed.

<img src="docs/images/workspace.png" alt="Dreamer on macOS: a post-training experimentation workbench in one window on a remote host, with an agent's terminal pane beside five app panes that show a training project's evals, costs, and loss curves">

A post-training experimentation workbench built in Dreamer: an agent in a
terminal pane, beside app panes that show the project's evals, costs, and
training runs.

## Install

```sh
curl -fsSL https://github.com/probablyrobot/dreamer/releases/latest/download/install.sh | sh
```

This installs the latest release without root: `Dreamer.app` on macOS 15 or
later (Apple Silicon), or the desktop and tools under `~/.local` on Linux
(x86-64 and ARM64). Update later with `dream update`.

### Requirements

- **macOS 15 or later on Apple Silicon**, or **Linux on x86-64 or ARM64**
  with glibc 2.39 or later (Ubuntu 24.04, Debian 13, Fedora 40, RHEL 10
  and newer, Arch Linux and the distributions built on it).
- **[tmux](https://github.com/tmux/tmux) 3.8 or later.** Dreamer does not
  bring tmux: install it yourself (`brew install tmux`, or your
  distribution's package) and check with `tmux -V`. Without it, or with
  an older one, Dreamer's window has no panes to show. Where a system's
  own package is older than 3.8, take tmux from Homebrew or build it from
  its [releases](https://github.com/tmux/tmux/releases). On Arch, the
  install script's package brings tmux.
- **On Linux, for the desktop:** Wayland or X11, and a working Vulkan
  driver. The server and the `dream` tool need neither.

The install script checks tmux and says at its end when it is missing or
too old.

There are also `.deb` and `.rpm` packages and plain archives on the
[releases page](https://github.com/probablyrobot/dreamer/releases).
[Installing Dreamer](docs/install.md) has every option, including how to
uninstall.

## What you get

- **A native terminal on tmux.** Splits, tabs, windows, and sessions are
  real tmux objects, drawn on the GPU with one theme across the terminals
  and the window. Close the window and nothing stops.
  [The desktop app](docs/desktop.md)
- **Agents in panes.** Run pi, Claude Code, Codex, opencode, or any ACP
  agent beside your shells. Each uses its own login. What an agent may
  read or touch is a grant you choose, and anything beyond it asks you
  first.
  [Agents](docs/agents.md), [grants](docs/grants.md)
- **Your panes as tools.** An MCP server lets the agent you already use
  read panes, run commands, watch for output, and arrange the layout.
  [MCP](docs/mcp.md)
- **Output you can query.** Filters act on lines as they appear. Collectors
  turn output into rows: test failures, commands and exit codes, errors.
  [Filters](docs/filters.md), [collectors](docs/collectors.md)
- **Apps in panes.** A small manifest or a TypeScript file becomes a table,
  a form, a chart, or a chat in a pane, drawn natively in the desktop and
  as a TUI everywhere else. An app can also fill a whole window, or sit
  pinned at the side of every window. [Apps](docs/apps.md)
- **Web pages in panes** on macOS, through a Chromium component installed
  on demand. [Web panes](docs/web-panes.md)
- **Remote hosts over SSH.** The same panes, agents, and tools on another
  machine, with no listener on either side. [Remote hosts](docs/remote.md)
- **Your setup, versioned.** Settings, themes, workspaces, scripts and
  apps are one directory you can save, restore, keep in a repository of
  your own, and clone onto another machine. What arrives from elsewhere
  does not run until you approve it. [The environment](docs/environment.md)
- **A command line for all of it.** `dream` does everything the window
  does, with no window. [dream](docs/cli.md)

## First steps

```sh
open -a Dreamer            # macOS; on Linux run `dreamer`
dream ls                   # sessions, windows, and panes
dream agents update        # install pi; then Cmd-J (Ctrl-Shift-J) opens the agent drawer
dream skills install       # teach Claude Code, Codex, and opencode to configure Dreamer
```

Split a pane with Cmd-D (Ctrl-Shift-O), and find every command in the
palette, Cmd-Shift-P (Ctrl-Shift-P). Settings live in
`~/.config/dreamer/dreamer.yaml` and apply as you save.

[Getting started](docs/getting-started.md) is a ten-minute tour, and
[How Dreamer works](docs/overview.md) explains the parts: tmux, the
daemon, apps, and agents.

## Documentation

[The documentation index](docs/README.md) lists every page. The ones most
people want:

| To | Read |
| --- | --- |
| Understand the parts and the vocabulary | [How Dreamer works](docs/overview.md) |
| Take a ten-minute tour | [Getting started](docs/getting-started.md) |
| Install, update, uninstall | [Installing Dreamer](docs/install.md) |
| Learn the window, keys, and palette | [The desktop app](docs/desktop.md) |
| Change fonts, themes, and behavior | [Settings](docs/settings.md) |
| Describe a session in a file | [Workspaces](docs/workspaces.md) |
| Run and connect agents | [Agents](docs/agents.md), [MCP](docs/mcp.md) |
| Work on another machine | [Remote hosts](docs/remote.md) |
| Build an app for a pane or a window | [Apps](docs/apps.md) |
| Write an extension in Rust | [Extensions](docs/extensions.md) |

## Status

Dreamer is at version 0.16 and changes quickly. macOS on Apple Silicon is
the most used platform. Linux packages are built and checked for every
release; on x86-64 they include web panes, with Chromium added by
`dream web install`. Linux on ARM64 has no web panes yet.
[Terminal compatibility](docs/terminal-compatibility.md) records what is
tested.

## Building from source

```sh
cargo xtask doctor
cargo xtask deps prepare
cargo build --workspace --locked
```

[Building Dreamer](docs/building.md) explains the prerequisites, the
checks, and the layout of the repository.

## Changes

[CHANGELOG.md](CHANGELOG.md) lists what changed in each version.

## License

Apache-2.0. See [LICENSE](LICENSE), [NOTICE](NOTICE), and
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
