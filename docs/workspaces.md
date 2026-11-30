# Workspaces

A workspace file describes a tmux session declaratively: its windows, how
each window is split, and what runs in every pane. `dream workspace up`
creates the session; any tmux client can attach to it.

## Where files live

Dreamer's configuration directory is `~/.config/dreamer` on both macOS and
Linux (`$XDG_CONFIG_HOME/dreamer` when that is set, or `$DREAMER_CONFIG_DIR`
to override). Workspaces are YAML files in its `workspaces/` folder:

```text
~/.config/dreamer/
  workspaces/
    dreamer-dev.yaml
    ops.yaml
```

```sh
dream config-dir                  # print the directory
dream workspace list              # every workspace and whether it is valid
dream workspace check dreamer-dev # validate and show what would be created
dream workspace up dreamer-dev    # create the session
dream workspace up ./other.yaml   # a file anywhere
dream workspace up ops -L work    # on the tmux server named "work"
```

`up` refuses to touch an existing session with the same name.

## Example

```yaml
version: 1
name: dreamer-dev            # session name; default: the file name
root: ~/src/dreamer          # absolute, ~/..., or relative to this file
env:
  RUST_LOG: info             # for every pane

windows:
  - name: code
    focus: true              # selected after creation
    layout:
      split: horizontal      # children left to right
      panes:
        - size: 60%
          title: editor
          run: nvim .        # typed into a shell, which stays afterwards
          focus: true
        - split: vertical    # children top to bottom
          panes:
            - title: check
              exec: [cargo, watch, -x, check]   # the pane's process, no shell
            - title: shell                      # just a shell

  - name: tests
    root: crates/tmux-backend                   # relative to the workspace root
    panes:                                      # a flat list…
      - title: unit
        shell: cargo test --lib                 # sh -c; the pane closes when it ends…
        keep: true                              # …unless kept
      - title: integration
        run: cargo test --test bootstrap
    arrange: even-horizontal                    # …arranged by a tmux preset
```

A complete example is in `crates/workspace-config/examples/dreamer-dev.yaml`.

## Reference

### Workspace

| Key | Meaning |
| --- | --- |
| `version` | Required. Must be `1`. |
| `name` | Session name. Defaults to the file name. No `:` or `.`. |
| `root` | Default working directory for every pane. |
| `env` | Environment variables for every pane. |
| `windows` | One or more windows, in order. |

### Window

| Key | Meaning |
| --- | --- |
| `name` | Window name, taken literally (`#` is not a format). |
| `root` | Working directory for this window, relative to the workspace root. |
| `env` | Added to the workspace environment. |
| `focus` | Select this window after creation (at most one). |
| `layout` | A split tree (see below). |
| `panes` | A flat list of panes, stacked and then arranged by `arrange`. |
| `arrange` | `tiled`, `even-horizontal`, `even-vertical`, `main-horizontal`, or `main-vertical`. Only with `panes`. |
| `app` | An installed [window app](termapp.md#window-apps), by its installed name: the window is the app's, laid out by its own layout (yours in `windows/`, else the package's). Only `name` (which renames the window) and `focus` go with it. |

Use either `layout` or `panes`. With neither, the window has one shell.

### Split

| Key | Meaning |
| --- | --- |
| `split` | `horizontal` (side by side) or `vertical` (stacked). |
| `panes` | Two or more children: panes or further splits. |
| `size` | This split's share of its parent. |

### Pane

| Key | Meaning |
| --- | --- |
| `exec` | Run this program as the pane's process: a list of arguments, no shell involved. |
| `shell` | Run this command with `/bin/sh -c`. |
| `run` | Start your shell and type this command into it. The shell stays when the command ends. One line. |
| `cwd` | Working directory, relative to the window root. |
| `env` | Added to the window environment. |
| `title` | Pane title, shown in pane headers. |
| `focus` | Select this pane in its window (at most one per window). |
| `keep` | Keep the pane open after its process exits, to read its output. |
| `size` | The pane's share of its split. |
| `app` | An installed pane app, by its installed name, run in this pane with the grant it declares. Not with `exec`, `shell`, `run`, or `keep`. |

Use at most one of `exec`, `shell`, and `run`; with none, the pane is your
default shell.

### Apps

A workspace can open apps: `app: NAME` on a pane runs a pane app there, and
on a window opens a window app in its place.

```yaml
version: 1
name: training
windows:
  - name: shell
    layout:
      split: horizontal
      panes:
        - run: ""
        - app: gpu-usage        # a pane app, beside the shell
          size: 30%
  - app: fine-tune            # a window app: its own layout
    name: tune
```

- **Checked first.** `dream workspace check` and `up` check that each app
  is installed, as a pane app on a pane and as a window app on a window;
  one that is not stops `up` with the file and line before anything is
  created. `check` prints the grant each app gets.
- **Exactly that grant.** `up` launches each app with the grant its
  package declares, as `dream app launch` does: a pane app in its own pane
  (its place in the layout kept), a window app's window where the file
  puts it, in file order.
- **The daemon launches them**, on the tmux server it drives: `up` reaches
  it (starting it if needed) before it creates the session. With `-L`,
  the daemon must drive that server.

### Sizes

`size: 30%` is a share of the parent split; `size: 12` is a number of cells
(columns in a horizontal split, rows in a vertical one). Children without a
size share what is left equally. Percentages may not add up to 100% or more
when some children have no size, and must add up to 100% when all do.

## Errors

Every problem is reported with the file, and for syntax and unknown keys the
line and column:

```text
~/.config/dreamer/workspaces/broken.yaml:3:5: windows[0]: unknown field `lyout`,
expected one of `name`, `root`, `env`, `focus`, `layout`, `panes`, `arrange`, `app`
```

Unknown keys are always errors, so a typo never silently does nothing.

## Safety

Names, paths, commands, and environment values are passed to tmux as encoded
arguments, never assembled into a command string. Quotes, `;`, `$`, `~`,
`#`, and leading `-` in any value reach tmux literally.
