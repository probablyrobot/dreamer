# Getting started

By the end of this guide you'll have a small native application that
lists your terminals and takes you to the one you select. You can ask
an agent to build it or work through the commands yourself. Either way,
you'll have the source when you want to change it.

[Install Dreamer and tmux](install.md) first. If you want to try the
framework without connecting a harness, go straight from opening the
desktop to [building the app](#4-build-a-tool-for-the-work).

## 1. Open your workbench

On macOS, open Dreamer from Applications or run `open -a Dreamer`. On
Linux, choose Dreamer in your launcher or run `dreamer`.

By default, Dreamer uses its own tmux server, named `dreamer`. Its window
shows a tmux session; each tab is a tmux window. Your existing default
tmux server is separate.

A few keys are enough to begin, and none of them needs tmux's prefix:

| Do this | macOS | Linux |
| --- | --- | --- |
| Open the command palette | Cmd-Shift-P | Ctrl-Shift-P |
| Split to the right | Cmd-D | Ctrl-Shift-O |
| Split downward | Cmd-Shift-D | Ctrl-Shift-E |
| Move to the pane on a side | Cmd-Alt and an arrow | Ctrl-Shift and an arrow |
| Zoom a pane, or return to the layout | Cmd-Shift-Enter | Ctrl-Shift-Enter |
| Open a tab | Cmd-T | Ctrl-Shift-T |
| Switch tabs | Cmd-Shift-] and Cmd-Shift-[ | Ctrl-Shift-PageDown and Ctrl-Shift-PageUp |

To close a pane, exit its program (`exit`, or Ctrl-D in a shell): the
pane goes with it. A program that will not exit is ended with "Kill pane
(ends its program)…" in the palette.

Drag a divider to resize panes. Your shell and editor work here as
ordinary terminal programs.

If you know tmux, its prefix works as it does there (Ctrl-B, unless you
changed it). If you do not, press the prefix and wait half a second: the
`prefix` label at the bottom of the pane lists what the next key can do
([input.md](input.md#the-hint-after-the-prefix)).

## 2. Connect your harness

The quickest start is pi, which Dreamer can install:

```sh
dream agents update
```

Open the command palette and run "Open harness beside this pane" (or run
`dream agents open` in a shell), then follow the login in the new pane.
The pane runs pi's own terminal interface. Dreamer's pi profile already
includes its tools and app-building skills.

For a harness you already use, choose it in
`~/.config/dreamer/dreamer.yaml`:

```yaml
agents:
  default: claude      # or codex, or opencode
```

Install and log into that harness yourself. Register Dreamer's MCP server
using the command for your harness in [MCP setup](mcp.md#connect-claude-code-codex-or-opencode),
then install the guides it can use:

```sh
dream skills install
```

A harness in a pane needs that MCP connection to use Dreamer's tools.
Changing the setting affects the next harness you open; one that is
running stays as it is. [Agents](agents.md) explains switching and custom harnesses.

## 3. Give it a task you can see

In your original shell, check the connection with `dream agents check`.
Look at the entry for your harness. An installed program, a working
login, and access to the tools are [three separate checks](agents.md#check-that-a-harness-can-use-dreamer).

Start something familiar in that shell, such as a build or a test run.
If you don't have a project handy, print two lines you can recognize.

```sh
printf 'build 17 passed\nbuild 18 failed in checkout\n'
```

Ask your connected agent a question with a verifiable answer.

> Which build failed? Tell me the pane number and quote the line
> you're using. Leave my terminals as they are.

Dreamer's tools let it read the running work directly. You can still type
in the terminals yourself. By default, acting in a pane you own requires
approval at the `elsewhere` level. Approve or deny in the tab strip, or
inspect pending requests with `dream approvals`.

The three levels are `observe`, `own`, and `elsewhere`: observe the work,
act in panes the agent created, or also request actions in your panes.
These control access through Dreamer's API. A harness's own shell and
file tools have its own permissions; a Dreamer grant does not sandbox
the harness. [Grants](grants.md) explains the boundary.

## 4. Build a tool for the work

Once you have several panes, finding the right one is a problem of its
own. Give your agent a small design brief.

> Build a native app that lists my panes and their current commands.
> Let me jump to the selected pane with Enter. Show me a text preview
> and explain the permissions. Then test it and open it beside our chat.

The app needs to see the layout and select panes. The default table
template asks for `tmux.topology` and `actions.submit` with `all_panes`.
That gives it power to act across panes. Read the code and grant before
installing it. At the `observe` level the agent can check, preview as
text, and test an app. [Installing and launching](mcp.md#app-tools)
need more access.

To build the template yourself, use a directory where `panes` doesn't
already exist. If your agent already built it, use its source directory
and skip the creation step.

```sh
dream app new panes
dream app check panes
dream app preview panes --text
dream app test panes
dream app install panes
dream app launch local.panes
```

The preview uses sample data. The installed copy opens in a new tab
and shows live panes. Pick your original shell and press Enter. You
should be back where you printed the build results.

The source stays in `./panes`. Change a column in `panes/app.ts`,
check the preview, and run `dream app install panes --dev`. Launch it again
to see the change. [Apps](apps.md) explains how to give one application
several views or a window of its own.

## 5. Keep what you like

To return to the same running programs, simply close the desktop window
and reopen it. For a layout you can recreate, preview the recipes for
your sessions, then save them without the foreground commands.

```sh
dream workspace save --no-commands --print
dream workspace save --no-commands
```

To version your setup, initialize an environment once, then save changes:

```sh
dream env init --name my-environment
dream env save -m "First working environment"
```

These saves stay local. [Workspaces](workspaces.md) describes what can be
recreated, and [The environment](environment.md) explains sharing and
restoring settings and packages. Project files and running process state
are separate from these saves.

Closing the desktop window leaves tmux's programs running. Closing a
pane ends the work in that pane. To return through a plain terminal:

```sh
tmux -L dreamer attach
```

## Make it yours

Open Settings from the palette. The file is
`~/.config/dreamer/dreamer.yaml`, and changes apply as you save:

```yaml
font:
  size: 14
terminal:
  theme: nord
```

[Build a training workbench](build-an-environment.md) to see one shell feed
three live views. [Remote hosts](remote.md) takes the same pattern to
another machine over SSH. When something looks wrong, `dream doctor`
checks your setup and `dream status` reports the daemon's state.
