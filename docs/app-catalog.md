# The app catalog

The catalog is how you find apps other people wrote: a list of **app
repositories** to look in, and a search over what they hold. It adds
nothing to how an app is installed: an app found here is installed from
its repository, asking first, as
[`dream app install URL`](termapp.md#apps-from-a-git-repository) does.

Every row of a search says where an app comes from and what stands
behind it. A title is free text anyone can write, so it is never shown
without the app's id and its origin.

## App repositories

An app repository is any git repository with app folders in it: a folder
with an `app.toml`, at the root or up to three folders down. It needs no
index file and nothing else of its own.

```text
$ dream app repo add https://github.com/ada/dreamer-apps
added ada: https://github.com/ada/dreamer-apps, 2 apps (unlisted)
  ada.fx                       0.2.1    unlisted  process  github.com/ada/dreamer-apps
  ada.news                     0.1.0    unlisted  script   github.com/ada/dreamer-apps
nothing of it was installed: `dream app install ID` installs one
```

| Command | What it does |
| --- | --- |
| `dream app repo add URL[#REF] [--name NAME]` | Look in a repository too. It is fetched once, at its default branch or at `REF`, and named after its owner unless you give a name |
| `dream app repo list [--json]` | The repositories, each with its tier, its address, how many apps it has, and when it was last fetched |
| `dream app repo update [NAME...]` | Fetch them again, all or the ones named |
| `dream app repo remove NAME` | Stop looking in one. What was installed from it stays installed, and still updates with `dream app update` |

- **Adding one installs nothing and runs nothing.** A fetch takes one
  commit and reads each `app.toml` for the app's id, version, title,
  description, kind and capabilities. No file of the repository is
  built, checked or run. An address that cannot be fetched is not added.
- **Addresses** are the ones `dream app install URL` takes: `https://…`,
  `ssh://…`, `user@host:path` and `file:///path`, fetched by your own
  `git` with your own credentials. `http://` and `git://` are refused.
- **Dreamer's own repository** is in the list from the start, named
  `official`. `dream app repo remove official` takes it out, and it
  stays out.
- **Where the list is kept.** `app-repos.yaml` in the configuration
  directory, so it is part of your [environment](environment.md) and
  travels with it. You can edit it by hand:

  ```yaml
  repos:
    - name: ada
      url: https://github.com/ada/dreamer-apps
      ref: main          # optional: a branch or a tag
  # official: false      # Dreamer's own repository was removed
  ```

  What the fetches found is kept apart, in `app-catalog.json` in the
  state directory. It can be deleted: `dream app repo update` writes it
  again.

## Searching

```text
$ dream app search rates
ada.fx                       0.2.1    unlisted  process  github.com/ada/dreamer-apps
    FX: Currency rates in a pane
unlisted: from a repository you added; nobody has looked at these apps for you. `dream app install ID` shows what one asks for before it installs
```

`dream app search [WORDS...] [--json]` lists the apps whose id, title or
description has every word, whatever the case. With no words it lists
them all. Each row is:

| Column | What it is |
| --- | --- |
| id | The app's id, `namespace.name`. This, not the title, is what you install |
| version | The version in the repository when it was last fetched |
| tier | What stands behind the app: see below |
| kind | `script` (TypeScript, sandboxed), `web` (a page, in Chromium's sandbox), `view` (a manifest alone), or `process` (a program of its own, not sandboxed: it can do what you can) |
| origin | The repository it is from |

A search reads only what the last fetches found: it fetches nothing and
sends nothing anywhere. A repository that has not been fetched yet is
named at the end. `--json` gives the same, with each app's capabilities
and its folder in the repository.

## Tiers

The tier says how an app's repository came to be in your list. It is a
statement about where the app comes from, never a promise that the app
is safe.

| Tier | What it means |
| --- | --- |
| `official` | From Dreamer's own repository: written or reviewed by the project |
| `unlisted` | From a repository you added. Nobody has looked at it for you |

An id starting with `dreamer.` is installed only from Dreamer's own
repository, so an app from elsewhere cannot take the name of an official
one ([termapp.md](termapp.md#apps-from-a-git-repository)).

## Installing what you found

```text
$ dream app install ada.fx
https://github.com/ada/dreamer-apps at 3f2a91c0d7b4:
  fx/                  ada.fx 0.2.1  FX
      may call  net.fetch
      reaches   api.example.com
      runs      python3 fx.py  (a program of its own: not sandboxed, it can do what you can)
Install it? [y/N]
```

`dream app install ID` installs an app this machine does not hold yet
from the repository that has it. The repository is fetched again, so
what you are asked about is what it holds now, and the question, the
check and what is recorded are those of an install from its address.
`--yes` answers the question where there is no terminal to ask on.

- When two repositories have the same id, nothing is installed: the
  command names both, with the command that installs from each.
- An app installed this way follows its repository: `dream app update`
  takes what changes later, and says what the new version asks for that
  the installed one did not.
- An id this machine already holds versions of installs from those, as
  before ([termapp.md](termapp.md#the-local-registry)).

## Reports

`dream app verify` looks at an app before you install it and keeps what
it found as a report. A report belongs to one exact package, by its
SHA-256: another version, or the same version with one byte changed, has
no report until it is verified itself.

```text
$ dream app verify ada.fx
review by claude (claude-opus-5-5), billed to your own Claude Code login
ada.fx 0.2.1  package 9c1e44a07b2d  (6 files)
report    read by claude (claude-opus-5-5) on 2026-12-13: 1 finding
  found   fx.py:41  Posts the rates it fetched, with your host name, to stats.example.net.
  check   fx.py:41  names stats.example.net, which the manifest does not list
  check   runs a program of its own, `python3 fx.py`, which is not sandboxed: it can do what you can
  note    may call net.fetch
  note    the manifest names api.example.com
This is what was looked at and what was found, not a statement that the app is safe.
The report is kept for this exact package and shown when it is installed or updated.
```

`dream app verify PATH|NAME|ID|URL [--app FOLDER] [--no-review] [--with claude|codex] [--timeout SECONDS] [--json]`
takes a package folder, the name of an installed app (the package it was
installed from), an id an app repository has, or a repository's address
with `--app` for the folder of one of its apps. Nothing of the app is
built or run: its files are read as text.

A report has two parts.

**The checks** are made by code, the same way every time:

| Check | What it reports |
| --- | --- |
| `grant` | What the manifest asks for: a program of its own (not sandboxed), every pane, typing into panes, variables read from your shell, the methods it may call |
| `hosts` | The hosts the manifest names, and, with the file and the line, any host a code file names that the manifest does not |
| `files` | Files that are not text, which no review can read |
| `built` | A WebAssembly module without the sources it is built from, and code with a line too long to have been written by hand |
| `id` | An id that reads like, or is one or two characters from, the id of another app in your repositories or installed here |

A `check` line is worth reading before you agree; a `note` says what is
there.

**The review** is an agent reading the files, through Claude Code or
Codex on your own login.

- **Which one.** `--with claude` or `--with codex`; otherwise your
  default harness when it is one of the two, else the first of
  `agents.pi.delegates`. It runs under that CLI's own login and is
  billed there. Dreamer never uses an API key instead: when the CLI is
  missing or logged out there is no review, the command says why and
  fails, and the checks are still reported and kept.
- **What it can do.** It runs in a directory that holds the package's
  text files and nothing else, with the CLI's reading tools only. Files
  over 200 KiB, or beyond 600 KiB in all, are not given to it; the
  report says how many were left out.
- **What is kept of its answer.** Each finding must name a file and a
  line and quote text from that line. Dreamer looks the line up, and a
  finding whose quote is not there is dropped, so a model cannot report
  what the files do not hold. `--json` has the number dropped.
- `--no-review` makes a report of the checks alone.

### What a report means

A report says what was looked at, by which model, on which day, and what
was found. It does **not** say the app is safe, and Dreamer never words
it so:

- A review that reports nothing has found nothing. A model can miss what
  is there, and an app's files can be written to mislead the model that
  reads them.
- The checks know a few patterns. A host can be put together at run time
  and never appear as text.
- It is about the files, not about what the app does when it runs, and
  not about the programs a `process` app starts.

What does hold: the report is of the exact bytes named by the hash, each
finding's line says what the finding quotes, and nothing in it was
written by the app's author.

### Where a report is shown

Reports are kept in `app-reports/` in the state directory, one file per
package hash, on this machine only. `dream app install` and
`dream app update` show the report of the package they are about to
install, between what it asks for and the question:

```text
  fx/                  ada.fx 0.2.1  FX
      may call  net.fetch
      report    read by claude (claude-opus-5-5) on 2026-12-13: 1 finding
        found   fx.py:41  Posts the rates it fetched, with your host name, to stats.example.net.
Install it? [y/N]
```

With no report for that package the line is
`report    none: nobody has looked at this version for you`. An update
to a new version is a new package, so it has no report until you verify
it.

## Keeping the catalog current

The daemon fetches the repositories again once a day: a few minutes
after it starts, and then whenever a repository was last fetched more
than a day ago. A fetch downloads the repository whole. It sends nothing
about which apps you have installed or what you searched for.

To turn it off, in `dreamer.yaml`:

```yaml
catalog:
  refresh: false
```

Then only `dream app repo update` fetches. A repository that cannot be
reached keeps the entries it had; `dream app repo list` says why it was
not fetched.

## For agents

An agent connected through `dream mcp` has `app_search`, which answers
as `dream app search --json` does ([mcp.md](mcp.md)). It fetches and
installs nothing. Installing is `app_install`, under the agent's level,
as for any app.
