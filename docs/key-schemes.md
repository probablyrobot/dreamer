# Key schemes

`dream keys` switches Dreamer's tmux server to a well-known set of key
bindings with one command, and back to your own with one command, in the
sessions that are running.

```sh
dream keys list           # the schemes, which is in use, which are downloaded and at what commit
dream keys use zellij     # switch to a scheme now, in every running session
dream keys own            # back to your own keys, options and hooks, now
dream keys update         # fetch the newest version of the downloaded schemes
dream keys status         # what is in use, and what the daemon last did about it
```

## The schemes

| Name | What it is | Where it comes from |
| --- | --- | --- |
| `oh-my-tmux` | [Oh my tmux](https://github.com/gpakosz/.tmux): a complete tmux configuration with its own bindings and status line | Fetched from `github.com/gpakosz/.tmux` (MIT or WTFPL v2 license) |
| `sensible` | [tmux-sensible](https://github.com/tmux-plugins/tmux-sensible): a small set of options and a few keys | Fetched from `github.com/tmux-plugins/tmux-sensible` (MIT license) |
| `pain-control` | [tmux-pain-control](https://github.com/tmux-plugins/tmux-pain-control): `\|` and `-` split, `h` `j` `k` `l` move between panes, `H` `J` `K` `L` resize | Fetched from `github.com/tmux-plugins/tmux-pain-control` (MIT license) |
| `zellij` | Keys in [Zellij](https://zellij.dev)'s manner: a key enters a mode for panes, tabs, resizing, moving, scrolling or the session, and the mode's keys show | Written for Dreamer as a tmux configuration and shipped with it. Zellij is another program; nothing of it is used |

The first three are other people's projects. Dreamer ships none of their
files: each is fetched to this machine when you first use it, under its
own license, and run as its authors wrote it.

## Only Dreamer's own tmux server

A scheme is applied to Dreamer's own tmux server, `tmux -L dreamer`
([settings](settings.md#tmux-server)), and to nothing else. Your default
tmux server, `~/.tmux.conf` and `~/.config/tmux` are never written or
changed.

When Dreamer is set to drive another server (`tmux.server: default`, a
name, or `tmux.server_path`), `dream keys use` refuses before it fetches
or writes anything, and says why. A daemon started on another server with
`-L` refuses the same way and leaves that server as it is.

`tmux.conf` in Dreamer's configuration directory is not rewritten
either. The daemon applies the scheme after that file: when it starts the
server, and when you choose a scheme. Saving `tmux.conf` while a scheme is
in use reads the file into the server and applies the scheme over it
again.

A scheme's options replace the ones Dreamer's `tmux.conf` sets while it
is in use. Oh my tmux, for one, sets `escape-time 10` and
`default-terminal screen-256color`.

## Going back

Going back to your own keys is always possible. Before the first scheme
is applied, the daemon records what the server has:

- every key table (`list-keys`), with each binding's note and whether it
  repeats;
- the server options, the global session options and the global window
  options, user options (`@name`) among them, and each session's own
  options;
- the hooks, global and each session's;
- the names of the variables in the server's global environment.

`dream keys own` puts exactly that back in the running server: bindings,
options, hooks and environment variables the scheme added are removed,
and ones it changed or removed are set as they were. Every session has
your own keys again without a restart. The daemon then compares the
server with the record; `dream keys own` says "exactly as recorded", or
lists what differs and exits 1.

The record is made once and kept in the state directory until you are on
your own keys again. Going from one scheme to another puts it back first
and keeps it: a scheme's keys are never recorded as yours. While you are
on your own keys there is no record, and the next `dream keys use` makes
a new one, with whatever you changed in between. So `dream keys own`
works:

- **after the daemon was stopped and started**, or Dreamer updated: the
  record is a file;
- **when the scheme's downloaded files have been deleted**: putting the
  record back needs none of them. (A daemon that finds the files of the
  scheme in use gone when it starts goes back to your own keys itself,
  and says why in `dream keys status`.)
- **after a `use` that failed half way**: a scheme whose configuration
  fails is undone at once and the server is as it was before the
  command: on your own keys, or on the scheme that was in use, applied
  again over the same record. The choice stays what it was, and the
  command says so and exits 1. A daemon that was
  stopped in the middle of applying a scheme puts the record back and
  applies the scheme again when it starts;
- **after the tmux server was started again while a scheme was in use**:
  the new server read `tmux.conf`, was recorded, and got the scheme;
  going back gives what it started with. (What the old server had that
  no file has went with that server, as it does without key schemes.)
- **when the record is missing or cannot be read**: the server itself is
  marked with the scheme applied to it, so Dreamer still knows one is
  there. It then sets the server's key tables, global options and hooks
  to tmux's defaults (taken from a tmux started for a moment with no
  configuration, on a socket of Dreamer's own), reads `tmux.conf` again,
  and says that it did. That is what a server Dreamer starts has. What
  you had changed on the server by hand, outside `tmux.conf`, is not
  back. Each session keeps its own options, except `key-table`; of the
  environment, the variables Oh my tmux is known to set are removed.

What is not put back:

- Options set on one window or one pane, and a session's environment,
  are not recorded. None of the four schemes sets any when it is
  applied. (In the `zellij` scheme, `s` in tab mode turns
  `synchronize-panes` on or off for the window, as you would by hand.)
- The record has the names of the environment's variables, not their
  values: an environment holds secrets, and the record is a file. The
  value of a variable that changed while the scheme was being applied is
  kept and put back. A variable that existed before and is changed later,
  by a command the scheme left running, keeps the changed value.
- What you change by hand on the server while a scheme is in use (a
  binding, an option) is undone with it. Edits to `tmux.conf` are yours:
  saved while a scheme is in use, the file is read into the server and
  the scheme applied over it again, and `dream keys own` puts the record
  back and then reads the file.

The choice is remembered. A server started later comes up with the scheme
in use, applied after `tmux.conf`; a daemon started later leaves a scheme
that is applied as it is. A choice made while Dreamer is not running is
kept, and the server gets it when Dreamer starts.

Oh my tmux leaves shell loops running in the server for its status line.
Going back stops them: the commands tmux runs for the scheme (not what
runs in your panes) whose command line names the scheme's folder.

## Fetching

A fetched scheme is executable configuration from someone else. So:

- It is fetched only when you ask: `dream keys use NAME` the first time,
  and `dream keys update [NAME]`. Nothing updates by itself, and
  `dream keys list` and `status` fetch nothing.
- Your `git` fetches it over HTTPS from the project's repository on
  GitHub, at its newest version tag (`v3.0.0`), or at the head of the
  default branch where the project has no tags (Oh my tmux). The commit
  is recorded, and `dream keys list` shows it.
- The first `dream keys use NAME` says what it is about to run and from
  where before it fetches.
- `dream keys update` fetches the newest version of every downloaded
  scheme, or of the one named. If that scheme is in use and its commit
  changed, the server gets the new version at once.

The schemes are kept in Dreamer's data directory
(`~/.local/share/dreamer/keys/`, or `$DREAMER_DATA_DIR/keys/`), one
folder each: the fetched files in `repo`, and `source.json` with the
address, the tag and the commit. Deleting a folder removes the download.
`DREAMER_KEYS_URL` names another place that serves the same paths in
place of `https://github.com`; only `https://` and `file://` addresses
are taken.

## What each scheme runs

No key a scheme binds on Dreamer's server reads or writes your own tmux
files (`~/.tmux.conf`, `~/.tmux`, `~/.config/tmux`) or reaches another
tmux server.

- **`oh-my-tmux`** needs `perl`, `sed` and `awk`. Dreamer applies it as
  its README says for a place other than the home folder: `TMUX_CONF` and
  `TMUX_CONF_LOCAL` in the tmux server's environment name its
  `.tmux.conf`, in the fetched copy, and your copy of its
  `.tmux.conf.local`, which is `keys/oh-my-tmux/tmux.conf.local` in
  Dreamer's data directory. Customize that copy, as its README says; an
  update keeps it. Its prefix `e` (edit the `.local` file) and prefix
  `r` (read the configuration again) go by those two variables, so they
  open and read the files in Dreamer's data directory, not ones in your
  home folder. `TMUX_PLUGIN_MANAGER_PATH`
  is `keys/oh-my-tmux/plugins` in the data directory, where it puts tpm
  and plugins if you add any to the `.local` file (it then fetches them
  itself).
- **`sensible`** and **`pain-control`** need `bash`. Each is a tpm
  plugin: a script that calls `tmux`. The daemon runs the script with
  `TMUX` naming Dreamer's server, as tmux does for a plugin, so the
  `tmux` it calls reaches that server only. tmux-sensible binds prefix
  `R` to read `~/.tmux.conf`, which is your own tmux configuration and
  not this server's. Dreamer binds that key again after the script: on
  Dreamer's server prefix `R` reads Dreamer's `tmux.conf` and then
  tmux-sensible over it (`keys/sensible/reload.tmux` in the data
  directory). That is the one change Dreamer makes to what a fetched
  scheme binds.
- **`zellij`** is `keys/zellij/zellij.conf` in the data directory,
  written from this Dreamer each time it is applied. It keeps your
  prefix and every key behind it, and adds:

| Key | Mode | In the mode |
| --- | --- | --- |
| Ctrl-p | Panes | `h` `j` `k` `l` or the arrows move the focus, `p` the next pane, `n` a new pane, `d` one below, `r` one to the right, `x` close, `f` full screen, `c` rename |
| Ctrl-t | Tabs (tmux windows) | `h` `l` or the arrows previous and next, `n` new, `x` close, `r` rename, `s` type in every pane at once, `b` the pane into a tab of its own, Tab the last tab, `1` to `9` the window with that number |
| Ctrl-n | Resize | `h` `j` `k` `l` or the arrows by 2 cells, `H` `J` `K` `L` by 10 |
| Ctrl-h | Move | `h` `j` `k` `l` or the arrows swap the pane with its neighbour, `n` or Tab with the next, `p` with the previous |
| Ctrl-s | Scroll | tmux's copy mode, with its own keys |
| Ctrl-o | Session | `d` detach, `w` choose a session |
| Ctrl-g | Locked | Every key goes to the program until Ctrl-g again (your prefix still works) |
| Ctrl-q | | End the session, after asking |

  A moving key acts and stays in its mode; a key that makes or closes
  something acts and leaves it; Escape, Enter, or a key the mode does
  not bind leaves it. Without a mode: Alt-n makes a pane, Alt with `h`
  `j` `k` `l` or the arrows moves the focus (to the next tab at the
  edge), Alt-`+` and Alt-`-` resize, Alt-`[` and Alt-`]` change the
  layout, Alt-`i` and Alt-`o` move the tab. A second status line shows
  the keys of the mode you are in. Zellij's floating panes, pane frames
  and plugins have no counterpart in tmux and are not bound.

## In a Dreamer window, and in a plain tmux client

Dreamer's desktop sends keys to panes as bytes and follows the tmux
server's key tables itself ([input](input.md#tmuxs-prefix-and-copy-mode)):
the prefix and the key after it, keys bound without a prefix, repeating
keys, and modes entered by a key. So a scheme's keys work in a Dreamer
window as they do in a tmux client:

| | In a Dreamer window | In `tmux -L dreamer attach` |
| --- | --- | --- |
| A key after the prefix (`oh-my-tmux`: prefix `-`, `_`, `h`, Tab, `m`; `sensible`: prefix Ctrl-p, Ctrl-n; `pain-control`: prefix `\|`, `-`, `h` `j` `k` `l`) | Works | Works |
| A changed prefix (`oh-my-tmux` adds Ctrl-a as a second one) | Works; the desktop reads the prefix again when its window becomes active, after each key that went to tmux, and while you type | Works |
| A repeating key (`bind -r`: `pain-control` prefix `H` `J` `K` `L`, `<`, `>`; `oh-my-tmux` prefix `H` `J` `K` `L`, `h` `j` `k` `l`, Ctrl-h, Ctrl-l; under every scheme tmux's own, prefix and an arrow among them) | Repeats: after the prefix and the key, the repeating keys alone act again for tmux's `repeat-time` (500 ms; `oh-my-tmux` sets 600) | Repeats |
| A key bound without a prefix (`bind -n`: every key that enters a mode in `zellij`, and its Alt keys; `oh-my-tmux` Ctrl-l) | Runs its binding; the program is not sent the key | Works |
| A mode entered by a key (the key tables of `zellij`; the other three have none) | Holds until a key leaves it; its name (`zellij-pane`, `zellij-tab`, ...) shows in the pane that has the keys | Works |
| tmux's status line (the theme of `oh-my-tmux`, the mode's keys of `zellij`) | Not drawn | Drawn |

What differs in a Dreamer window, scheme by scheme:

- **`zellij`:** every mode and every Alt key works. The second status
  line with the keys of the mode is not drawn; the pane shows the
  mode's name. Ctrl-s opens Dreamer's copy mode in place of tmux's.
  Ctrl-q, `c` in pane mode and `r` in tab mode ask their question in the
  pane. In session mode, `d` detaches nothing (Dreamer's window is not a
  tmux client to detach) and `w` opens a chooser tmux would draw, which
  is closed again with a notice. Locked (Ctrl-g) gives every key but
  Ctrl-g and your prefix to the program, as in tmux.
- **`oh-my-tmux`:** Ctrl-l is its one key without a prefix. Its
  binding sends Ctrl-l on to the program, waits 0.2 seconds, and clears
  tmux's history of the pane; keys typed in that time wait for it and
  then arrive in order. Dreamer keeps its own scrollback, which tmux's
  `clear-history` does not clear. Prefix Enter opens Dreamer's copy
  mode. A key of its that opens a tmux menu or a mode tmux draws says
  so in a notice, as any such key does.
- **`sensible`** binds keys after the prefix only, none of them
  repeating; all work.
- **`pain-control`** binds keys after the prefix only. Prefix `<` and
  `>` move the window left and right and repeat; they replace tmux's
  own bindings of those keys, which open menus Dreamer does not draw.
- **In a web pane** the page has the keys: the prefix and one key
  after it work there, a key bound without a prefix is the page's, a
  repeating key acts once, and a mode is not entered from a page.
  [Where the prefix is not taken](input.md#where-the-prefix-is-not-taken)
  lists the rest.

Prefix `[`, `]` and `=` stay Dreamer's own in a Dreamer window whatever
the scheme binds there. `tmux.key_tables: false`
([settings](settings.md#tmux-server)) keeps a Dreamer window to the
prefix and one key after it; a scheme's other keys then work only in a
plain tmux client attached to Dreamer's server.

## Files

| Where | What |
| --- | --- |
| `keys/choice.json` in the state directory (`~/.local/state/dreamer`) | The choice `dream keys` wrote |
| `keys/outcome.json` | What the daemon did about it; `dream keys status` prints it |
| `keys/record.json` | The record of your own keys, options and hooks, from before the first scheme until you are on your own keys again; readable by you only |
| `keys/NAME/` in the data directory | A scheme: the fetched files, and where they came from |

The daemon looks at the choice when the file changes, when it attaches
to the server or has started it, and when `tmux.conf` is saved. Its log
(`dreamerd.log` in the state directory) has a line for each change,
starting `key schemes:`.
