---
name: dreamer-config
description: "Configure the Dreamer workbench for the user: themes and color schemes, fonts, appearance, links, clipboard, agent providers and harnesses, pinned panes, window decorations and the gap between panes, the tmux server and Dreamer's own tmux.conf, web-pane settings, the memory provider, pane tier budgets (how many panes keep a live mirror), remote host profiles, and workspace layouts. Use when the user asks to change how Dreamer looks or behaves, to add a theme, or to set up a host or workspace. Edits the configuration files, checks them, and the running Dreamer applies them live."
---

# Configuring Dreamer

Dreamer is configured by plain files in one directory. Change them for the
user instead of asking them to edit by hand. Run `dream config-dir` to find
the directory (usually `~/.config/dreamer`).

| File | What it holds |
| --- | --- |
| `dreamer.yaml` | Appearance, terminal theme and cursor, font, links, clipboard, fallback terminal, agent providers, agent harnesses (`agents:`), pane tiers, pinned panes (`pinned:`), window decorations and pane gap, screen frames, the tmux server, Dreamer Web, memory, the app catalog |
| `tmux.conf` | What Dreamer's own tmux server reads. Dreamer writes it when missing and never overwrites it; saving it applies it to the running server |
| `themes/` | The user's own color schemes, one file each |
| `windows/<app id>.yaml` | The user's layout of a window app (`dream app window edit NAME`) |
| `hosts.yaml` | Remote host profiles (reached over SSH only) |
| `workspaces/*.yaml` | Workspace layouts: sessions, windows, splits, and what runs in each pane |

## The loop

Every change follows the same four steps.

1. **Look up the key.** Run `dream config schema` for readable output, or
   `dream config schema --json` for structured output. Each key comes with
   its kind and range, default, meaning, an example, and whether it applies
   live. Never guess a key: unknown keys are errors.
2. **Edit the file.** Change only what was asked, and keep the rest of the
   file and its comments as they are. If `dreamer.yaml` does not exist,
   create it with just the keys you need.
3. **Check.** Run `dream config check`. It validates every file with the
   same parsers Dreamer uses. Exit status 0 means all are valid. Otherwise
   it names the file, the key or line, and what is wrong: fix that and
   check again. It also fails, with the files valid and in force, when a
   pinned app cannot run ("pinned app(s) cannot run"): that is the app's
   problem (`dream app list`), not a file to restore. A `note:` under a
   valid file names a key that moved or is no longer used (`drawer:`
   does nothing since 0.30.0; remove it). The check also lists each
   agent harness with its program and login; after changing `agents:`,
   `dream agents check` says whether that harness has Dreamer's tools
   (the dreamer-manage skill).
4. **It applies live.** The daemon and every open window watch these
   files. A valid change takes effect within about a second, with no
   restart: theme, terminal colors, cursor, font, appearance, links,
   clipboard, and fallback. A file that does not check changes nothing,
   and Dreamer keeps the settings already in force. The window's tab
   strip says "dreamer.yaml not applied: …" until the file is fixed.
   Not live: provider settings apply to the next agent run, agent
   harness settings to the next session, `render.frames` to panes
   followed after the change, `web.color` once Dreamer restarts, and
   `tmux.server`, `tmux.server_path`, and `tmux.config` after `dream
   shutdown` and a new start. The schema says
   which for each key.

## Themes

- **Built-in themes.** Run `dream themes` to list every theme, with a
  swatch, the current one marked, and the user's own labelled `(yours)`.
  Set one with:

  ```yaml
  terminal:
    theme: catppuccin-mocha
  ```

- **Light or dark without naming a theme.** Set `appearance: light`,
  `dark`, or `system`. Without a `terminal.theme`, it picks Dreamer's own
  `dreamer-light` or `dreamer-dark`.
- **One theme for everything.** The whole window (title bar, tabs,
  sidebar, palette) is drawn from the terminal theme. There is no separate
  "UI theme" to set.
- **Adding a theme the user found.** Save the file into `themes/` under
  the name to use, then set `terminal.theme` to that name. Three formats
  are read, so files from the big collections work as downloaded:
  - alacritty-theme TOML (`.toml`);
  - Ghostty theme files (no extension, or `.conf`), for example from
    iTerm2-Color-Schemes;
  - kitty theme files (`.conf`).

  A file of the user's with a built-in's name replaces the built-in.
- **Writing a theme.** A theme needs a background, a foreground, and the
  16 ANSI colors; the cursor and selection colors are optional. Make the
  foreground readable on the background: at least 4.5:1 contrast.
- **Tuning the window around the terminals.** A theme file may also set
  chrome colors, and anything it leaves out is derived from its colors:

  ```toml
  [dreamer.chrome]
  accent = '#ff8800'
  ```

  The tokens are `background`, `surface`, `raised`, `divider`, `selected`,
  `text`, `muted`, `faint`, `accent`, `focus`, `danger`,
  `danger_surface`, `danger_text`, `warning`, `warning_surface`, and
  `warning_text`. In Ghostty format write `dreamer-chrome-accent = #ff8800`,
  in kitty format `dreamer_chrome_accent #ff8800`.

## Fonts

```yaml
font:
  family: JetBrainsMono Nerd Font Mono   # the default
  size: 14                               # 6 to 72 points
  line_height: 1.2                       # 0.8 to 3.0
  letter_spacing: 0                      # -3 to 10 pixels
```

- The family must be a monospace font installed on the system.
- Prefer a Nerd Font "Mono" variant, so that prompt and status-line icons
  stay one cell wide.
- The chrome uses the same family.

## Hosts and workspaces

- **Hosts.** Remote hosts are profiles in `hosts.yaml`, reached through
  the system's own `ssh` with the user's keys and SSH configuration. Never
  edit `~/.ssh/config` or the user's tmux configuration. If a host needs
  SSH settings, tell the user what to add there. `dream hosts` connects,
  lists, and verifies hosts, and `dream config check` validates the file.
- **Workspaces.** Workspace layouts are YAML files in `workspaces/`
  (`docs/workspaces.md` has the grammar). `dream workspace check NAME`
  validates one, and `dream workspace up NAME` opens it. The check also
  lists what the file names that this machine lacks (directories,
  programs, apps, pages that need Dreamer Web) and runs nothing: read
  that list after writing a file, and fix the file or tell the user what
  to install. Only a missing app fails it. In a split, the children's
  `size` percentages may total 100% (`70%` beside `30%`); more is
  refused.

## The environment

The configuration directory can be versioned with git as the user's
environment (`dream env`; docs/environment.md). When it is
(`dream env status` does not say "not an environment yet"):

- **Save after a change.** When you have changed a file there and
  `dream config check` passes, run `dream env save -m "what changed"`.
  `dream env status` shows what is unsaved; `dream env diff` what
  changed. Changes Dreamer makes itself (an app install, a theme kept
  from the palette) save themselves.
- **Go back** with `dream env log` and `dream env restore REV`
  (`--dry-run` first). A restore saves what is there before it changes
  anything.
- **Never push without the user asking.** `dream env publish URL`,
  `dream env push`, and `git push` in that directory send the user's
  setup to a repository. Run them only when the user asked for exactly
  that. If the publish check stops a push, show the user what it found;
  do not add `--allow` on your own.
- **Do not approve what arrived.** After `dream env pull`, `restore` or
  `clone`, scripts, extensions and apps that are new to this machine
  are held. `dream env approve` lists them; approving is the user's
  decision, so show them the list and let them run it.
- What differs per machine goes in `local/` (for extensions,
  `local/extensions.yaml`), which is never versioned. Do not put
  machine paths or host names in the versioned files.
- If the directory is not an environment, do not run `dream env init`
  unless the user asks.

## Pinned panes

`pinned:` in `dreamer.yaml` lists panes the daemon adds at a side of
every tmux window created from then on. Each entry has one of `run:`
(typed into the user's shell), `exec:` (a program, no shell), `shell:`,
`web:` (a page), or `app:` (an installed pane app), and may have `side`
(`left`, `right`, `top`, `bottom`), `size` (rows or columns, or a share
such as `30%`), and `name`. `windows.except` (window names left out) and `existing: true` (also
add it to windows already open) are optional too. `dream pin list` shows
the pins; `dream pin show [NAME]` and `dream pin hide [NAME]` show and
hide one in a window. `dream config schema` lists a pin's keys as
`pinned[].KEY`; "Pinned panes" in `docs/settings.md` has more, and
`dream config check` validates each entry.

## Other people's themes and workspaces

`dream env take URL [PATH...]` copies themes or workspaces out of another
repository into the user's configuration. `dream workspace save` writes
the current session as a workspace file, and `dream workspace restore`
brings saved ones back.

## Key schemes

A key scheme is a well-known set of tmux keys for Dreamer's own tmux
server. Do not edit `tmux.conf` to get one.

| Command | What it does |
| --- | --- |
| `dream keys list` | The schemes (`oh-my-tmux`, `sensible`, `pain-control`, `zellij`), which is in use, and the commit of each downloaded one |
| `dream keys use NAME` | Switch to the scheme now, in every running session |
| `dream keys own` | Back to the user's own keys, options and hooks, as recorded before the first scheme |
| `dream keys update [NAME]` | Fetch the newest version of the downloaded schemes |
| `dream keys status` | What is in use, and what the daemon last did |

- Only Dreamer's own tmux server (`tmux -L dreamer`) is changed. The
  user's default tmux server and `~/.tmux.conf` are never touched, and
  with `tmux.server: default` the command refuses.
- `oh-my-tmux`, `sensible` and `pain-control` are other projects'
  configuration: `use` fetches it from GitHub the first time and runs it
  on this machine. Run `dream keys use NAME` only when the user asked for
  that scheme, and `dream keys update` only when they asked for an
  update. `zellij` ships with Dreamer.
- In a Dreamer window a scheme's keys work as in a tmux client: after
  the prefix, without a prefix, repeating, and in modes (all of
  `zellij`); the mode's name shows in the pane. tmux's status line is
  not drawn, so `zellij`'s line of the mode's keys shows only in
  `tmux -L dreamer attach`. `tmux.key_tables: false` in `dreamer.yaml`
  turns the keys without a prefix, the repeating and the modes off; if
  a scheme takes a key the user's program needs, say so and offer that
  or `dream keys own`.

## Rules

- **Secrets never go in these files.** For an API provider, `key` is
  `env`, `env:NAME`, or `keychain`; tell the user how to put the key there.
- **Changes always pass the check.** Never leave a file that fails
  `dream config check`. If you cannot make it valid, restore what was
  there.
- **The user's other tools are off limits.** Do not touch the user's own
  tmux server, their `~/.tmux.conf`, or SSH configuration. `tmux.conf`
  in Dreamer's configuration directory is Dreamer's own and is meant to
  be edited.
- **Report the result.** Say what changed, and confirm the check passed.
