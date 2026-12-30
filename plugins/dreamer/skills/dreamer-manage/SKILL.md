---
name: dreamer-manage
description: "Install, update, check, and operate the Dreamer workbench for the user: install or update Dreamer, see whether its daemon is healthy and fix it when it is not, inspect sessions and panes, start long-running jobs, connect remote hosts over SSH and install the server on them, set up the web-pane component, install Dreamer's agent skills, connect Claude Code, Codex, or opencode to Dreamer's MCP server or plugin, check that an agent harness is logged in and has Dreamer's tools (and whether they reach remote hosts), and open a harness in a pane. Use when the user asks to install, update, or uninstall Dreamer, says Dreamer or dreamerd is not working, asks why an agent cannot see their panes or hosts, asks what a workspace needs on this machine, sees a tmux message over a pane, or wants a host, a job, or an agent connection set up. For settings and themes use dreamer-config; for building pane apps use dreamer-apps."
---

# Managing Dreamer

Dreamer is an agentic workbench and application framework built on tmux.
Its four programs are `dreamer`
(the desktop app), `dreamerd` (a per-user daemon that drives tmux and
starts on demand), `dream` (the command line), and `dreamer-termapp` (the
runtime for apps in panes). You manage all of it through `dream`.

tmux owns the user's sessions. Stopping, updating, or reinstalling Dreamer
never ends them. Never kill the user's tmux server, and never edit their
tmux or SSH configuration.

## Install, update, uninstall

Install the latest release (macOS 15+ on Apple Silicon, or Linux x86-64 /
ARM64 with glibc 2.39+). It checks the download's SHA-256 and installs
for the user alone, with no root:

```sh
curl -fsSL https://github.com/probablyrobot/dreamer/releases/latest/download/install.sh | sh
```

On Arch Linux and distributions built on it (x86-64), the same command
installs Dreamer's pacman package with `sudo pacman -U`, so sudo asks for
the password; `--user` or `--prefix DIR` installs for the user alone
instead. Options go after `sh -s --`:

| Option | Meaning |
| --- | --- |
| `--version V` | Release `V` instead of the latest |
| `--from FILE` | An archive the user already has |
| `--prefix DIR`, `--user`, `--app-dir DIR` | Where it goes (`--app-dir` on macOS) |
| `--enable-service` | Linux: also start `dreamerd` as a systemd user service |
| `--no-web` | Do not add Dreamer Web (below) |
| `--no-skills` | Do not write the agent skills (below) |
| `--no-rust-target` | Do not add Rust's WebAssembly target |
| `--uninstall` | Remove what the script installed |

Besides Dreamer, the script adds Dreamer Web, writes Dreamer's skills
for each agent whose directory exists, and, where `rustup` is installed,
adds Rust's `wasm32-unknown-unknown` target, which apps with pages
written in Rust need. It never installs Rust. A `.deb`, `.rpm`, or
`pacman -U` install does none of that last step: there the user runs
`rustup target add wasm32-unknown-unknown` once.

Dreamer needs tmux 3.8 or later. Only the Arch package brings it; the
script says at its end when tmux is missing or too old. Tell the user
and offer the command for their system (`brew install tmux`,
`sudo apt install tmux`, `sudo dnf install tmux`); check with `tmux -V`.

If the script says `~/.local/bin` is not on `PATH`, show the user the line
it printed. Do not edit their shell profile without asking.

Update:

```sh
dream update --check     # is there a newer release?
dream update             # install it over this one
dream update --version V # a chosen release, an older one too
```

`dream update` runs the release's install script into the place Dreamer
is installed, so it does everything an install does: it restarts the
server on the new version (tmux and its sessions keep running), keeps or
replaces Dreamer Web, and brings the agent skills up to date. A pacman
package the script installed is updated with `sudo pacman -U`. An
install from a `.deb` or `.rpm` is left alone: the user installs the
newer package the way they installed the first. After an update the
user quits and reopens Dreamer's windows to use the new app. It updates
the machine it runs on; for another host, run it there.

Uninstall (settings and tmux sessions are kept), with the same
`--prefix`, `--user`, or `--app-dir` the install had:

```sh
curl -fsSL https://github.com/probablyrobot/dreamer/releases/latest/download/install.sh | sh -s -- --uninstall
```

## Is it healthy?

Run these in order and read the output before changing anything.

| Command | What it tells you |
| --- | --- |
| `dream --version` | The client's version. Works with no daemon. |
| `dream doctor` | Directories, permissions, the lock, the ledger, the daemon. Never starts the daemon. |
| `dream status` | The daemon's process, socket, log file, clients, and its link to tmux. |
| `dream version` | Client and daemon versions. After an update they should be the same. |
| `dream config check` | Whether every settings file is valid. |

Common fixes:

- **The daemon is not running.** `dream ensure-running` starts it. Most
  commands start it themselves.
- **Client and daemon versions differ** (after an update the installer
  could not finish). `dream restart` stops the old daemon and starts this
  version's. tmux keeps running.
- **Something is stuck.** The log file is named in `dream status`. Read its
  last lines before restarting anything.
- **A settings file is rejected.** `dream config check` names the file, the
  key, and the problem. The dreamer-config skill covers fixing it. A
  `note:` under a file is not an error: the setting still works but has
  moved (`memory.kosmonaut.embedder` is now `memory.embedder`).
- **Memory calls fail.** `memory.provider` is `sqlite` (the default: one
  database in the data directory, nothing to install), `files` (markdown
  files), or `kosmonaut` (a Kosmonaut server, only in a build with that
  feature). "memory unavailable" means the Kosmonaut server cannot be
  reached; `mode: embedded` is refused: use `provider: sqlite` instead.
- **Memories seem missing after an update.** `sqlite` copies in what the
  files held, once per scope the first time a call reaches it, and leaves
  the files alone. A file listed under `problems` did not read; fix it,
  then `dream memory import` copies it in. `dream memory export` writes the
  database back out as files; `provider: files` goes back to them.

- **A pane has a banner that starts "tmux is showing this over the
  pane".** tmux put a message there: the output of a `run-shell`, or
  `'…' returned 1` when a command it ran for a hook failed. The banner
  has the message's last lines, and so does `dream ls --json`
  (`mode_text` of the pane whose `mode` is `view-mode`); `dream read`
  shows the program's screen, not the message. Typing in the pane
  dismisses it. Find the hook or binding that failed and fix that.
- **The tab strip says "N panes not updating; trying again".** Dreamer
  starts those panes' views over by itself. If it stays, read `dream
  status` (the link to tmux) and the log.

To keep the daemon running across logins, install it as a per-user service
(systemd on Linux, launchd on macOS): `dream service install`, and check it
with `dream service status`. This is optional.

## Sessions and panes

```sh
dream ls                     # sessions, windows, panes (add --json to parse it)
dream read %3                # the text of pane %3, from the daemon's mirror
dream read %3 --history 200  # with scrollback
dream act split ...          # one typed change to tmux: split, resize, select, zoom, rename, send, keys, kill
dream actions                # what was changed, and whether it worked
```

Use `dream act` for changes. Do not run raw tmux commands against the
user's server when a `dream` command exists for it.

A workspace file describes a whole session. `dream workspace list` shows
them, `dream workspace check NAME` validates one, and `dream workspace up
NAME` creates its session.

Run `dream workspace check NAME` before `up`, on the machine that will
run it. After the plan it lists what the file names that this machine
lacks, and runs and creates nothing: missing directories (tmux starts
such a pane in the home directory), programs not found, apps that are
not installed, and web pages that need Dreamer Web. A command a shell
has to interpret (a pipeline, a variable, a builtin) is listed as not
checked. Only an app that cannot be opened fails the check and stops
`up`; for the rest `up` prints the same list and creates the session.
Tell the user what is missing instead of installing it unasked. See
`docs/workspaces.md`.

## Long-running work

A job is a program in a tmux window of its own that outlives the terminal
and the agent that started it:

```sh
dream jobs start --name build --cwd ~/src/project -- cargo build --release
dream jobs                   # every job and its state
dream jobs cancel ID
```

## Remote hosts

Dreamer reaches other machines only through the user's own SSH. A host
must already work with `ssh NAME` and key authentication; Dreamer never
asks for passwords.

```sh
dream hosts connect PROFILE  # a profile from hosts.yaml
dream hosts connect NAME DESTINATION   # or name an SSH destination (user@host, or an SSH config alias)
dream hosts list             # known hosts and their state
dream hosts install NAME     # put the Dreamer server on that host (shows a plan, asks first)
dream hosts upgrade NAME     # move it to this version
dream hosts disconnect NAME
```

Connect first; `install` and `verify` work on a host the daemon knows.
Host profiles live in `hosts.yaml` in the configuration directory.

`dream hosts verify NAME` checks an installed server, and `dream hosts
reconnect NAME` connects again after a break.

The connection is OpenSSH's, and so is its encryption. Under a live host,
`dream hosts list` prints what was negotiated:
`encryption: key exchange NAME (post-quantum), cipher NAME`, or
`(not post-quantum)` with a line saying to update OpenSSH on the host
(`--json`: `kex`, `cipher`, `kex_post_quantum`). `encryption: not known`
means ssh reported nothing, which is neither good nor bad. Pass the
advice on; never edit the user's SSH configuration. A user who wants to
require a post-quantum exchange adds a `KexAlgorithms` line to their own
`~/.ssh/config`.

`install` and `upgrade` put the server alone under the user's home on the
host. They never replace a Dreamer the host has from a system package
(pacman, `.deb`, `.rpm`): the plan lists it under "not changed by this:"
with the command that updates it. That command needs `sudo`, so tell the
user to run it at a terminal on the host; do not run it for them.

## Web pages in panes

Web panes need Dreamer Web, a Chromium component kept apart from the
app, for macOS on Apple Silicon and Linux on x86-64 (Linux on ARM64 has
none yet). The install script adds it unless told `--no-web`, and an
update keeps it current:

```sh
dream web status
dream web install
dream web remove
dream web open https://example.com
dream web ps                 # every web pane's page: its state, processor time, memory
```

## Connect an agent to Dreamer

Dreamer's MCP server lets an agent read panes, run commands in new panes,
watch for output, and arrange the layout. Register it once:

```sh
claude mcp add dreamer -- dream mcp --level elsewhere
codex mcp add dreamer -- dream mcp --level elsewhere
opencode mcp add --global dreamer -- dream mcp --level elsewhere
```

Or install the `dreamer` plugin, which bundles the MCP server at the
`elsewhere` level with Dreamer's skills: `claude plugin marketplace add
probablyrobot/dreamer` then `claude plugin install dreamer@dreamer`; for
Codex, `codex plugin marketplace add probablyrobot/dreamer`, then install
`dreamer` from `/plugins`.

The level is the agent's limit:

| Level | The agent may |
| --- | --- |
| `observe` | Read, search, and watch. Never act. |
| `own` | Also act in panes it created. |
| `elsewhere` | Also act in the user's panes, after the user approves each action. |

Recommend `elsewhere` or lower. `dream mcp` with no level holds the user's
full authority and asks for nothing; do not set that up unless the user
asks for it in those words.

After registering, or when an agent says it cannot see the user's
panes, run `dream agents check` (below): it says whether the
registration works and at which level.

**Remote hosts.** A level alone reaches no connected host. `list_panes`,
`read_pane`, `start_job`, `check_job`, and `list_jobs` take a `host`,
and `find_lines` and `list_runs` take `hosts`; a call that names a host
is refused until the registration names that host with `--hosts`, and
the refusal gives the command to register. To see what a set of options
gives without serving anything:

```sh
dream mcp --level own --describe                 # the grant, the hosts, which tools take a host, page access
dream mcp --level own --hosts devbox --describe  # the same, reaching the host devbox
```

- `--hosts NAME[,NAME...]` names the hosts the grant reaches; `--hosts
  all` is every host Dreamer knows, now or later. Name the hosts the
  user asked for rather than `all`.
- A forwarded call is checked on the host under the same grant: its
  methods, its act level, and approvals. At `observe` the agent reads
  panes and jobs there and starts nothing; at `elsewhere` an action in
  one of the host's other panes waits for an approval on the host
  (`dream approvals` there).
- `--hosts NAME` needs a `--level` or a `--method` beside it; alone it
  is refused. `dream mcp --hosts` with no name and no level holds the
  user's full authority on every host, like `dream mcp`: do not set
  that up unasked. `--level L --hosts` with no name, as registered with
  0.30.0, means `--hosts all`.
- A host whose daemon is older than API 1.96 cannot check a grant: a
  call for it is refused with `dream hosts upgrade NAME`. Offer that;
  it touches the host, so ask first.
- A harness stores the command, so changing it is remove and add:
  `claude mcp remove dreamer`, then `claude mcp add dreamer -- dream mcp
  --level own --hosts devbox` (the same two with `codex`; for opencode
  add `"--hosts"` and `"devbox"` to the entry's arguments).
- `--hosts` gives no page access; pages in web panes take
  `--web-inspect`.

See "Connected hosts" in `docs/mcp.md`.

When an action waits for approval, the user answers in the Dreamer
window (its tab strip shows the question with Allow and Deny, and so does
the command palette) or with `dream approvals` (list), `dream approvals
allow ID`, or `dream approvals deny ID`. Tell the user the question is
waiting before you call, since it is refused after 60 seconds. If it
times out, ask them to answer and try again; do not work around it with
tmux commands. Do not approve your own requests.

## Agent skills

Dreamer ships skills (this is one) for Claude Code, Codex, and opencode.
They are part of each release, so they change only when Dreamer does:

```sh
dream skills                 # the skills this version ships
dream skills status          # are the installed ones this version's?
dream skills install         # write them: all three agents, or --claude, --codex, --opencode
```

`status` writes nothing. It says `up to date`, `out of date`, or `not
installed` for each skill and fails when an installed one differs.
`install` writes only the ones that are missing or differ and says which.
The install script and `dream update` do this for each agent whose
directory exists (`~/.claude`, `~/.codex`, `~/.config/opencode`), unless
given `--no-skills`. After the user adds an agent, run `dream skills
install` once. The plugin carries its own copy, which the agent's plugin
manager updates.

## Agents inside Dreamer

A harness is the agent's own terminal interface: pi, which Dreamer
installs, or Claude Code, Codex, opencode, or another agent named under
`agents:` in `dreamer.yaml`. It runs in an ordinary pane.

```sh
dream agents status          # the pi Dreamer manages: its release and login
dream agents update          # install or update that pi
dream agents check           # every harness: found? logged in? Dreamer's tools connected, at which level?
dream agents check claude    # one harness; --json to parse it
dream agents open            # start the default harness beside the pane this runs in
dream agents open --pane %3 --harness codex   # beside pane %3, a named harness
dream agents open --session NAME              # in a new window of that session
```

- **`check`** answers `missing`, `logged_out`, `not_connected`,
  `connected` (with the act level), `failed`, or `not_verified` for
  each harness, and under `next:` the command that takes the next step.
  Run it before changing anything, and give the user a `next:` command
  that logs in rather than running it. It also says whether the
  registered server reaches pages, and which remote hosts. It starts no model
  turn and changes no harness's settings. pi, opencode, and a custom
  agent are `not verified` where they have no command to ask; that is
  not a fault. See "Check that a harness can use Dreamer" in
  `docs/agents.md`.
- **`open`** prints the new pane (`%N`). Each run starts another
  harness; one that is running is not replaced. When the harness cannot
  start (pi is not installed, for one), the command still prints the
  pane, then says why on standard error and exits with a failure; read
  the reason.
- **There is no harness drawer.** Cmd-J (Ctrl-Shift-J on Linux), `dream
  drawer`, and `drawer:` in `dreamer.yaml` were removed in 0.30.0. In
  the desktop the command palette has "Open harness beside this pane"
  and "Open harness in a new window"; neither has a shortcut. For a key,
  a tmux binding can run `dream agents open --pane '#{pane_id}'`
  ("Open a harness" in `docs/cli.md`).

Every agent uses its own login. Never read
an agent's credential files, and never set an API key to work around a
missing login: tell the user to log in with that agent's own command.

## Rules

- Look before you change: `dream doctor` and `dream status` first.
- Ask before anything that removes data or touches another machine:
  uninstalling, `dream hosts install`, deleting a workspace file.
- Never kill or reconfigure the user's tmux server.
- If a command's output disagrees with this skill, trust the command. A
  wrong invocation prints the usage.
