---
name: dreamer-apps
description: "Build small apps for the Dreamer terminal: monitors, dashboards, lists, forms, and tools that run in a real tmux pane and are drawn natively by the desktop, and web pages in panes, including pages written in Rust and built to WebAssembly. Use when the user asks for a pane that shows or watches something (jobs, panes, agent runs, collector rows), a small tool inside Dreamer, or an existing app from an app repository. Starts from a template, checks it, previews it as text and as an image (the desktop's own drawing, on macOS and Linux), tests it from sample data, installs it, and opens it beside the chat; finds, verifies, installs and updates apps others made."
---

# Building Dreamer apps

A Dreamer app is a package directory: `app.toml` (id, title, and the
capabilities it needs), `app.ts` (its logic, TypeScript), and sample data
in `fixtures/`. The app host runs `app.ts` sandboxed (QuickJS) in a real
tmux pane; the desktop draws its view natively, and a plain `tmux attach`
shows it as a terminal interface. There is no Node, no npm, and no build
tool: `dream app check` strips the types.

Build the app for the user instead of explaining how. The check names
every mistake with `file:line:column`, so let it guide you. For anything
this page does not cover, read "Pane apps" in Dreamer's documentation
(`docs/termapp.md`).

## The loop

Each step is a tool (`app_*`, in `dream mcp` and in Dreamer's pi
extension) and a command. Package directories must be inside the apps
directory: the agent's working directory, or `DREAMER_APPS_ROOT`.

| Step | Tool | Command |
| --- | --- | --- |
| New | `app_new` (`name`, `template`) | `dream app new NAME --template table\|form\|monitor\|browse\|chat\|window\|web-rust [--dir DIR]` |
| Edit | your editor tools | `app.ts`, `fixtures/`, `capabilities` in `app.toml` |
| Build (Rust pages only) | none: run the command | `dream app build DIR [--json]` |
| Check | `app_check` | `dream app check DIR [--json]` |
| Preview as text | `app_preview` (`mode: "text"`) | `dream app preview DIR --text [--size 100x30]` |
| Preview as an image | `app_preview` (`mode: "image"`) | `dream app preview DIR --png FILE` |
| Test | `app_test` (`update`) | `dream app test DIR [--update]` |
| Watch it while editing | none: run the command | `dream app preview DIR --open` (a tab that reloads on save) |
| Install | `app_install` | `dream app install DIR` |
| Pack into one file | none: run the command | `dream app pack DIR [-o FILE]` writes `<id>-<version>.dreamerapp`, which `dream app install` takes too |
| Open | `app_launch` (`name`, `beside`) | `dream app launch NAME [--beside %N]` |
| Versions | `app_versions` (`id`), `app_info` (`id`, `version`) | `dream app versions ID`, `dream app info ID[@VERSION]` |
| Go back | `app_rollback` (`name`, `version`) | `dream app rollback NAME [VERSION]` |
| Uninstall | `app_remove` (`name`) | `dream app remove NAME` |

1. **New.** Pick the template closest to the request and change it;
   never start from an empty file. `table` (rows from the daemon, Enter
   acts on one), `form` (fields and a button), `monitor` (the state in
   words, gauges, and a trend chart, refreshed), `browse` (a filter, a
   list, and the selected item's detail), `chat` (a log and an input),
   `window` (a whole window: two views and a shell). It writes a working package, its fixtures,
   `types/dreamer.d.ts`, and the test's expected screens. There is no
   plain `web` template; for a page, see "Web pages" below, and for a
   page whose program is Rust, "Pages in Rust".
2. **Edit** `app.ts`. Keep `fixtures/load.json` the same shape as what
   `load()` returns, and add every method you call to `capabilities`.
3. **Check** until `ok` is true (see "Reading the check" below), then
   follow its `advice` (see "Design" below).
4. **Preview as text first**, from the fixtures with no daemon, and read
   it: is everything there, does it fit, are the columns wide enough?
   Then, if a Dreamer window is running, **as an image** to see the
   native drawing: it opens the preview in a window of its own, returns
   the PNG, and closes the window again. Without a window the image
   preview fails with `no Dreamer window is running`; the text preview
   is enough then. On Linux the image is taken from the display with
   tools that must be installed: ImageMagick's `import` for a window on
   X11, and `grim` for a window on Wayland under Hyprland or sway, where
   the window must be on a shown workspace with nothing over it. When a
   tool is missing, or the compositor is another one, the answer says
   so: tell the user rather than installing anything, and go on with the
   text preview. Fix what looks wrong and check again.
5. **Test.** `fixtures/events.jsonl` holds one event per line
   (`{"kind":"key","key":"Down"}`, `{"kind":"text","text":"hi"}`); the
   test compares the screen after each with `fixtures/expect/NNN.txt`.
   After an intended change, test with `update` and read the new screens
   before you keep them.
6. **Install.** It checks and previews again, then copies the package to
   the user's apps directory. Every version installed stays in the
   registry, so `app_rollback` (`dream app rollback NAME`) returns to the
   one before. The installed name is the app's id
   (`local.NAME`) unless you give one.
7. **Open** it with `app_launch`: beside the pane you run in (the chat),
   or `beside` another pane, or `new_window`. Tell the user the pane it
   is in (`%N` from the result). A later install of the same app reloads
   the open pane; you need not launch it again.

### Reading the check

`app_check` (and `dream app check DIR --json`) answers with `ok`,
`problems`, and `needs` (the grant the manifest asks for). Each problem
has `file`, `line`, `column`, and `message`, and the first one is also
in `error`. Fix them in order, then check again: one fix can reveal the
next problem. What the messages mean:

| Message | Fix |
| --- | --- |
| `` `ui.tabel` is not a ui builder; did you mean `table`? `` | Use the builder named; the list is under "Components" |
| `` `colums` is not a property of ui.table; did you mean `columns`? `` | Rename or remove the property |
| `` `selected` of ui.table takes a string or a number, not a boolean `` | Give a value of the kind named |
| `` `dreamer.tmux.topolgy` is not an API method; did you mean `topology`? `` | Use the method named; `types/dreamer.d.ts` lists them all |
| `` `endpont` is not a field of the parameters of dreamer.tmux.topology (TopologyParams); did you mean `endpoint`? `` | Use the record's field, as declared in `types/dreamer.d.ts` |
| `` `jobs.list` is not in the app's capabilities, so the call is refused; add it to `capabilities` in app.toml `` | Add the method (or its service, `jobs.*`) to `capabilities` |
| `ok: false`, `problems` empty, and `error` such as ``app.ts:23:9: Expected ',', got 'ident'`` | A syntax error, or a manifest problem: `error` says where |
| `` version: `1` is not a semantic version `` | Give `version` as `MAJOR.MINOR.PATCH` (`"0.1.0"`); raise it on each change you install |
| `` id: `panes` is not <namespace>.<name> `` | Use `local.NAME` for the user's own apps |
| `` package.license: `MIT/Apache` is not an SPDX license expression `` | Write it as SPDX (`MIT OR Apache-2.0`), or leave `license` out |
| `` local.x 0.1.0 needs Dreamer >=0.16; this is Dreamer 0.15.0 `` | Lower `dreamer` in `[package]`, or tell the user to update Dreamer |

The check sees the methods `app.ts` calls by name (`dreamer.jobs.list()`,
`dreamer.call("jobs.list")`). A method named at run time is not seen; a
call outside `capabilities` is then refused when the app runs (the
status line shows `dreamer.DreamerError` and why). The check passing
also does not mean the screen looks right: preview it.

Installing and opening need the `own` or `elsewhere` level; at `observe`
they are refused. Opening an app beside a pane you did not create asks
the user first at `elsewhere`, and is refused at `own` (use a pane you
created, or `new_window`). The app's grant is its capabilities, and must
be within yours.

## The TypeScript API

```ts
import { app, ui, dreamer } from "dreamer";

interface Data { panes: Dreamer.Pane[] }

app({
  state: { status: "Enter selects the pane" },
  async load(): Promise<Data> {            // fixtures/load.json in previews and tests
    const t = await dreamer.tmux.topology();
    return { panes: t.panes };
  },
  view(s, data: Data) {
    return ui.screen(
      ui.table({
        key: "panes",
        title: "Panes",
        columns: ["id", "current_command"],
        rows: data.panes,
        onEnter: async (p: Dreamer.Pane) => {
          await dreamer.actions.submit({ action: { kind: { select_pane: { pane: p.id } } } });
          return { status: `selected %${p.id}` };   // merged into the state
        },
      }),
      { status: s.status },
    );
  },
});
```

- **`app({...})`**: `state` (the start), `load(ctx)` (the data; again on
  `ctx.reload()` and every `refresh` ms), `view(state, data, ctx)`,
  `onKey(key, ctx)`, `onEvent(topic, payload, ctx)`. A handler returns a
  part of the state to merge, or a promise of one.
- **`dreamer.*`**: one async function per API method the capabilities
  allow, named as in the API (`dreamer.tmux.topology()`,
  `dreamer.jobs.list({})`), or `dreamer.call(method, params)`. A refused
  call rejects with `dreamer.DreamerError` (`code`, `message`).
- **Types**: `types/dreamer.d.ts` (`dream app types DIR` writes it again
  after an update) declares every method's parameters and results
  (`Dreamer.Pane`, `Dreamer.JobRecord`, ...) and every builder.
- **Globals**: `setTimeout`, `setInterval`, `clearTimeout`,
  `clearInterval`, `console`, `fetch`, and the language's built-ins. No
  files or processes, and no way to load other code.
- **`fetch`** reaches only the hosts the manifest lists, with the
  `net.fetch` capability: `capabilities = ["net.fetch"]` and
  `[net] hosts = ["api.example.com", "localhost:8080"]` (a host alone
  means its scheme's port). Method, headers, a string body; the response
  has `status`, `ok`, `headers`, `text()`, `json()`. Anything else,
  a redirect to an unlisted host included, rejects with a `TypeError`.
  Each request may take 30 s and its body 8 MiB. For anything else, get
  data through `dreamer.*` (jobs, collectors, terminals).
- **Limits**: each entry into the app may run 250 ms; the heap is
  64 MiB. Errors show on the status line; the app keeps running.

## Components (`ui.*`)

Each takes an object with an optional `key` and `title`. Give every
node whose place can change a `key`, so the selection and scroll
position stay with it.

| Kind | Builders and their fields |
| --- | --- |
| Layout | `column`, `row`, `scroll`, `tabs` (`active`), `split` (`sizes`, `direction`): `children`, or `(children, fields)` |
| Data | `table` (`columns`, `rows`, `rowKey`, `selected`, `onSelect`, `onEnter`), `list` (`rows`, `field`, `rowKey`, `selected`, `onSelect`, `onEnter`), `log` (`lines`), `gauge` (`ratio`, `label`), `chart` (`values` for a sparkline; or `series` for a line chart with axes, with `x`, `xLabel`, `yLabel`, `yMin`, `yMax`, `legend`, `limit`) |
| Text | `text`, `markdown`, `code` (`language`), `diff`, `badge` (`tone`): `text`, or `(text, fields)` |
| Input | `button` (`label`, `onPress`), `input` (`label`, `value`, `placeholder`, `onChange`, `onEnter`, `onSubmit`), `select` (`label`, `options`, `value` or `selected`, `onChange`), `toggle` (`label`, `on`, `onChange`) |
| Status | `progress` (`ratio`, `label`), `status` (`items`: `{ text, tone }`), and `ui.screen(node, { status, focus, title })` for the status line |
| Embeds | `terminal` (`pane`: a number or `"%3"`), `image` (`src`), `web` (`src`): also `(pane or src, fields)` |

Tones are `neutral`, `accent`, `success`, `warning`, and `danger`. Tab
moves the focus between tables, lists, and controls; `q` (outside an
input) or Ctrl-c ends the app.

- **`terminal`** shows another pane's screen, live and read only. It
  needs `terminal.read` in `capabilities` and the pane in the grant
  (`all_panes = true` for a pane chosen at run time); otherwise the node
  shows `refused:` and why.
- **`image`** shows a PNG or JPEG from the package, by its path there
  (`img/logo.png`); not an absolute path and not `..`.
- **Web pages.** `web` shows a page drawn by the desktop: a file in the
  package's `web/` directory (`index.html` when `src` is empty), or an
  address on the app's origin or one of its `[web] allow` origins. A
  page from the package gets `window.dreamer.call(method, params)`,
  under the app's grant. A plain terminal shows only the page's
  address, and the text preview shows the node, not the page: preview
  as an image to see it. A whole app can be a page (a web app: `[web]`
  in `app.toml` and no `app.ts`); see "Web pages and web apps" in
  `docs/termapp.md`.
- **Pages in Rust.** For a view that moves a lot of data every frame (a
  simulation, a large plot, a canvas of its own), the page's program can
  be a Rust crate compiled to WebAssembly. `dream app new NAME --template
  web-rust` writes one: `app.toml` with `[build] builder = "rust-wasm"`,
  the crate in `wasm/`, and the page in `web/`. After each change to the
  crate run `dream app build DIR`; check, pack and install refuse a page
  that is not built or was built from older sources. The build needs
  Rust's `wasm32-unknown-unknown` target and the `wasm-bindgen` program
  at exactly the version of the `wasm-bindgen` crate in the crate's
  `Cargo.lock`. It installs neither, and prints the command for
  whichever is missing or differs (`rustup target add
  wasm32-unknown-unknown`, `cargo install wasm-bindgen-cli --version
  VERSION --locked`): tell the user that command rather than running it
  unasked. Dreamer's install script adds the target where rustup is
  installed, so usually only `wasm-bindgen` is missing;
  `DREAMER_WASM_BINDGEN` names one that is not on `PATH`.
  `examples/apps/particles` is a complete one. Call the API from Rust
  with the module the template writes into the crate
  (`wasm/src/dreamer.rs`: `dreamer::tmux::topology(&params).await`, one
  async function per method, under the app's grant); `dream app types
  DIR` writes it again after Dreamer is updated. For threads, add
  `isolated = true` under `[web]` and move the work to workers that
  share a `SharedArrayBuffer`, each with its own instance of the module,
  as the example does; `dream app check` then says, as advice, what
  isolation costs when the package also uses `web.allow` or a frame of
  another origin. A `.wasm` file is at most 16 MiB in a package. There
  are no fixtures and no text preview for such an app: preview it as an
  image. See "Pages in Rust: WebAssembly" in `docs/termapp.md`.

## Design

The user will look at this app every day. Make it clear at a glance and
quiet. `docs/app-design.md` in Dreamer's documentation is the full guide
(it follows Apple's Human Interface Guidelines); these are the rules
that matter most.

**Structure**

- Decide the one question the view answers, and put the answer at the
  top left, in words: a `status` row or one line of `text`. Detail goes
  under it.
- Draw the whole frame before any data: titles, empty tables, the
  status line. `load()` fills it.
- Group with `column`, `row`, and `title`. Never draw rules, boxes, or
  bullets with characters in `text`.
- At most six tabs and three split panes. A list beside the selected
  item's detail (`split`) beats one wide table.
- It must read well at 80x24 and in a quarter of the screen. Drop a
  column before you let one truncate.

**Which component**

| The reader wants to | Use |
| --- | --- |
| Know one state at a glance | `status` items or a `badge`, as a word |
| Read one number against its limit | `gauge` (a level), `progress` (work under way) |
| See a trend, or compare a few series over time | `chart` with `series` |
| Compare items across a few fields, or pick one | `table` |
| Pick one of many by name | `list`, often in a `split` with its detail |
| Choose one of a few settings | `select`; on or off is a `toggle` |
| Follow output as it arrives | `log`, or `terminal` for a pane |
| Read prose or a structured result | `markdown` |

Each builder in `types/dreamer.d.ts` says what it is for. If no
component does what the app needs, say so; do not imitate one with
characters.

**Wording and tone**

- Titles, tab names, and button labels are in title case with no full
  stop. Buttons are verbs (`Restart`, `Open Log`), never `OK` or
  `Submit`. A toggle's label names what is on.
- Numbers carry a unit and a sensible precision: `0.5792`, `3m 12s`,
  `18.2 of 24 GB`.
- An app has no colours of its own, only the five tones. Most of the
  screen is `neutral`; a tone marks the one thing that needs the eye and
  always comes with its word (`failed`, not a red dot). One tone means
  one thing in the app.

**Every state**

- Loading says what is loading (`Reading 3 runs…`), not `Loading…`.
- Empty says what would be here and how to get it.
- Failed says what happened and what to do, where the problem is, and
  keeps showing the last good data. Never `Error` alone or a stack
  trace.
- Add fixtures for the empty and the failed view, not only the full
  one, with values of realistic length.

**Charts**

- A chart is for a shape. Exact values go in a table, one number in a
  gauge.
- Every line chart has a `title` and a `yLabel` with the unit, named
  series, and at most four of them. Fix `yMin` and `yMax` when the
  bounds mean something (0 to 100%).

**Keys and actions**

- Everything works from the keyboard. Tab, Left, Right, Up, Down, Enter,
  and `q` keep their meaning. Add a plain letter only for what is done
  often, and name the keys on the status line (`Enter open · r refresh ·
  q quit`).
- One or two buttons a view. An action that cannot be undone asks
  first, naming the thing, with the verb and `Cancel`.

**The check's advice.** `app_check` returns `advice` beside `problems`:
design rules the first view breaks, each with its node's key (a chart
with no title, an unlabelled input, a button called `OK`, a tone with no
word, too many tabs). Advice does not fail the check. Follow each one
unless the user asked for otherwise, and check again.

**Changing an app.** For "add a chart" or "rename this", edit what
changes and leave the rest; do not write the app again. Keep every
`key`, state field, and fixture as it was: selection, scroll, and input
values stay with their keys.

**Leave the screen as you found it.** Keep the app to its one window.
A command you run with `terminal_run` closes its window when it ends;
close any window you kept open (`layout_close`; in pi, `layout` with
the action `close`) when you are done, and
never leave one behind for each build.

## Window apps and pinned apps

An app can be more than one pane. Both of these run the app once, as an
*instance* the daemon supervises, and show its *views* in panes.

**Views.** Give `app()` a `views` object beside `view`: each is a
function like `view`, and all share one state. The unnamed view is
`main`. Preview one with `dream app preview DIR --text --view NAME`.

**A window app** opens a whole tmux window. Add `window.yaml` to the
package, in the layout grammar of a workspace file: a pane is one of
the app's views (`view: NAME`) or a real terminal, which may have a
`role:`.

```yaml
name: training
layout:
  split: horizontal
  panes:
    - view: main
      size: 30%
    - split: vertical
      panes:
        - view: charts
        - role: train        # a terminal the app finds by this name
          run: ""            # the user's shell
```

- `dream app new NAME --template window` writes a working one.
- In `app.ts`, `app.panes()` gives the terminals by role, such as
  `{ train: "%12" }`. It is empty in a preview or a test, so guard for
  `undefined`.
- The app's grant covers exactly the terminals its window declares. It
  may show one (`ui.terminal({ pane })`, with `terminal.read`), or read
  what it prints through a collector on that pane (`collect.create`
  with `from: { panes: [n] }`, then `collect.query` with the same
  `panes`).
- `dream app check DIR` validates `window.yaml` and names the line of a
  mistake. After `dream app install DIR --dev`, `dream app launch NAME`
  opens the window.
- Launch it again after every install: the app keeps to one window. The
  same command starts the app again in that window with the new code,
  and the window's terminals keep running. Only a changed `window.yaml`
  replaces the window, which closes its terminals. Do not pass `--new`
  while developing: it opens another window each time.
- `single: true` in `window.yaml` keeps the app to one window even with
  `--new`, which then selects the open one; `pinned: false` keeps pinned
  panes out of the window.

**A pinned app** sits at a side of every new window. Pinning is the
user's setting, in `dreamer.yaml`; say what to add rather than editing
it unasked:

```yaml
pinned:
  - app: NAME          # an installed pane app, or one that ships with Dreamer
    view: main         # optional
    side: right        # left, right, top, bottom
    size: 25%          # or a number of cells
```

`dream pin list` shows the pins and why one adds no panes; `dream config
check` validates them. A window app cannot be pinned.

**Instances by hand.** `dream app start NAME` runs an installed app with
no pane, `dream app view INSTANCE [VIEW]` shows a view in a pane,
`dream app ps` lists them, and `dream app stop INSTANCE` ends one.

Examples to read in the source tree: `examples/apps/train-monitor` (a
window app that charts a loss from its shell), `examples/apps/charts`
(a line chart with two series beside a sparkline), and
`examples/apps/usage` (made to be pinned).

## Versions and the environment

Every install records a version in the local registry
(`dream app versions ID`), and Dreamer saves the app's package in the
user's environment by itself when the configuration directory is
versioned (`dream env`). So:

- Raise `version` in `app.toml` for each change you install, or install
  with `--dev` while iterating: the same id and version with other
  files is refused.
- To undo an install, `dream app rollback NAME` (or `NAME VERSION`).
  Do not delete folders under `apps/`.
- Do not run `dream env publish`, `dream env push` or `git push` for
  the user's configuration directory unless they ask.
- `dream app publish ID` only runs checks and sends nothing: publishing
  apps to a registry is not available yet. Do not tell the user their
  app was published.

## Finding an app instead of building one

Before building, see whether one exists: `dream app search WORDS`
(`app_search` in `dream mcp`) lists the apps of the user's app
repositories. Each row has the id, the version, the tier, the kind and
the repository it is from.

- `official` is from Dreamer's own repository. `reviewed` and `listed`
  are from the app registry the user reads: `reviewed` was looked at by
  its maintainers, `listed` only passed its checks. `unlisted` is from a
  repository the user added, which nobody has looked at for them.
- Tell the user an app's id, its tier and its origin before proposing to
  install it, never the title alone: titles are free text.
- `dream app install ID` fetches it and lists what it asks for; without
  a terminal it stops there unless it has `--yes`. Show the user that
  list and let them decide. Do not pass `--yes` for an `unlisted` app,
  or one of kind `process`, unless the user said to install it.
- Adding a repository (`dream app repo add URL`) is the user's choice:
  propose it, do not do it unasked. `dream app repo list` shows the
  repositories, `dream app repo update` fetches them again, and `dream
  app repo remove NAME` stops looking in one.
- An app also installs straight from a git repository: `dream app
  install URL[#REF] [--app NAME]`. The same care applies as for an
  `unlisted` app.
- `dream app update [NAME...] [--dry-run]` brings apps installed from
  repositories to their newest versions; show the user the `--dry-run`
  list first. `dream app list` shows what is installed.
- `dream app verify ID` makes a report on an app before it is installed:
  what code checks found, and what an agent on the user's own Claude
  Code or Codex login found reading its files. The install question
  shows it. Pass its findings on as they are, and never tell the user a
  report means an app is safe: it says what was looked at and what was
  found. It uses the user's login, so run it when they ask for it.

## Rules

- **Least grant.** Ask for the fewest capabilities that do the job. Add
  `all_panes = true` only to read other panes or hear their events.
- **Real methods only.** The check names any that are not.
- **Never** put secrets, tokens, or shell snippets in a package, and
  never edit the user's tmux or SSH configuration.
- **Uninstall** with `dream app remove NAME`, never by deleting its
  directory under `apps/`. A running installed app reloads when its
  files change; a version that does not check leaves the running one in
  place.
