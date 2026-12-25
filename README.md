# Dreamer

<img src="packaging/icons/linux/128.png" width="96" height="96" alt="Dreamer icon: a halftone moon">

**A working environment you can shape with your agent.**

Dreamer brings agent harnesses, terminals, native apps, and web pages into
one desktop on macOS and Linux. Start with a shell and a conversation.
Build the tools the work calls for. Keep the environment that emerges,
or use it for an afternoon and throw it away.

The idea is to make the environment part of what you can build. A coding
agent can run your tests, but it can also make a panel for the failures,
open the app you are developing, and arrange the tools around the task.
A training run can have its own workbench of metrics and experiments.
An investigation can have a temporary dashboard that disappears when
the question is answered.

This is Dreamer's approach to the IDE: the harness helps you work on the
software **and on the place where you work**. Your editor can be one
part of that place. The layout, tools, and interfaces can change with
the problem.

<img src="docs/images/workspace.png" alt="Dreamer on macOS: a post-training experimentation workbench in one window on a remote host, with an agent's terminal pane beside five app panes that show a training project's evals, costs, and loss curves">

A workbench built in Dreamer: an agent beside apps for a training
project's evaluations, costs, and runs, working on a remote host.

## Start with your harness

Use pi, Claude Code, Codex, opencode, or a configured ACP agent. Dreamer
provides the place to work and the tools to control it; your harness
provides the conversation and model, using its own login.

Through Dreamer's tools, an agent can read and search panes, run work,
watch its output, arrange windows, and build and open apps. You can
inspect the same work, type in the same terminals, and decide what the
agent may change. Connect an MCP client from inside Dreamer or from
another application. A CLI harness can always run as a terminal program;
MCP and the supported session adapters provide deeper integration.

[Choose and connect a harness](docs/agents.md) ·
[Give it Dreamer's tools](docs/mcp.md)

## Make the interface the task needs

A Dreamer app can be a table, a form, a chart, a conversation, a web
interface, or a whole window combining several views with terminals.
Build one yourself, ask your harness to build it, or install an existing
app. Pin a useful tool beside every window.

There are several ways to build:

| Use | When you want |
| --- | --- |
| Native components, described in a manifest or TypeScript | Tables, forms, charts, and controls that follow Dreamer's theme and also work as a TUI in plain tmux |
| A process app in Rust or another language | Your own program, with access to files and other tools, publishing a native view through the app protocol |
| HTML, CSS, and JavaScript | A web interface, with a permission-scoped bridge to Dreamer's API |
| Rust compiled to WebAssembly | A browser canvas, simulation, or other computation inside a web app |

Native apps use Dreamer's components. Web apps use Chromium and need the
desktop to display their pages; plain tmux shows a placeholder. You can
also open an ordinary website or development server without making it
an app.

[Build an app](docs/apps.md) · [Browse apps](docs/app-catalog.md) ·
[Open a web page](docs/web-panes.md)

## Work where the work runs

Dreamer's foundation is tmux. Shells, editors, builds, and agents are real
processes in real tmux panes. Closing the desktop leaves them running;
you can come back through Dreamer or attach with a plain terminal.

The same desktop reaches other machines through your own SSH. A remote
host runs its processes and app logic there; Dreamer renders its terminal
state and native app views here. Browser pages render locally and can
reach a remote development server through the SSH connection. Local and
remote sessions are available in the same desktop, each with its own
host and layout.

[Work on another machine](docs/remote.md) ·
[Understand what runs where](docs/overview.md)

## Keep what proves useful

Some tools only need to exist for one task. Others become part of how you
work. Save a layout as a workspace, package an app, or version your
settings, apps, and workspace recipes together with `dream env`.

A saved workspace recreates a setup; tmux keeps the current work alive.
Those are different kinds of persistence. Saving an environment does not
snapshot running processes or copy your project files.

[Build your first environment](docs/build-an-environment.md) ·
[Save a workspace](docs/workspaces.md) ·
[Version your environment](docs/environment.md)

## Install

```sh
curl -fsSL https://github.com/probablyrobot/dreamer/releases/latest/download/install.sh | sh
```

The installer uses no root for the standard macOS app and Linux archive
installations. It installs `Dreamer.app` on macOS or the desktop and
command-line tools under `~/.local` on Linux. Update with `dream update`.

You need:

- **macOS 15 or later on Apple Silicon**, or **Linux x86-64 or ARM64**
  with glibc 2.39 or later.
- **tmux 3.8 or later**, installed separately (`brew install tmux` on
  macOS). Check with `tmux -V`; some distribution packages are older.
  The Arch package includes tmux as a dependency.
- **For the Linux desktop:** Wayland or X11 and a working Vulkan driver.
  The headless server and CLI need no display or GPU.

Web panes are available on macOS Apple Silicon and Linux x86-64 with
Dreamer Web, the Chromium component. Linux ARM64 has no web panes yet.

[Installation options and troubleshooting](docs/install.md) ·
[Release packages](https://github.com/probablyrobot/dreamer/releases)

## Your first session

```sh
open -a Dreamer             # macOS; on Linux run: dreamer
```

Open your harness in a pane: run "Open harness beside this pane" from the
command palette (Cmd-Shift-P, Linux: Ctrl-Shift-P), or `dream agents open`
in a shell. For the default pi harness, first run `dream agents update`,
then follow its login in that pane. To use a harness you already have, follow the
[harness setup](docs/agents.md#use-claude-code-codex-or-opencode).

With Dreamer's tools connected, try:

> Show me what is running here. Build a small pane app that helps me
> follow this work, and open it beside my terminal.

Or start an app directly:

```sh
dream app new panes
dream app check panes
dream app preview panes --text
dream app install panes
dream app launch local.panes
```

The [getting-started guide](docs/getting-started.md) walks through the
harness, permissions, first app, and saving your setup. Find commands in
the palette with Cmd-Shift-P (Linux: Ctrl-Shift-P).

## Learn more

[The documentation](docs/README.md) has guides for people using Dreamer,
building apps, and developing Dreamer itself.

| You want to… | Start here |
| --- | --- |
| Understand the environment and its boundaries | [How Dreamer works](docs/overview.md) |
| Put together a place for a project | [Build an environment](docs/build-an-environment.md) |
| Change fonts, themes, and behavior | [Settings](docs/settings.md) |
| Learn the window and keyboard | [The desktop](docs/desktop.md) |
| Control what an agent or app may do | [Grants](docs/grants.md) |
| Turn output into useful data | [Collectors](docs/collectors.md) |
| Write an app or extension | [Apps](docs/apps.md), [extensions](docs/extensions.md) |

Dreamer is under active development. See the [changelog](CHANGELOG.md)
for release history, [terminal compatibility](docs/terminal-compatibility.md)
for the supported terminal features, and the
[web guide](docs/web-panes.md) for browser platform differences.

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
