# Apps

An app shows something other than a terminal in a pane: a table of test
failures, a form, a chart of a training run, a chat with an agent. This
page explains what apps are and walks from a first app to one that fills
a whole window. [The apps reference](termapp.md) has every detail, and
[Designing apps](app-design.md) says how to make one clear and pleasant
to use.

## What an app is

An app is a folder with a manifest, `app.toml`, and usually one
TypeScript file. It describes its interface as a tree of ready-made
parts: tables, lists, text, inputs, buttons, charts, terminals. Dreamer
draws that tree twice:

- **natively**, in the desktop app, with your theme and your mouse;
- **as text**, in the pane itself, so the same app works over SSH or in
  any `tmux attach`.

App code never draws pixels and never touches the operating system. It
runs in a sandbox and can call only the parts of Dreamer's API that its
manifest asks for.

<img src="images/pane-app.png" alt="One app drawn twice: natively in the desktop, and as text in a terminal pane">

## The ways an app is shown

| You want | Use | How it runs |
| --- | --- | --- |
| One app in one pane | A **pane app** | The app runs as that pane's program. Close the pane and it ends. |
| The same app in several panes | **Views** of an **instance** | The daemon runs the app once, with no pane. Each pane shows one named view of it. |
| A window laid out for one task | A **window app** | An instance, plus a tmux window that mixes its views with ordinary terminals. |
| Something in every window | A **pinned pane** showing the app (a pinned app) | One instance; the daemon adds a pane showing it to each new window. |

They are the same app underneath. You can start with a pane app and
grow it without rewriting it.

## Four ways to write one

| Kind | You write | Good for |
| --- | --- | --- |
| Manifest app | Only `app.toml`: where the data comes from and how to show it | Showing API data in tables, lists, charts, and forms |
| Script app | `app.toml` and `app.ts` | Anything with state and logic. Start here. |
| Process app | A program in any language that sends its view as JSON | Needing files, the network, or other programs |
| Web app | A web page in the package | An interface that is already a page |

The rest of this page uses a script app.

## 1. A first app from a template

```sh
dream app new panes                 # writes ./panes: app.toml, app.ts, sample data, types
dream app check panes               # validate it, and build app.ts
dream app preview panes --text      # draw it once as text, from its sample data, with no daemon
dream app install panes             # installed as local.panes
dream app launch local.panes        # open it in a new tab (a tmux window)
```

`check` tells you what the app is asking permission for. `install`
copies the package into Dreamer's configuration directory under its id.
`launch` runs it with exactly the permissions it declared.

## 2. An app of your own

Make a folder `counter` with two files. The manifest says what the app
is and what it needs (this one needs nothing):

```toml
# counter/app.toml
schema_version = 2
id = "local.counter"
version = "0.1.0"
title = "Counter"

[script]
source = "app.ts"
```

The script holds the state and draws the view:

```ts
// counter/app.ts
import { app, ui } from "dreamer";

app({
  state: { n: 0 },
  view: (s) =>
    ui.column({ key: "main", children: [
      ui.text({ key: "said", text: "count " + s.n }),
      ui.button({ key: "add", label: "Add one", onPress: (ctx) => ({ n: ctx.state.n + 1 }) }),
    ]}),
});
```

Three ideas carry most of an app:

- **State** is a plain object. The view is a function of it.
- **Handlers** such as `onPress` return the part of the state to change.
  Dreamer merges it in and draws the view again.
- **Keys** name each node, so Dreamer can tell what changed between two
  draws and keep the focus where it was.

Install and launch it as before. Press Enter on the button, or click it.

**Installing again after a change.** A version names one exact set of
files, so installing changed files under the same version is refused.
While you are working, install with `--dev`, which numbers each install
for you:

```sh
dream app install counter --dev
```

**Reading from Dreamer.** The counter needs nothing from Dreamer. An app
that does lists the API methods it uses under `capabilities` and calls
them through `dreamer`. This is the heart of the `panes` app from step 1:

```toml
capabilities = ["tmux.topology"]
```

```ts
import { app, ui, dreamer } from "dreamer";

app({
  state: {},
  async load() {
    const t = await dreamer.tmux.topology();
    return { panes: t.panes };
  },
  view: (s, data) => ui.table({ key: "t", columns: ["id", "current_command"], rows: data.panes }),
});
```

`load` fetches the app's data; `refresh: 2000` beside it would fetch
again every two seconds. A method that is not in `capabilities` does not
exist for the app, and `dream app check` reports any use of one.

While you work on an app made from a template, `dream app preview panes
--open` runs it in a tab from the sample data in its `fixtures` folder,
and starts it again each time you save.

## 3. A second view

A view is a named screen of the same app. Add `views`, each a function
like `view`:

```ts
app({
  state: { n: 0 },
  view: (s) => ui.text({ key: "said", text: "count " + s.n }),
  views: {
    pad: (s) =>
      ui.button({ key: "add", label: "Add one", onPress: (ctx) => ({ n: ctx.state.n + 1 }) }),
  },
});
```

The unnamed view is called `main`. Both views share one state, so
pressing the button in `pad` changes what `main` says. A pane app shows
only `main`; the other views need the app to run as an instance.

## 4. One app, several panes

An instance is the app running once in the daemon, with no pane of its
own. Each *view pane* shows one of its views:

```sh
dream app install counter --dev          # the changed app
dream app start local.counter            # started as local.counter-3fa2c1
dream app view local.counter-3fa2c1      # the main view, beside this pane
dream app view local.counter-3fa2c1 pad  # the pad view
dream app ps                             # what is running, and its views
```

Now press the button in one pane and watch the other change. Closing a
view pane leaves the instance and its other panes running;
`dream app stop local.counter-3fa2c1` ends it.

## 5. A window of its own

A window app opens a whole tmux window: some panes show its views, and
others are ordinary terminals that the app can find by name. Add a
`window.yaml` to the package. It uses the same layout grammar as a
[workspace](workspaces.md):

```yaml
# counter/window.yaml
name: counting
layout:
  split: horizontal
  panes:
    - view: pad               # one of the app's views
      size: 30%
    - split: vertical
      panes:
        - view: main
        - role: work          # a real terminal, named by what it is for
          title: work
          run: ""             # your shell
```

Install it again, and launching it now opens that window and starts the
instance for it:

```sh
dream app install counter --dev
dream app launch local.counter
```

Without the capability the app still runs; the terminal's place in it
says `refused` and why. After changing the two files, install and launch
once more.

Launching again never piles up windows. If nothing changed, it selects
the window that is open. After a new install it starts the app again in
that window, and the terminals in it keep running. Only a changed layout
opens a new window, in the old one's place. To have two windows of one
app, ask for it: `dream app launch local.counter --new`.

The terminal is yours to use as usual. The app finds each of its
window's terminals by its role, and may be given leave to read them, and
nothing else. To show the terminal inside the app, ask for
`terminal.read` in `app.toml`:

```toml
capabilities = ["terminal.read"]
```

and in `app.ts`:

```ts
import { app, ui } from "dreamer";

const panes = app.panes();        // { work: "%12" }

app({
  state: { n: 0 },
  // The main view now shows the count above the work terminal.
  view: (s) =>
    ui.column({ key: "main", children: [
      ui.text({ key: "said", text: "count " + s.n }),
      ui.terminal({ key: "out", pane: panes.work }),
    ]}),
  views: {
    pad: (s) =>
      ui.button({ key: "add", label: "Add one", onPress: (ctx) => ({ n: ctx.state.n + 1 }) }),
  },
});
```

After it opens, the window is an ordinary tmux window. Move, resize, or
close panes as you like. When the last view pane of a window app closes,
its instance stops and the terminals stay.

Do not like the layout? `dream app window edit local.counter` copies it
to your configuration and opens it in your editor. Your version is used
from then on, and `dream app window reset local.counter` goes back to
the package's.

## 6. In every window

To keep an app at the side of every window, pin it in `dreamer.yaml`.
A pinned app is a pane app: one with a `window.yaml` opens a window of
its own instead and cannot be pinned. The `panes` app from step 1 will
do:

```yaml
pinned:
  - app: local.panes
    side: right
    size: 25%
```

The daemon runs one instance for the pin and adds a pane showing it to
each new window, so the same state is everywhere. Add `view: NAME` to
show one of the app's named views instead of `main`. In the desktop,
"Pin an app…" in the palette writes this for you, and `dream pin list`
shows where each pin is, or why it added nothing. A pin can also be a
plain program (`run: btop`) or a web page
(`web: http://localhost:6006/`); see
[Pinned panes](settings.md#pinned-panes).

## 7. As part of a workspace

A [workspace](workspaces.md) file describes a session. It can open apps
too:

```yaml
version: 1
name: training
windows:
  - name: shell
    layout:
      split: horizontal
      panes:
        - run: ""
        - app: local.panes     # a pane app, beside the shell
          size: 30%
  - app: local.counter         # a window app: its own layout
```

`dream workspace up training` checks that every app is installed before
it creates anything.

## Apps that ship with Dreamer

Some apps come with Dreamer and need no install. Use them by name, like
any installed app:

| App | What it is |
| --- | --- |
| `dreamer.notifications` | What your agents tell you, newest first: notifications, requests for permission, finished turns ([agents.md](agents.md#notifications)). Made to be pinned. |

They live with Dreamer's own files, not in your configuration, so they
update with Dreamer. An app you install under the same name takes its
place; from a repository's address, only Dreamer's own repository can
([termapp.md](termapp.md#apps-from-a-git-repository)).

## Charts

A chart draws numbers over time or over steps: one line per series, with
axes and a legend, in the desktop and in a terminal alike.

```ts
ui.chart({
  key: "loss",
  series: [
    { name: "train", points: s.train },   // [[step, value], ...]
    { name: "eval", points: s.evaluated },
  ],
  xLabel: "step",
  yLabel: "loss",
})
```

Keep adding points to the state and the chart follows. A series is drawn
from at most 500 points: the most recent as they are, older ones thinned,
so a long run stays quick to draw. [Line charts](termapp.md#line-charts) lists every option.

## What an app may do

An app can call only the API methods its manifest lists under
`capabilities`, on the panes it was given:

- a pane app: its own pane, unless the manifest asks for more
  (`all_panes = true`);
- a window app: the terminals its window declares;
- a view pane: only its own view.

`dream app check` prints the grant an app asks for, so you can read it
before installing. Nothing an app sends can widen its own grant.
[Grants](grants.md) has the whole model.

## What happens when things restart

- **Closing the window** changes nothing: apps keep running.
- **Restarting the daemon** (`dream restart`, an update): instances
  that have a view pane open come back by themselves, and those panes
  reconnect without being reopened. A simple pane app keeps running,
  shows its last screen marked stale for a moment, and reconnects by
  itself with the grant it had.
- **Removing an app** while the daemon is down: its panes say so.

## Examples to read

The source tree has complete apps under `examples/apps/`:

| Example | What it shows |
| --- | --- |
| `train-monitor` | A window app: a run list, a loss chart, and a log beside a shell. It reads `step` and `loss` from whatever the shell prints, through a [collector](collectors.md), so it works with any training script. |
| `usage` | CPU, memory, and load as gauges with a short chart, from [`system.usage`](usage.md). Made to be pinned. |
| `charts` | A line chart with two series, and a sparkline. |
| `components` | Every text, input, and status component, as a manifest app. |
| `chat` | A conversation with an agent session. |
| `panes-web` | A web page as an app. |

Install one with `dream app install examples/apps/NAME`, or start your
own from a template: `dream app new NAME --template window` writes a
working window app.

## Sharing an app

`dream app pack counter` writes one file, `local.counter-0.1.0.dreamerapp`,
that `dream app install` accepts on another machine. Installed apps are
part of your [environment](cli.md#the-environment), so they are saved and
restored with the rest of your configuration.

To share the source, keep your package folders in a git repository.
`dream app install URL` installs from it (one app of several with
`--app NAME`), and `dream app update` takes what changed later. See
[Apps from a git repository](termapp.md#apps-from-a-git-repository).

To find apps other people keep that way, add their repositories and
search them: `dream app repo add URL`, then `dream app search WORDS` and
`dream app install ID`. Every result says which repository it is from
and whether it is Dreamer's own. See [The app catalog](app-catalog.md).

## Where next

- [The apps reference](termapp.md): the manifest, every component, the
  script API, packages, and the registry.
- [Building an app](termapp.md#building-an-app): templates, live preview,
  and tests with fixtures.
- [The app process protocol](app-protocol.md): apps in any language, and
  the Rust SDK.
- [Agent sessions in an app](termapp.md#agent-sessions-transcript-and-composer):
  a chat in a few lines.
