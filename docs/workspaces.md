# Workspaces

A **workspace** is a recipe for opening a project. One tab might put the
development server beside a web preview. Another might open a complete
native application with its own views and terminals. A third can be a
quiet shell for you and your agent.

Write the recipe in YAML, [save a layout you've arranged](#saving-what-is-running),
or ask your agent to put one together. A workspace describes one tmux
session on one host. `dream workspace check` previews the plan there.
`dream workspace up` creates the session.

If you just closed the desktop, your programs may still be running.
Reopen the session to return to them. A recipe starts fresh processes
when you need to recreate a setup. A plain tmux client can use terminals
and the text views of native apps. Web pages need the desktop.

To carry the recipe with your settings and app packages, save your
[environment](environment.md).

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
dream workspace check dreamer-dev # validate, show what would be created and what is missing here
dream workspace up dreamer-dev    # create the session
dream workspace up ./other.yaml   # a file anywhere
dream workspace up ops -L work    # on the tmux server named "work"
dream workspace save              # write the running sessions as workspaces
dream workspace restore           # bring the saved ones up again
```

`up` refuses to touch an existing session with the same name.

## Saving what is running

`dream workspace save` writes every running session as a workspace file,
so the whole setup can be brought back after a restart, or on another
machine:

```sh
dream workspace save              # every session, one file each
dream workspace save quark ops    # only these sessions
dream workspace save --print      # show the files instead of writing them
dream workspace restore           # bring up every saved session that is not running
dream workspace restore quark     # only this one
```

A saved file is an ordinary workspace file, named after its session, in
`workspaces/`; `dream workspace up` and `check` read it like any other,
and [`dream env save`](environment.md) versions it with the rest of the
configuration. It holds, for each window, how it is split and each
split's share, and for each pane:

- **its folder** (`cwd`), and its title when a program or you set one;
- **the program in its foreground** as `run:`, so `nvim src/main.rs` or
  `npm run dev` is typed into the pane's shell again. A pane that was
  started as a program (not a shell) is saved with that command as
  `shell:`. `--no-commands` saves places only;
- **the app** in it (`app:`), and a window app as its window, when the
  daemon runs; **the page** of a web pane (`web:`).

What is not saved: the text on screen and the scrollback, a shell's own
state (variables, history, jobs in the background), and arguments that
`ps` does not show as typed (quoting is lost, and of a pipeline only its
first program is seen). Pinned panes and view panes are
Dreamer's and come back by themselves. A web pane is saved with its
address (`web:`), not with where the page was scrolled to or what was
typed into it. A window tmux names after its program keeps no name.

A command line is saved as it was typed, with any password or token
given as an argument: look at the file before you share it or
`dream env publish` it, or save with `--no-commands`.

Saving again replaces the files `save` wrote, and never one you wrote
(`--force` does); a saved file says so in its first lines, and removing
them makes it yours. `restore` leaves a session that is running as it is,
and with no names brings up only the files `save` wrote.

## Before you bring one up on another machine

A workspace file names things of the machine it was written on: folders,
programs, apps, and pages. `dream workspace check` shows the plan and then
what the file needs that this machine does not have. It runs nothing and
creates nothing.

```text
$ dream workspace check bench
session bench  (root /home/you/src/proj)
  window code
    pane tool           exec ["./tool.sh", "serve"]
    pane count          run "ls | wc -l"
    pane jobs           app local.jobs-monitor (cannot be opened here)
    pane docs           web page localhost:3000
checked on this machine (laptop); nothing was run or created
  missing directories (tmux starts a pane whose directory is missing in your home directory):
    /home/you/src/proj does not exist  (window code, pane tool; window code, pane count; ...)
  missing programs (not found on PATH, or not an executable file):
    ./tool.sh  (window code, pane tool, exec)
  apps that cannot be opened (`up` stops at these, before it creates anything):
    bench.yaml:12: app `local.jobs-monitor` is not installed (see `dream app list`)
  web pages that cannot be drawn on this machine now (each pane is still created):
    localhost:3000  (window code, pane docs): Dreamer Web is not installed; `dream web install` adds it
  not checked (for a shell to interpret, so what they need is not known):
    window code, pane count: run "ls | wc -l": a pipeline or a choice between commands
```

The report covers the machine `dream` runs on, and names it. A workspace
file names no host; to check one for a remote host, run `dream workspace
check` there.

- **Directories.** Each pane's folder (`root`, `cwd`) must exist. tmux
  starts a pane whose folder is missing in your home directory.
- **Programs.** The first argument of `exec`, and the first word of a
  `shell` or `run` command that is one simple command, is looked for on
  `PATH` (the `PATH` the file's `env` sets for the pane, else the one
  `dream` was started with), or as a file when it has a `/` in it. Only
  that first word is looked for: with `sudo make` it is `sudo`. A `run`
  command is typed into your shell, so a missing name may still be an
  alias or a function there; the report says so.
- **Not checked.** A command with a pipeline, `;`, `&`, a variable, a
  substitution, a redirection, a leading assignment, or a shell builtin
  such as `cd` is for a shell to interpret. Dreamer does not expand or run
  it to find out what it needs, and lists it as not checked.
- **Apps.** Each app must be installed, as described under
  [Apps](#apps). This is the one finding that makes `check` fail and stops
  `up`.
- **Web pages.** A web pane needs Dreamer Web on the machine whose desktop
  draws it. Without it `up` still creates the pane; the page shows once
  Dreamer Web is added.

`check` exits with status 1 for an invalid file or an app that cannot be
opened, and 0 otherwise, whatever else is missing. `dream workspace up`
and `restore` print the missing directories, programs, and pages on
standard error before they create the session, then create it as they
always have. Nothing is copied to make up for what is missing: put the
project, the programs, and the apps there yourself, or edit the file.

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
| `web` | A [web page](web-panes.md) shown in this pane: a URL, or an address as typed into a browser (`localhost:3000`). Not with `exec`, `shell`, `run`, `keep`, or `app`. |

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
  one that is not stops `up`, naming the file and the app, before
  anything is created. `check` prints the grant each app gets.
- **Exactly that grant.** `up` launches each app with the grant its
  package declares, as `dream app launch` does: a pane app in its own pane
  (its place in the layout kept), a window app's window where the file
  puts it, in file order.
- **Web pages too.** `web: ADDRESS` on a pane shows that page there, in
  the pane's place in the layout; the desktop draws it, and other tmux
  clients see the placeholder's text.
- **The daemon launches them**, on the tmux server it drives: `up` reaches
  it (starting it if needed) before it creates the session. With `-L`,
  the daemon must drive that server.

### Sizes

`size: 30%` is a share of the parent split; `size: 12` is a number of cells
(columns in a horizontal split, rows in a vertical one). Children without a
size share what is left equally.

A split whose children all have a percentage is filled by them: `size: 70%`
beside `size: 30%` is a 70/30 split. Their percentages total 100%; a total
that misses it by rounding, such as three children of `33%`, is accepted,
and the children keep their proportions. A total above 100% is refused, and
so is one below it when no child is left to take the rest.

A child with a cell size or without a size needs room of its own, so the
percentages beside it total less than 100%. `size: 30%`, `size: 12`, and a
child without a size give 30% of the split, 12 cells, and the rest.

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
