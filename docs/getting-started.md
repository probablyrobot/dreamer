# Getting started

Ten minutes with Dreamer: open it, split a pane, look at it from the
command line, bring in an agent, and run a first app. Keys are written
macOS first, then Linux.

If you have not installed it yet, start with
[Installing Dreamer](install.md). You need tmux.

## 1. Open it

```sh
open -a Dreamer     # macOS
dreamer             # Linux
```

You get one window with one shell. Behind it is a tmux session on
Dreamer's own tmux server, so nothing here touches a tmux you already
use.

## 2. Split, tab, and close

| Do this | With |
| --- | --- |
| Split the pane to the right | Cmd-D, or Ctrl-Shift-O |
| Split it downward | Cmd-Shift-D, or Ctrl-Shift-E |
| Open a tab (a tmux window) | Cmd-T, or Ctrl-Shift-T |
| Show one pane alone, and back | Cmd-Shift-Enter, or Ctrl-Shift-Enter |
| Find any command | Cmd-Shift-P, or Ctrl-Shift-P (the palette) |

Drag the gap between two panes to resize them. Start something
long-running in one, such as `top`, then close the window with Cmd-W
(Ctrl-Shift-W) and open Dreamer again: it is still running. The window
is only a view; tmux owns the programs.

## 3. Look from the command line

`dream` does what the window does, from any shell:

```sh
dream ls                              # sessions, windows, and panes
dream read %0 --history 50            # the text of pane %0
dream act split %0 -h -- htop         # a new pane beside %0, running htop
dream act send %0 'echo hello' --enter
```

Panes are named as tmux names them: `%0`, `%1`, and so on. `dream ls`
shows which is which.

## 4. Make it yours

Press Cmd-, (or choose "Settings…" in the palette) to open
`dreamer.yaml`. Changes apply as you save:

```yaml
font:
  size: 14
terminal:
  theme: nord
```

"Theme…" in the palette previews every theme as you move through the
list. [Settings](settings.md) lists every key.

## 5. Bring in an agent

Dreamer runs the agent you already use, with that agent's own login. The
quickest start is pi, which Dreamer installs for you:

```sh
dream agents update      # download pi
```

Then press Cmd-J (Ctrl-Shift-J). A pane slides up at the bottom of the
window: the drawer. The first time, it walks you through pi's login. Ask
it something about your other panes, for example "what is running in the
pane on the right?".

An agent works at a level you choose: `observe` (it may only look),
`own` (it may also act in panes it created), or `elsewhere` (it may also
act in your panes, and Dreamer asks you first). pi in the drawer runs at
`elsewhere`.

Prefer Claude Code, Codex, or opencode? Give it Dreamer's tools once:

```sh
claude mcp add dreamer -- dream mcp --level elsewhere
dream skills install
```

and set `agents.default` in `dreamer.yaml`
([Agents](agents.md#use-claude-code-codex-or-opencode)).

When an agent asks to act in one of your panes, the window's tab strip
shows the question with Allow and Deny. From a shell, `dream approvals`
lists what is waiting, and `dream approvals allow ID` lets one through. For an
agent that may only look, use `--level observe`.

## 6. Run a first app

An app draws an interface in a pane instead of a terminal. This makes
one from a template, checks it, and opens it in a new tab:

```sh
dream app new panes
dream app check panes
dream app install panes
dream app launch local.panes
```

It lists your panes, and Enter selects one. The files are in `./panes`:
a short manifest, one TypeScript file, and sample data for previews.
Change the TypeScript, run `dream app install panes --dev`, and launch
it again. (`--dev` is for work in progress: a plain install refuses
changed files under an unchanged version.)
[Apps](apps.md) goes on from here, up to apps that fill a window or sit
in every window.

## Where next

- [How Dreamer works](overview.md): the parts and the vocabulary.
- [The desktop app](desktop.md): every key, the sidebar, find, web panes.
- [Workspaces](workspaces.md): describe a session in a file and bring it
  up with one command.
- [Pinned panes](settings.md#pinned-panes): a usage meter or a notes pane
  in every window.
- [Remote hosts](remote.md): the same on another machine, over SSH.

When something looks wrong, `dream doctor` checks the setup and
`dream status` shows what the daemon is doing.
