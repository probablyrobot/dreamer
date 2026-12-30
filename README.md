# Dreamer

<img src="packaging/icons/linux/128.png" width="96" height="96" alt="Dreamer’s halftone moon">

**Build the world you want to work in.**

Dreamer is an **agentic workbench** born out of tmux. We believe the
distance between *“I wish this existed”* and *“I’m using it”* should
be a conversation.

> Plot my last four experiments on one graph, right beside the run
> that’s still going.

Your agent builds it. As the next point appears, you notice that all
four curves bend at the same step.

> Now show me where the learning rate changed.

A minute ago, you wanted a graph. Now you’re inventing a new way to
see your work, and the instrument is taking shape as you use it.

[Read the manifesto](docs/manifesto.md) · [Install](#install) ·
[Build your first workbench](docs/build-an-environment.md) ·
[Explore the docs](docs/README.md)

<p align="center">
  <a href="docs/images/workspace.png"><img src="docs/images/workspace.png" width="820" alt="A remote training workbench on macOS with an agent beside native views of evaluations, costs, experiments and loss curves"></a>
  <br>
  <em>A training workbench running on a remote host, drawn on a Mac.</em>
</p>

## Software you can shape like clay

Dreamer is an application framework designed to be driven by agents.
You can dream up a tool so particular to this afternoon’s work that
no one else would ever build it. Or you can build the application
your whole team will open every morning. Both can begin in the
terminal in front of you.

Start with a **pane**. It can hold a terminal, an agent harness,
a native Dreamer app, a website, or a web application. A window can be a
collection of independent tools or a single application with several
views and live terminals. You can rearrange it even while it's running.

- **Start with what you have.** Run pi, Claude Code, Codex, opencode, or
  your own CLI alongside the editor, shell, and services you already use.
  [Connect your harness](docs/agents.md) to give it Dreamer's tools.
- **Let the pieces work together.** A [collector](docs/collectors.md) can
  turn lines from a terminal into rows for a chart. Views of one app can
  share state. Separate apps can [exchange messages](docs/messages.md).
  A [conversation](docs/agent-sessions.md) can live inside the app itself.
- **Build for an afternoon or for years.** Your agent can write an app,
  try it against sample data, and open it for you. Close an ad hoc tool
  when it has served its purpose. For a [production application](docs/apps.md#from-an-experiment-to-production),
  test the interactions, review permissions, ship a versioned package,
  and keep a way back.

You can also drive Dreamer entirely from code. The [CLI](docs/cli.md),
[typed API](docs/api.md), [MCP tools](docs/mcp.md), and
[Rust SDK](crates/sdk/README.md) give people, agents, and programs ways
to orchestrate the same work, each with its own [permissions](docs/grants.md).

## Work here. Run anywhere you can reach over SSH.

tmux owns the sessions, windows, panes, and programs. Close the desktop
and your build keeps running. Come back in Dreamer or attach from a
plain terminal. Native apps built with Dreamer's components have a text
interface there too.

Keep a local session open alongside one on a machine across the room,
a cloud instance, or a container you've spun up for a single experiment.
Each remote host needs SSH, tmux, and the headless Dreamer server.
Dreamer streams terminal state and native app views over SSH and draws
them on your desktop. Chromium runs locally, even when the development
server is on the other side of the network.

Each layout belongs to one host. You decide where your code, data, and
agents run. [Connect a host](docs/remote.md) or
[see what runs where](docs/overview.md#local-and-remote).

## Install

```sh
curl -fsSL https://github.com/probablyrobot/dreamer/releases/latest/download/install.sh | sh
```

- **macOS 15 or later on Apple Silicon** or **Linux x86-64 or ARM64**
  with glibc 2.39 or later.
- **tmux 3.8 or later.** Check with `tmux -V`. On macOS, run
  `brew install tmux`. Some Linux distributions ship older versions.
- **Linux desktops** need Wayland or X11 and a working Vulkan driver.
  The headless server and CLI need no display or GPU.
- **Web panes** use Dreamer Web, the Chromium component available on
  Apple Silicon Macs and Linux x86-64 desktops.

The standard installer puts `Dreamer.app` in Applications on macOS and
the Linux desktop under `~/.local`. Both put commands in `~/.local/bin`
without needing root. On x86-64 Arch and derivatives the default is a
system package. The installer uses `sudo pacman` to bring in Dreamer
and tmux. Run `dream update` for future releases.

[Installation options and troubleshooting](docs/install.md) ·
[Release packages](https://github.com/probablyrobot/dreamer/releases)

## Your first session

Open Dreamer with `open -a Dreamer` on macOS or `dreamer` on Linux.
In the new shell, start the default harness and follow pi's login prompt.

```sh
dream agents update
dream agents open
```

Already have a favorite harness? [Choose it and connect its tools](docs/agents.md#use-claude-code-codex-or-opencode).
You can open it beside any pane from the command palette
(Cmd-Shift-P on macOS, Ctrl-Shift-P on Linux).

Try a request with a result you can test yourself.

> Build a native pane that lists my terminals. Show the command in each
> one and let me jump to it with Enter. Preview it with sample data,
> then open it beside this conversation.

Or try the same idea from a shell in a directory where you keep projects.

```sh
dream app new panes
dream app check panes
dream app preview panes --text
dream app test panes
dream app install panes
dream app launch local.panes
```

The template leaves the source in `./panes`. The last command opens the
installed copy in a new tab. Pick a pane and press Enter.

[Getting started](docs/getting-started.md) walks you through the first
session. [Build a workbench](docs/build-an-environment.md) takes you from
a live stream of numbers to a working application.

## Take it further

| What you want to do | Where to start |
| --- | --- |
| Build with native components, TypeScript, Rust, HTML or WebAssembly | [Apps](docs/apps.md) · [Designing apps](docs/app-design.md) · [Examples](examples/apps) |
| Find an existing tool or open a web page | [App catalog](docs/app-catalog.md) · [Web panes](docs/web-panes.md) |
| Make the desktop your own | [Desktop](docs/desktop.md) · [Settings](docs/settings.md) · [Keys](docs/input.md) |
| Recreate a layout or version your setup | [Workspaces](docs/workspaces.md) · [Environments](docs/environment.md) |
| Automate work between sessions | [Jobs](docs/jobs.md) · [Scripts](docs/scripts.md) · [Extensions](docs/extensions.md) |

Dreamer is under active development. See the [changelog](CHANGELOG.md),
[terminal compatibility](docs/terminal-compatibility.md), and
[full documentation](docs/README.md).

## Build from source

```sh
cargo xtask doctor
cargo xtask deps prepare --locked
cargo build --workspace --locked
```

[Building Dreamer](docs/building.md) covers prerequisites, repository
structure, and verification.

## License

Apache-2.0. See [LICENSE](LICENSE), [NOTICE](NOTICE), and
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
