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
