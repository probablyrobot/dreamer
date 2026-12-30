# The environment

Once a workbench feels right, you may want it on another machine. Think
about what made it yours. Perhaps a particular theme makes long sessions
easier on your eyes. A layout brings up your project and a few tools.
An app you made one afternoon has earned a permanent place beside the
shell.

Dreamer keeps those choices in its configuration directory. Together
they form your **environment**. `dream env` versions the directory with
git, so you can inspect what changed, go back to an earlier save, and
share the setup through a repository you control.

| What you want to keep | Where it belongs |
| --- | --- |
| A command that's still running | Its tmux session on the original host |
| A recipe for the windows and panes | A [workspace](workspaces.md) in the environment |
| Settings, themes, installed apps, startup scripts and extension configuration | An environment save |
| Project source, datasets, and results | Your project repository or storage |
| Host profiles, memory, and harness logins | Managed separately on each machine |

A save stays local. Publishing is a separate step, and incoming changes
that can run code need your approval. An environment save leaves live
processes and scrollback on the host. See [Build a workbench](build-an-environment.md)
for an example of saving a layout and the app it uses.

It needs git. Pulling needs git 2.38 or later.

## Start

The configuration directory is `~/.config/dreamer` (`dream config-dir`
prints it). Make it an environment once:

```text
$ dream env init --name ada
~/.config/dreamer is now an environment: saved as 550eb77 (Start the environment)
never versioned: /local/ /hosts.yaml /memory/ /apps/ .DS_Store *~ *.swp .*.swp #*# .#*
```

`init` creates a git repository in the directory, writes `env.toml` and
an ignore list, and makes the first save. A directory that is already a
git repository is adopted with its history unchanged. A directory
inside another repository (your dotfiles, say) is refused unless you add
`--nested`.

`env.toml` names the environment and the oldest Dreamer that reads it:

```toml
# Dreamer's environment: this directory, versioned. See `dream env`.
schema_version = 1
name = "ada"
dreamer = ">=0.16"
```

## What is in it

| In the environment | Files |
| --- | --- |
| Settings | `dreamer.yaml` |
| Themes | `themes/` |
| Workspaces | `workspaces/` |
| What starts by itself | `startup.yaml`, with `scripts/`, `collectors/`, `filters/` ([scripts](scripts.md), [collectors](collectors.md), [filters](filters.md)) |
| Extensions | `extensions.yaml` ([extensions](extensions.md)) |
| Installed apps | `packages/NAME.dreamerapp`, one package each, and `windows/` |
| What you chose in an app | `app-settings/APP-ID/`, which a process app is given as [`DREAMER_APP_SETTINGS`](termapp.md#process-apps) |
| The environment's own files | `env.toml`, `env.lock`, `.gitignore`, `.gitattributes` |

| Never in it | Why |
| --- | --- |
| `local/` | What differs on each machine (see [The per-machine overlay](#the-per-machine-overlay)) |
| `hosts.yaml` | Your host names |
| `memory/` | Your memory |
| `apps/` | Unpacked from the packages, so it is rebuilt, not versioned |

## Save, look, go back

Change a file, then look:

```text
$ dream env status
~/.config/dreamer on main; last saved 550eb77 2026-12-03 Start the environment
changed since the last save:
  settings     ~ dreamer.yaml
validates
```

Save it. A save first checks every file, as `dream config check` does,
and refuses when one does not validate (`--force` saves anyway):

```text
$ dream env save -m "Bigger text"
saved 425d659 Bigger text
  settings     ~ dreamer.yaml

$ dream env log
425d659  2026-12-03  Bigger text
550eb77  2026-12-03  Start the environment
```

Without `-m`, the message is made from what changed.

`dream env diff` shows what changed since the last save, and
`dream env diff REV` since save `REV`, by kind and then in words:

```text
$ dream env diff 425d659
  apps         + packages/ada.panes.dreamerapp
  extensions   + extensions.yaml
  scripts      + scripts/bell.luau
  scripts      + startup.yaml
  environment  ~ env.lock
  app ada.panes 0.2.0 added
  extension notifier added
  script bell added
```

`--patch` shows the text of the changes.

`dream env restore REV` brings the files back to a save. What is there
is saved first, the result is checked before any file changes, and
`--dry-run` only says what would change:

```text
$ dream env restore 425d659 --dry-run
restoring 425d659 would change:
  apps         - packages/ada.panes.dreamerapp
  extensions   - extensions.yaml
  scripts      - scripts/bell.luau
  scripts      - startup.yaml
  environment  ~ env.lock
```

A running Dreamer applies a restore at once: settings and themes change
live, and apps follow their packages.

**Dreamer's own changes save themselves.** When Dreamer changes the
directory for you (an app installed or rolled back, a theme kept from
the palette), it saves just those files, marked "(automatic)" in the
log. Your own edits wait for `dream env save`. Turn this off with
`env.autosave: false` in [`dreamer.yaml`](settings.md#the-environment).

```text
$ dream app install ~/src/windows
recorded ada.panes 0.1.0 in the registry (sha256 6e2a9b90769aa13c1988e96ecce162a96f2b20b231bac05310a6329b6ec9a934)
installed ada.panes 0.1.0 as ada.panes (~/.config/dreamer/apps/ada.panes)
environment saved: 5101759 Install app ada.panes 0.1.0
```

You may use git in the directory yourself at any time.

## The lock

Each save also writes `env.lock`, which you never edit. It says what the
environment runs, by content: a line for each installed app and for each
extension and declared script, collector and filter.

```text
{"schema_version":1,"dreamer":"0.16.3"}
{"kind":"app","name":"ada.panes","id":"ada.panes","version":"0.1.0","sha256":"6e2a9b90769aa13c1988e96ecce162a96f2b20b231bac05310a6329b6ec9a934","source":"local"}
{"kind":"extension","name":"notifier","sha256":"6b5dd049ce531a28b9c7e53671743c973b44ffc62669acf5cd94ecdf64e3b624","source":"local"}
{"kind":"script","name":"bell","sha256":"05416ee110c892895aebfecc932e8e9dc6a9a57bed16217a2928b51576f8c98b","source":"local"}
```

- The same files give the same bytes, and the file is written only when
  an entry changes: saving twice changes nothing.
- `dream env status` says when the lock is behind the files, and what
  differs. The next save brings it up to date.
- `restore`, `pull` and `clone` check each app's package against the
  hash its lock names before anything is installed. A package that is
  not the one named stops the command, naming the app and both hashes.
- Two machines' locks merge: each entry is a line of its own, and a pull
  writes the lock again from the files.

## The per-machine overlay

Some things differ on every machine: where a program is installed, which
pane numbers exist. Those go in `local/`, which is never versioned.

`extensions.yaml` says what an extension runs in a form that travels
(`~`, `${env:VAR}`, a bare program name). `local/extensions.yaml` says
it for this machine only:

```yaml
extensions:
  - name: notifier
    argv: [/opt/tools/notifier, --all]
```

`dream env status` lists what the extensions still need from this
machine, such as a command that is not installed here, until the overlay
gives it. [Extensions](extensions.md#what-differs-per-machine) has every key.

## Declared scripts, collectors and filters

`startup.yaml` names what the daemon starts by itself, each with the
grant it asks for:

```yaml
scripts:
  - name: bell
    file: scripts/bell.luau
    methods: [daemon.version]
```

`dream scripts save NAME`, `dream collect save NAME` and
`dream filters save NAME` write a running one into the file. See
[scripts](scripts.md#scripts-that-start-with-the-daemon), [collectors](collectors.md) and
[filters](filters.md).

## Publish to a repository of your own

Create an empty private repository (on GitHub, or anywhere git reaches),
then:

```text
$ dream env publish git@github.com:ada/dreamer-env.git
sent 5 save(s) to git@github.com:ada/dreamer-env.git
```

`publish` sets the repository as the environment's remote and sends the
saves. Dreamer uses your git and its credentials; it has none of its
own. After that, `dream env push` sends the saves the remote lacks.

**The publish check.** Before anything is sent, every save that would
leave is checked for what must stay on this machine: keys and tokens,
values that look like secrets, paths under your home directory, the
hosts of `hosts.yaml`, and files that are never versioned.

```text
$ dream env publish git@github.com:ada/dreamer-env.git
not sent: these would leave this machine
  dreamer.yaml:5: looks like a GitHub token
fix them and save again, or let a file through as it is with --allow PATH (recorded in env.toml)
dream: the publish check stopped it
```

Fixing the file is not enough when an earlier save still holds it,
because history is sent too. The check says which save, and how to undo
back to before it:

```text
$ dream env publish git@github.com:ada/dreamer-env.git
not sent: these would leave this machine
  dreamer.yaml:5: looks like a GitHub token (in save 6fb2187, which would be sent as history)
fix them and save again, or let a file through as it is with --allow PATH (recorded in env.toml)
a save made before the fix still holds it, and would be sent as history: undo the saves back to before it with `git -C ~/.config/dreamer reset --soft f27cdb5` (your files stay as they are), then `dream env save`
dream: the publish check stopped it
```

`dream env check --publish` runs the same check without sending:

```text
$ dream env check --publish
everything validates
nothing in the saves to send must stay on this machine
```

`--allow PATH` lets one file through as it is. The path is recorded in
`env.toml` under `[publish]`, in a save of its own, so the exception is
visible and travels with the environment.

## Another machine

On a machine with no environment:

```text
$ dream env clone git@github.com:ada/dreamer-env.git
~/.config/dreamer is now the environment from git@github.com:ada/dreamer-env.git: 5 save(s), at f27cdb5 Install app ada.panes 0.2.0
the extensions still need, on this machine:
  extension `notifier`: `notifier` is not on this machine; give `notifier` its `argv` in local/extensions.yaml
3 thing(s) arrived that this machine has not run; they are off until you approve them:
  extension notifier
      runs: notifier --all
      methods: messages.publish
    new on this machine
  script bell
      file: scripts/bell.luau
      methods: daemon.version
    new on this machine
  app ada.panes
      package: packages/ada.panes.dreamerapp
      version = "0.2.0"
      capabilities = ["tmux.topology"]
    new on this machine
approve with `dream env approve` (one by name, or --all)
```

- The repository is cloned beside the configuration directory and
  checked there. One that is not a Dreamer environment, that does not
  validate, or that needs a newer Dreamer changes nothing.
- A configuration directory that holds anything is refused. `--replace`
  first moves it aside, whole, to
  `<directory>.before-clone-<date>-<time>`, and says where. That
  includes its `local/` folder and `hosts.yaml`: copy back what you
  still want.
- Settings, workspaces and the theme apply at once. Apps are unpacked
  from their packages.

From then on the two machines exchange saves:

```text
$ dream env save -m "Text for the small screen"
saved 584363b Text for the small screen
  settings     ~ dreamer.yaml

$ dream env push
sent 1 save(s) to git@github.com:ada/dreamer-env.git
```

```text
$ dream env pull --dry-run
pulling would take 1 save(s) and change:
  settings     ~ dreamer.yaml

$ dream env pull
took 1 save(s) from the remote
  settings     ~ dreamer.yaml
```

A pull saves what is here first, merges the two sides in a scratch copy,
and checks the result before any file changes. When both sides changed
the same lines it lists the files and changes nothing.

## A theme or a workspace from someone else

You do not have to take a whole environment to use one thing from it.
`dream env take` copies themes or workspaces out of another repository
(someone's environment, or any repository with a `themes` or
`workspaces` folder at its root) into yours:

```text
$ dream env take https://github.com/ada/dreamer-env
https://github.com/ada/dreamer-env at 3f2a91c0d7b4 offers:
  themes/dusk
  themes/noon
  workspaces/review.yaml
take some with `dream env take https://github.com/ada/dreamer-env PATH...` (a file, or `themes` for all of them)

$ dream env take https://github.com/ada/dreamer-env themes/dusk
from https://github.com/ada/dreamer-env at 3f2a91c0d7b4:
  + themes/dusk
Take it? [y/N] y
took 1 file(s)
environment saved: 81c0e4d Take themes/dusk from https://github.com/ada/dreamer-env
nothing changed how Dreamer looks: to use a theme, set `terminal.theme: dusk` in dreamer.yaml
```

- **Only what you name.** A file, a file without its extension, or
  `themes` or `workspaces` for the whole folder. Nothing else of the
  repository is copied, and never its `dreamer.yaml`: your settings
  stay yours.
- **Nothing is used for you.** A theme taken is one more in `dream
  themes`; a workspace taken is one more that `dream workspace up` can
  open. Using either is your choice.
- **Your own files are kept.** A file of yours with the same name and
  other contents stops the command; `--replace` takes the repository's.
- **Asked first, and checked.** The files are listed before anything
  changes; `--yes` answers where there is no terminal. What is taken
  is checked as `dream config check` checks it, and when it does not
  validate your files are put back as they were.
- `URL#REF` takes from a branch, a tag or a commit. The addresses are
  the ones [`dream app install`](termapp.md#apps-from-a-git-repository)
  fetches.

An app comes from its own repository (`dream app install URL`), and a
whole environment with `dream env clone`.

## Approval on arrival

A grant written in a file is a request. What a `restore`, a `pull` or a
`clone` brings that this machine has not run before is **held**: an
extension, a declared script, collector or filter, an app. The daemon
does not start it until you approve it.

```text
$ dream env approve
waiting for approval:
  extension notifier
      runs: notifier --all
      methods: messages.publish
    new on this machine
  ...
approve with `dream env approve NAME...`, or all of them with --all

$ dream env approve --all --yes
approved extension notifier
approved script bell
approved app ada.panes
a running Dreamer starts them now; no restart is needed
```

`dream env approve NAME...` approves some; `dream env revoke NAME` takes
an approval back:

```text
$ dream env revoke bell
revoked script bell: it is held again
a running Dreamer stops it now; `dream env approve bell` lets it run again
```

Your own edits, what Dreamer's own commands make, and content this
machine has already run or saved are not arrivals and apply as always.
Only your own client may approve: an app, an extension, a script or an
agent is refused. [Grants](grants.md#approval-on-arrival) has the rules.

## In the desktop

The command palette has the same things: "Save environment…",
"Environment changes", "Restore environment…" (which shows what a
restore would change before it does anything), and "Approve what
arrived…" while something waits. A directory that was never set up
offers "Set up environment versioning" and nothing else. The tab strip
says quietly when something waits for approval. See
[the command palette](desktop.md#command-palette).

Publishing, pushing, pulling and cloning stay in `dream env`.

## Apps and their versions

Every version of an app you install stays in the local registry, so you
can list them and go back:

```text
$ dream app versions ada.panes
0.2.0              installed  sha256 f3487df3b750  added 2026-12-03T03:47:07Z

$ dream app info ada.panes
ada.panes 0.2.0
  title      Panes
  about      Lists the panes
  sha256     f3487df3b750db1e419866d77aca90546bb00a581e05edaeb9274ed6cb5fa9ad
  size       2048 bytes in 1 files
  source     local
  added      2026-12-03T03:45:27Z
  grant      nothing beyond its own pane
  installed  as ada.panes
```

`dream app rollback NAME` returns to the version installed before, and
`dream app rollback NAME VERSION` to any version. `dream app remove
NAME` uninstalls an app and keeps its versions; `dream app prune` drops
the versions that are not installed and that none of the last 20 saves
holds. The environment versions each installed app as its package, so a
restore or a pull that changes a package changes the app.

An app can also come from a git repository: `dream app install URL`
installs from one, and `dream app update` takes its newer versions
([Apps from a git repository](termapp.md#apps-from-a-git-repository)).
The lock then names the commit, `"source":"git+URL#COMMIT"`, with the
app's folder in the repository (`path`) and the branch or tag it was
installed at (`follows`), so `dream app update` works on every machine
that shares the environment.

Publishing an app to a registry is prepared and **not available yet**.
`dream app publish ID` runs the checks it will need and sends nothing.
[The local registry](termapp.md#the-local-registry) has the details.

## Commands

| Command | Does |
| --- | --- |
| `dream env init [--name NAME] [--nested]` | Make the configuration directory an environment |
| `dream env status [--json]` | What changed since the last save, whether it validates, what is held |
| `dream env save [-m TEXT] [--force]` | Check everything, then save what changed |
| `dream env log [-n N] [--json]` | Saves, newest first |
| `dream env diff [REV] [--patch] [--json]` | What changed since the last save, or since `REV` |
| `dream env restore REV [--dry-run] [--json]` | Bring the files back to a save |
| `dream env check [--publish] [--json]` | Whether everything validates; with `--publish`, also what must not leave |
| `dream env publish URL [--replace] [--allow PATH]...` | Set the remote, check, and send the saves |
| `dream env push [--allow PATH]...` | Check, then send the saves the remote lacks |
| `dream env pull [--dry-run] [--json]` | Take the remote's saves |
| `dream env clone URL [--replace] [--json]` | Set up a machine that has no environment |
| `dream env take URL[#REF] [PATH...] [--replace] [--yes]` | Copy themes or workspaces from another repository; with no `PATH`, list what it offers |
| `dream env approve [NAME...] [--all] [--yes] [--json]` | List or approve what is held |
| `dream env revoke NAME` | Take an approval back |

[dream](cli.md#the-environment) has every option.
