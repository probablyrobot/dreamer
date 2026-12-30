# Building applications in Dreamer

A pane listing your running terminals is a useful first app. Give it
a search field, and it becomes a way to move around a large project.
Give it a second view, and you can read details without losing your
place in the list. A window can hold the whole application alongside
the very terminals it helps you navigate.

Dreamer's application framework lets you start at any of those sizes.
You and your agent work with the same package on disk. You can read the
source, preview a change with sample data, and try the result in the
workbench where you asked for it.

This guide builds a native app by hand so you can see what goes into
one. For a complete example to explore with an agent, try the
[training workbench](build-an-environment.md). For another starting
point, jump to [web apps](#build-a-web-app), [process apps](#build-a-process-app),
or [preparing an app for production](#from-an-experiment-to-production).
[The reference](termapp.md) covers the API and [Designing apps](app-design.md)
covers layout and interaction.

## What an app is

An app is a package with a manifest, `app.toml`. A native app describes
its interface as a tree of components: tables, lists, text, inputs,
buttons, charts, terminals, and conversations. Dreamer draws these
components natively in the desktop and as a TUI in a plain tmux client.

For logic, the usual starting point is `app.ts`: TypeScript run in the
app host's sandbox, with access to the Dreamer methods its manifest asks
for. A process app can supply the tree from a program in another language.
A web app supplies a page instead, rendered by Chromium on the desktop.
These have different execution and permission boundaries, described below.

<img src="images/pane-app.png" alt="One app drawn twice: natively in the desktop, and as text in a terminal pane">

## The ways an app is shown

| You want | Use | How it runs |
| --- | --- | --- |
| One app in one pane | A **pane app** | The app runs as that pane's program. Close the pane and it ends. |
| The same app in several panes | **Views** of an **instance** | The daemon runs the app once, with no pane. Each pane shows one named view of it. |
| A window laid out for one task | A **window app** | An instance, plus a tmux window that mixes its views with ordinary terminals. |
| Something in every window | A **pinned pane** showing the app (a pinned app) | One instance; the daemon adds a pane showing it to each new window. |

A native script app can grow from one pane to several views by keeping
its state in one instance. A workspace is a better fit when the tools
are independent and all you want to share is a layout. A
[window app](termapp.md#window-apps) is useful when the application
needs to know which terminal has a particular role.

## Four ways to write one

| Kind | You write | Good for |
| --- | --- | --- |
| Manifest app | Only `app.toml`: where the data comes from and how to show it | Showing API data in tables, lists, charts, and forms |
| Script app | `app.toml` and `app.ts` | Anything with state and logic. Start here. |
| Process app | A program in any language that sends its view as JSON | Needing files, the network, or other programs |
| Web app | HTML, CSS, JavaScript, or Rust/Wasm in a packaged page | Custom browser interfaces and existing web UIs |

The rest of this page uses a script app.

## 1. A first app from a template

```sh
dream app new panes                 # writes ./panes: app.toml, app.ts, sample data, types
dream app check panes               # validate it, and build app.ts
dream app preview panes --text      # draw it once as text, from its sample data, with no daemon
dream app test panes                # replay the template’s sample interactions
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
again every two seconds. The host refuses calls outside `capabilities`. `dream app check` can
catch [calls it recognizes by name](termapp.md#types-and-dream-app-check)
before you run the app.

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

Without the capability the app still runs; the terminal's place in it
says `refused` and why. After changing the two files, install and launch
once more.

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

## Build a web app

For a page that needs no Dreamer API, open its address with
`dream browser ADDRESS`. For a page that should read or control the
environment, make a package with two files:

```toml
# pane-web/app.toml
schema_version = 2
id = "local.pane-web"
version = "0.1.0"
title = "My panes"
capabilities = ["tmux.topology"]

[web]
```

```html
<!-- pane-web/web/index.html -->
<!doctype html>
<html lang="en">
<meta charset="utf-8">
<title>My panes</title>
<pre id="panes">Loading panes…</pre>
<script type="module">
  const output = document.querySelector("#panes");
  try {
    const topology = await window.dreamer.call("tmux.topology", {});
    output.textContent = topology.panes
      .map(pane => `%${pane.id}: ${pane.current_command}`)
      .join("\n");
  } catch (error) {
    output.textContent = error.message;
  }
</script>
</html>
```

Run `dream app check pane-web`, `dream app install pane-web`, then
`dream app launch local.pane-web`. The page reads the pane inventory
through the app's grant. Only its own origin has this bridge; an ordinary
website opened beside it does not.

Use your preferred web tools to produce the files in `web/`, or use
`web.url` for a local development server. For Rust/Wasm, start with
`dream app new particles --template web-rust` and follow
[Pages in Rust](termapp.md#pages-in-rust-webassembly) for the required
toolchain and `dream app build`.

Web apps need Dreamer Web on macOS Apple Silicon or Linux x86-64. They
show a placeholder in plain tmux; they do not acquire a TUI automatically.
[Web pages and web apps](termapp.md#web-pages-and-web-apps) covers origins,
navigation, downloads, and the bridge's supported calls.

## Build a process app

When the tool needs files, an existing library, or other programs, a
process app can implement its logic in Rust, Python, or another language.
It exchanges view trees, input events, and API calls with the app host
using JSON on standard streams. The host draws its native components.
The [Rust SDK and process protocol](app-protocol.md) describe the contract.

A process app runs with your OS privileges. Its Dreamer API calls are
limited by its grant, but the process itself is not sandboxed. TypeScript
script apps have no direct filesystem or process access; their optional
`fetch` is limited to declared hosts. Choose the execution model as well
as the interface.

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

- **Closing the desktop window** leaves app logic running. Browser pages
  render in the desktop and reload when shown again.
- **Restarting the daemon** (`dream restart`, an update): instances
  that have a view pane open come back by themselves, and those panes
  reconnect without being reopened. An instance starts fresh unless its
  app persists its own state. A simple pane app keeps running,
  shows its last screen marked stale for a moment, and reconnects by
  itself with the grant it had.
- **Removing an app** while the daemon is down: its panes say so.

## Examples to read

Explore the [complete examples](../examples/apps) in the source tree.

| Example | What it shows |
| --- | --- |
| [`train-monitor`](../examples/apps/train-monitor) | A window app: a run list, a loss chart, and a log beside a shell. It reads `step` and `loss` from whatever the shell prints, through a [collector](collectors.md), so it works with any training script. |
| [`usage`](../examples/apps/usage) | CPU, memory, and load as gauges with a short chart, from [`system.usage`](usage.md). Made to be pinned. |
| [`charts`](../examples/apps/charts) | A line chart with two series, and a sparkline. |
| [`components`](../examples/apps/components) | Every text, input, and status component, as a manifest app. |
| [`chat`](../examples/apps/chat) | A conversation with an agent session. |
| [`panes-web`](../examples/apps/panes-web) | A web page as an app. |
| [`particles`](../examples/apps/particles) | A browser canvas driven by Rust compiled to WebAssembly. |

Install one with `dream app install examples/apps/NAME`, or start your
own from a template: `dream app new NAME --template window` writes a
working window app.

## From an experiment to production

An app that only you use can rely on what you remember. A tool that
someone else opens on a busy morning has to explain itself. Imagine a
chart with no points. Has the run just started? Has the host gone away?
Did yesterday's update change the format of a log line? Each calls for
a different decision.

### Test the decisions people will make

Start with the [training monitor](../examples/apps/train-monitor) or
substitute your own script app's directory. These commands work from
the repository root.

```sh
dream app check examples/apps/train-monitor
dream app preview examples/apps/train-monitor --text --size 80x24
dream app test examples/apps/train-monitor
```

- Give each important state a fixture. Include an empty result, a stale
  reading, and a failed request. Make the last successful reading and
  its age visible if someone might rely on them.
- Exercise the keys and buttons people use to get out of trouble.
  Read a failing [screen comparison](termapp.md#testing-an-app) before
  accepting new output with `--update`.
- Try the installed app with real data on the hosts you support. Check
  reconnects, narrow panes, and keyboard focus. For native components,
  look at both desktop and terminal views. Test browser behavior in
  Dreamer Web. A text fixture can only tell you about the text view.

### Review authority and recovery

Read the grant printed by `dream app check`. Can a window app use a
terminal named by role instead of asking for every pane? Should a button
that restarts a job ask for confirmation? If the response is lost, give
the user a way to check what happened before trying again.

Review external programs separately. A [process app](#build-a-process-app)
runs with the operating system privileges of the account that starts
it. Plan where to keep durable data. An instance can start again with
empty memory after the daemon restarts.

### Ship a version you can identify

During development, `--dev` gives each install its own version. For
distribution, give the tested package a new version in `app.toml`,
keep its source under version control, and [pack it](#sharing-an-app).
Install that exact archive in a clean environment and try the critical
workflow before handing it to someone else.

For example, on a machine with two versions of the monitor installed
over time, inspect the registry before deciding to go back.

```sh
dream app versions dreamer.train-monitor
dream app info dreamer.train-monitor
```

`dream app rollback dreamer.train-monitor` reinstalls the previous
package if it is still in the [registry](termapp.md#the-local-registry).
If an update also changed external files or a database, you need a
separate recovery plan for that data.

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
