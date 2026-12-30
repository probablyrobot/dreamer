# Designing apps

A good workbench lets you glance up from a terminal, find the answer,
and get back to the thought you were having. Design for that glance.
A second person should be able to open the same app tomorrow and tell
what it knows, how fresh the data is, and what they can do next.

Use [the component reference](termapp.md) while you build and
[the production guide](apps.md#from-an-experiment-to-production) before
you share a tool people will depend on.

The rules follow Apple's
[Human Interface Guidelines](https://developer.apple.com/design/human-interface-guidelines/),
applied to what a Dreamer app can do, and the
[Command Line Interface Guidelines](https://clig.dev/) for what is
particular to a terminal. Each section names the pages it draws on.

`dream app check` reports the rules it can see as `advice`
([below](#what-the-check-reports)). The rest need your eye: preview the
app as text at 80x24 and at the size it will run at, and as an image
when a Dreamer window is open.

## Start from the one question

Start with a decision someone needs to make. A person watching a build
wants to know whether to keep waiting. If it failed, they need the first
useful error and a way to reach the source.

A single pane can answer both questions. In a whole window, give each
view a job. In the [training monitor](build-an-environment.md) the chart
shows a trend, the table compares runs, and the log supplies exact
values. The shell is still there when it's time to try again.

- **One purpose per view.** If a second question appears, give it a tab
  or a second view rather than more rows in the first.
- **Only what is needed.** Leave out a number nobody acts on. Simple is
  not the same as bare: keep what answers the question, with its unit.
- **The same thing looks the same everywhere.** Once a tone, a label, or
  a key means something in the app, it means that in every view.
- **Nothing is final without a way back.** Prefer actions that can be
  undone; ask before one that cannot ([Actions](#actions)).

From: [Design principles](https://developer.apple.com/design/human-interface-guidelines/design-principles).

## Layout

- **Most important first.** Put the answer at the top left: a `status`
  row or one line of `text` that says the state in words, then the
  detail under it.
- **Group with structure, not decoration.** Related things share a
  `column` or `row`; a `title` names a group. Do not draw rules or boxes
  with characters in `text`: a titled node already gets its border in a
  terminal and its heading in the desktop.
- **Align for scanning.** Numbers that are compared go in a `table`
  column, not in sentences.
- **Disclose by steps.** A list on one side and the selected item's
  detail on the other (`split`) beats one long table with every field.
- **A narrow pane shows less, not something else.** The same view must
  work at 80x24 and in a quarter of the screen. Check both; drop columns
  before you let them truncate.
- **At most six tabs**, each a single word where possible, each
  self-contained. Do not hide a tab that has nothing to show: say why it
  is empty.
- **A split has at most three panes** and keeps the selection shown in
  the pane that leads to the detail.
- **Keep controls and the key state out of the last rows** of a long
  `scroll`: what is below the fold is not seen.

From: [Layout](https://developer.apple.com/design/human-interface-guidelines/layout),
[Tab views](https://developer.apple.com/design/human-interface-guidelines/tab-views),
[Split views](https://developer.apple.com/design/human-interface-guidelines/split-views),
[Sidebars](https://developer.apple.com/design/human-interface-guidelines/sidebars).

## Text and wording

A pane has one typeface and one size, so hierarchy comes from placement,
titles, and tone, never from capitals or rows of symbols.

- **Titles, tab names, column headings, and button labels** use title
  case, with no full stop: `Loss`, `Learning Rate`, `Open Run`. Use one
  style for each kind of element throughout the app.
- **Column headings are nouns**, short, with the unit in the heading
  (`Speed (it/s)`), not in every cell.
- **Buttons are verbs** that say what happens: `Restart`, `Open Log`.
  Not `OK`, `Yes`, or `Submit`. A label ends in `…` when pressing it
  asks for more before it acts.
- **A toggle's label names what is on** (`Smooth Lines`), not the action
  (`Enable smoothing`).
- **Sentences are plain and short**, without "we", and without filler
  such as "oops" or "please".
- **Do not truncate what matters.** Shorten the wording, drop a column,
  or put the long value in the detail pane. When a path or an id must be
  cut, keep both ends (`run-2026…a41f`).
- **Numbers carry a unit and a sensible precision**: `0.5792`, not
  `0.57921834`; `3m 12s`, not `192.4318`.

From: [Writing](https://developer.apple.com/design/human-interface-guidelines/writing),
[Typography](https://developer.apple.com/design/human-interface-guidelines/typography),
[Lists and tables](https://developer.apple.com/design/human-interface-guidelines/lists-and-tables).

## Colour

An app has no colours of its own. It has five tones (`neutral`,
`accent`, `success`, `warning`, `danger`), which the desktop and the
terminal draw from the user's one scheme, in light and dark. That keeps
every app in step with the rest of the screen, and it is why an app
never writes escape sequences or colour values into its text.

- **A tone has one meaning in the app.** `danger` is "failed", not also
  "selected" or "important".
- **Never tone alone.** Every state also has its word or sign: a
  `badge` reads `failed`, not a red dot. The app must read the same with
  colour off (`NO_COLOR`, a monochrome terminal) and for someone who
  cannot tell red from green.
- **Most of the screen is `neutral`.** Tone is for what needs the eye:
  the one failed row, the one running job. `accent` marks the single
  thing the view is about. When everything is toned, nothing stands out.
- **`warning` and `danger` are for the user's attention**, not for
  emphasis or for a number that is merely large.
- **In a web page inside an app** (`ui.web`), follow the scheme with
  `prefers-color-scheme`, keep text at a contrast of at least 4.5:1
  against its background (3:1 for large or bold text), and do not offer
  a theme switch of the app's own.

From: [Color](https://developer.apple.com/design/human-interface-guidelines/color),
[Dark Mode](https://developer.apple.com/design/human-interface-guidelines/dark-mode),
[Accessibility](https://developer.apple.com/design/human-interface-guidelines/accessibility),
[NO_COLOR](https://no-color.org/).

## State: loading, empty, failed

Each view has four states. Design all four; previews and tests show only
the one in the fixtures unless you add the others.

- **Loading.** Show the frame of the view at once with what is known,
  and fill it as data arrives. Say what is loading (`Reading 3 runs…`),
  not `Loading…`. Keep the rest of the app usable meanwhile.
- **Progress.** Use `progress` or `gauge` with a real ratio when the
  amount is known, and a line of text that changes when it is not. Do
  not switch between the two for the same task, and do not show a ratio
  you made up.
- **Empty.** Say what would be here and what to do to get it (`No runs
  yet. Start one with "train.py" in the shell beside.`). An empty table
  with only its headings looks broken.
- **Failed.** Put the message where the problem is, in words the user
  can act on: what happened, then what to do. `Cannot reach
  grumpy:4780. Check the address in Settings.`, never `Error` or a
  stack trace. Keep showing the last good data, marked with its age.
- **Stale.** A live view says when it was last right (`updated 12s
  ago`) once it stops being so.
- **Status goes near what it describes**, quietly. The status line is
  for the result of the last action and for the keys; it is not a log.
  Confirm only what was significant: `Restarted run 4`, not `Refreshed`.

From: [Loading](https://developer.apple.com/design/human-interface-guidelines/loading),
[Progress indicators](https://developer.apple.com/design/human-interface-guidelines/progress-indicators),
[Feedback](https://developer.apple.com/design/human-interface-guidelines/feedback),
[Writing](https://developer.apple.com/design/human-interface-guidelines/writing),
and clig.dev on errors and robustness.

## Charts, gauges, and tables

- **A chart is for a shape** (a trend, a comparison, a spike). For exact
  values, use a table; for one number, use `text` or a `gauge`.
- **Give every chart a `title`** and name its axes (`xLabel`,
  `yLabel`), with the unit in the label. A line of `text` above it that
  says the point (`Loss fell 12% in the last 100 steps`) is worth more
  than the chart alone, and is what a reader of the plain terminal gets
  first.
- **One chart, one question.** At most four series; series with
  different units get charts of their own. Charts that answer the same
  kind of question look the same.
- **Fix the range when the bounds mean something** (`yMin: 0, yMax: 1`
  for a ratio); let it follow the data otherwise. Name the series
  (`legend`) whenever there is more than one: they must be told apart
  without colour.
- **A gauge shows its value and what full means**: `label: "GPU memory
  18.2 of 24 GB"`, not `76%` alone.
- **A table has as many columns as fit**, the identifying one first,
  numbers together. Keep rows to one line. Sort by what the user is
  looking for, newest or worst first, and keep the selected row selected
  across a refresh (`rowKey`).

From: [Charting data](https://developer.apple.com/design/human-interface-guidelines/charting-data),
[Charts](https://developer.apple.com/design/human-interface-guidelines/charts),
[Gauges](https://developer.apple.com/design/human-interface-guidelines/gauges),
[Lists and tables](https://developer.apple.com/design/human-interface-guidelines/lists-and-tables).

## Input

- **Do not ask for what you can find out.** Fill in the default; read
  the pane, the directory, or the last value instead of asking.
- **Choices before typing.** A `select` or a `list` for a known set; an
  `input` only for free text.
- **Every `input` has a `label`.** The `placeholder` shows the form of
  the answer (`https://host:port`), and is not the label.
- **Say what is wrong at the field**, as soon as it can be known, and
  how to put it right.
- **Fields stack in a `column`**, in the order they are filled in, which
  is also the order Tab visits them.

From: [Entering data](https://developer.apple.com/design/human-interface-guidelines/entering-data),
[Text fields](https://developer.apple.com/design/human-interface-guidelines/text-fields).

## Actions

- **One or two buttons per view**, the usual one first. More than that
  belongs in keys or in a `select`.
- **An action that cannot be undone asks first**, in a sentence that
  names the thing (`Delete run 4 and its checkpoints?`), with a button
  that repeats the verb (`Delete`) and a `Cancel`. Enter never confirms
  it by default.
- **Do not ask about what is expected or can be undone.** A question
  every time is one nobody reads.
- **When an action is not possible, say why** on the status line
  instead of doing nothing.

From: [Buttons](https://developer.apple.com/design/human-interface-guidelines/buttons),
[Alerts](https://developer.apple.com/design/human-interface-guidelines/alerts),
[Feedback](https://developer.apple.com/design/human-interface-guidelines/feedback).

## Keys

Everything an app does must be reachable from the keyboard: a pane may
be shown in a plain terminal with no pointer.

- **The runtime's keys stay the runtime's**: Tab moves the focus, Left
  and Right switch tabs, Up and Down move a selection, Enter acts on it, `q` or Ctrl-c ends the app. Do not give them other
  meanings.
- **Add keys only for what is done often**, one plain letter each, the
  letter of the verb (`r` refresh, `o` open). No Ctrl, Alt, or chords:
  tmux and the terminal use them.
- **Show the keys.** The status line names the ones that matter in this
  view (`Enter open · r refresh · q quit`). A key nobody can discover
  does not exist.

From: [Keyboards](https://developer.apple.com/design/human-interface-guidelines/keyboards),
[Accessibility](https://developer.apple.com/design/human-interface-guidelines/accessibility),
and GNOME's [keyboard guidelines](https://developer.gnome.org/hig/guidelines/keyboard.html).

## Windows

A window app or a build must leave the user's windows as it found them.

- **One window per app.** Launch again into the same window; do not
  open another for each change.
- **Close what you opened.** A window or pane made to run a build, a
  test, or a preview goes when its work is done.
- **A terminal in the app's window is the user's**, even when the app
  reads it. Show it; do not type into it unasked.

## Which component

Pick the component by what the reader has to do with the data. The same
table is in the types every package gets (`types/dreamer.d.ts`), beside
each builder.

| The reader wants to | Use | Not |
| --- | --- | --- |
| Know one state at a glance | `status` items or a `badge`, in words | A table of one row |
| Read one number with its limit | `gauge` (a level) or `progress` (work done) | A chart |
| See a trend or compare a few series over time | `chart` with `series` | A table of every sample |
| See the recent shape of one value in a row of others | `chart` with `values` (a sparkline) | A full chart for each |
| Compare items across several fields, or pick one | `table` | Aligned `text` |
| Pick one of many by name | `list` | A `select` of fifty options |
| Choose one of a few settings | `select` | A row of buttons |
| Switch one thing on or off | `toggle` | A `select` of Yes and No |
| Follow output as it arrives | `log`, or `terminal` for a pane | `text` rewritten each time |
| Read prose, or a result with structure | `markdown` | `text` with symbols for bullets |
| Look at a list and one item's detail together | `split` of a `list` and the detail | A wide table |
| Move between different questions | `tabs` | One long `scroll` |

## Generated apps

Most Dreamer apps are written by an agent from a sentence. These rules
are for the agent, and for anyone reviewing what it made. They follow
how [OpenUI](https://github.com/thesysdev/openui) makes model-written
interfaces reliable: a small set of components with one clear use each,
instructions generated from that set, examples that are known to work,
and a check whose findings go straight back to the writer.

- **The components are the vocabulary.** Build from `ui.*` as declared
  in `types/dreamer.d.ts`; do not imitate a missing component with
  characters in `text`. If the app needs something no component does,
  say so instead.
- **Structure first.** Write `view` so the whole frame is there before
  any data: titles, empty tables, the status line. `load()` fills it.
  The first screen then appears at once and never jumps.
- **Start from a pattern that is known to work** ([below](#patterns)),
  then change it. An example written from memory is the usual source of
  a wrong property.
- **Let the check write the corrections.** Run `dream app check` after
  every edit and fix what it names, problems first, then advice. Do not
  guess at a fix it did not ask for.
- **Change, do not regenerate.** For a request such as "add a chart",
  edit the part that changes and leave the rest. Keep every `key`, state
  field, and fixture name as it was: the selection, the scroll position,
  and the values of inputs stay with their keys, and the tests keep
  meaning what they meant.
- **Sample data is part of the app.** `fixtures/load.json` has realistic
  values at realistic lengths, including the longest name and the
  largest number the view must hold, and a second fixture for the empty
  and the failed state.
- **Leave the user's screen as you found it.** One window for the app,
  launched again into the same place after each install; nothing left
  open from a build or a test.

## Patterns

Two templates are the patterns to start from. `dream app new` writes
each as a working package, and Dreamer's own tests create, check,
preview, and test them, so they never go stale.

| Pattern | Start with | What it shows of this guide |
| --- | --- | --- |
| A monitor | `dream app new NAME --template monitor` | The state in words first, levels with their limits, a titled chart with a fixed range and a named axis; a frame before the data; what it says when it has none; the last good reading kept when one fails |
| A browser | `dream app new NAME --template browse` | Choices before typing, a list beside its detail, a selection that survives a refresh and a filter, an empty state that says the way out, the keys on the status line |

For a table that acts on a row, a form, a chat, or a whole window, start
from `table`, `form`, `chat`, or `window`
([termapp.md](termapp.md#starting-from-a-template)).

## Before you install

1. Preview as text at `80x24` and at the size it will run at. Nothing
   important is cut, and nothing wraps.
2. Read it with the colours ignored. Every state still says what it is.
3. The fixtures cover a full view, an empty one, and a failed one.
4. Use it with the keyboard only: Tab reaches every control, and the
   status line names the keys.
5. Preview as an image when a Dreamer window is open, and look at it as
   the user will.
6. `dream app check` reports no `advice` you have not decided to keep.

## What the check reports

`dream app check` draws the app's first view from its fixtures and
prints design `advice` under its result; `--json` has the same as
`advice`, a list of `node` (the node's key) and `message`. Advice does
not fail the check, and an app with advice still installs: it is there
to be read, and followed unless there is a reason not to.

```text
$ dream app check runs
ok: local.runs 0.1.0 (Runs); needs jobs.list
advice: `loss`: a chart with no `title`; say what it shows
advice: `go`: the button `OK` does not say what it does; label it with the verb
```

| Advice | The rule |
| --- | --- |
| More than six tabs, or a tab with no `title` | [Layout](#layout) |
| A split of more than three panes | [Layout](#layout) |
| A table of more than eight columns | [Charts, gauges, and tables](#charts-gauges-and-tables) |
| A line chart with no `title` or no `yLabel`, with more than four series, or with several series that are not named | [Charts, gauges, and tables](#charts-gauges-and-tables) |
| A gauge or a progress bar with no `label` | [Charts, gauges, and tables](#charts-gauges-and-tables) |
| An input or a select with no `label`; a select of more than twelve options | [Input](#input) |
| More than three buttons in a view; a button labelled `OK`, `Yes`, `Submit`, and the like, or ending in a full stop | [Actions](#actions), [Text and wording](#text-and-wording) |
| A badge or a status item that shows a tone with no word | [Colour](#colour) |
| Text holding an escape sequence, or a rule drawn with characters | [Colour](#colour), [Layout](#layout) |
| Text that is only `Loading…` or `Error` | [State](#state-loading-empty-failed) |
| A title that starts in lower case | [Text and wording](#text-and-wording) |

The check sees one view, as the fixtures draw it. It cannot see whether
the wording is clear, whether the empty and failed states exist, or
whether the view fits a narrow pane: those are yours to look at
([Before you install](#before-you-install)).
