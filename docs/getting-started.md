# Getting started

Start with a terminal and your harness, then add a tool of your own.
This tour ends with a setup you can keep. Install Dreamer and tmux first;
[Installing Dreamer](install.md) covers the requirements.

## 1. Open your environment

```sh
open -a Dreamer     # macOS
# On Linux:
dreamer
```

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

In another pane, start some work from your project: tests, a build, a
server, or a log viewer. Then ask your connected harness:

> Read the output in my other panes and tell me what needs attention.
> Ask before changing anything there.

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

Ask the harness for a specific interface:

> Make a pane app that lists my panes and lets me select one. Check it,
> preview it, and open it beside this terminal.

You can do the same from a shell. Run these in a directory where you want
to keep the app's source:

```sh
dream app new panes
dream app check panes
dream app preview panes --text
dream app install panes
dream app launch local.panes
```

The template creates `./panes`, including a manifest, TypeScript source,
and sample data. The installed app opens in a new tab. It lists your
panes; Enter selects one. Dreamer draws its native components, while a
plain tmux client sees a TUI.

Edit `panes/app.ts`, then run `dream app install panes --dev` and launch
it again to try the change. Use [Apps](apps.md) for web interfaces,
process apps, multiple views, and windows that combine apps with terminals.

## 5. Keep what you like

To keep the layout and locations without recording the commands running
in your panes:

```sh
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

[Build an environment](build-an-environment.md) connects these pieces into
a project workbench. [Remote hosts](remote.md) takes the same pattern to
another machine over SSH. When something looks wrong, `dream doctor`
checks your setup and `dream status` reports the daemon's state.
