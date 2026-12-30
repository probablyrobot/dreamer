# Filters

Use a filter when a line of output deserves attention as soon as it
appears. Highlight a warning, tell an app a build is ready, or record
a match as an [event](events.md). If you want to query a history of
matches, start with a [collector](collectors.md).

Filters observe the terminal stream without changing the original
output or the daemon's mirror. A rule can also trigger a separate
action, including sending a fixed command to a pane. Review the
pattern, its target, and the grant before enabling that behavior.

## A first filter

This filter highlights every line that contains `error`, in any case, on
every pane. `dream rpc` sends a JSON-RPC request, one object per line, to
the daemon ([cli.md](cli.md#json-rpc)):

```sh
echo '{"jsonrpc":"2.0","id":1,"method":"filters.install","params":{"name":"errors","every_pane":true,"pattern":"error","literal":true,"ignore_case":true,"decorate":"highlight","grant":{"methods":["taps.subscribe"],"all_panes":true}}}' | dream rpc
```

List it, and remove it, the same way:

```sh
echo '{"jsonrpc":"2.0","id":1,"method":"filters.list"}' | dream rpc
echo '{"jsonrpc":"2.0","id":1,"method":"filters.remove","params":{"name":"errors"}}' | dream rpc
```

There is no `dream` subcommand for filters. Agents install them with the
`watch_lines`, `list_filters`, and `stop_filter` tools ([mcp.md](mcp.md)),
and a [filter pane](termapp.md#filter-panes) turns a description into
filters for you.

A filter is a [text tap](taps.md), a match stage (the same patterns as
`terminal.query`: linear-time regular expressions or plain text,
size-limited), and outputs.

## Installing

`filters.install` takes the fields below. The user's own clients may
install any filter; an app or a script may install a narrower kind
([Filters an app installs](#filters-an-app-installs)).

A filter lives in the daemon's memory: it keeps running when whoever
installed it disconnects, and it is gone when the daemon restarts.
Install it again after a restart, or
[declare it](#filters-that-start-with-the-daemon) so the daemon does.

The fields:

| Field | Meaning |
| --- | --- |
| `name` | Unique: letters, digits, `-`, `_`, or `.`. The filter's sender identity is `filter:<name>` |
| `panes` or `every_pane` | What it watches |
| `pattern`, `literal`, `literals`, `ignore_case` | What it matches, as in [taps.md](taps.md#queries) |
| `topic` | Publish each matched line on this topic: the derived stream ([messages.md](messages.md)) |
| `recipient` | Send each matched line to this instance |
| `event` | Record each match as a `filters.matched` event; [scripts](scripts.md) receive these with `on_event` |
| `input` | `{ pane, text }`: type this fixed text into this pane on each match. The matched text is never typed |
| `decorate`, `badge` | Mark each matched line (`highlight`, `dim`, `fold`, or `badge` with its text); see [Decorations](#decorations) |
| `grant` | What the filter itself may do: `taps.subscribe` for its panes, `messages.publish` for `topic`/`recipient`, `terminal.input` and the pane for `input` |
| `per_second` | Matches acted on per second (default 20); more are counted as `dropped` |
| `breaker` | Triggers allowed in any 10 s (default 50); see [Loops](#loops) |

The grant is checked when the filter is installed and again on every call
it makes, like any connection's. `filters.list` shows each filter's state
and counts, and `filters.pause`, `filters.resume`, and `filters.remove` (the
user only) control it.

## Filters that start with the daemon

Declare a filter's definition file in `startup.yaml`, in the
configuration directory (`dream config-dir`), and the daemon installs it
by itself:

```yaml
filters:
  - file: filters/build-errors.yaml   # under filters/, in the configuration directory
```

The file holds the fields of [Installing](#installing), as YAML:

```yaml
name: build-errors
every_pane: true
pattern: '^error(\[E\d+\])?:'
topic: build.errors
grant:
  methods: [taps.subscribe, messages.publish]
  all_panes: true
```

The daemon reads `startup.yaml` when it starts, and again whenever it or
a file under `filters/` changes:

| You change | The daemon |
| --- | --- |
| Add an entry | Installs the filter |
| A definition | Removes the filter and installs it from the new definition. Its counts start again |
| Remove an entry | Removes the filter |
| Break a definition, or `startup.yaml` itself | Nothing: what runs keeps running until the file reads again |

Whatever could not be applied as written is shown by `dream filters`, in
lines that start `startup.yaml:`, and by `dream config check`.

A declared filter is your own, like one your client installs: it may do
whatever its `grant` says, and no app may pause or remove it.

- **A paused or tripped declared filter** stays so while its definition
  is unchanged. It runs again when you resume it, when its definition
  changes, or when the daemon restarts.
- **Removing one by hand** (`dream filters remove NAME`) lasts until
  `startup.yaml` or a definition next changes, or the daemon restarts;
  the command says so. To keep it away, remove its entry.
- **A filter of the same name installed by hand** with another
  definition is left alone, and `dream filters` says the declared one
  waits for it to be removed.
- **Pane numbers** (`panes`, `input.pane`, the grant's `panes`) differ
  on every machine, so `dream config check` notes a declared definition
  that uses them. `every_pane` and `all_panes` travel.

`dream filters` lists the filters that are installed, each with its
state, counts, and `(declared)` when it is. To declare one that was
installed by hand:

```sh
dream filters save build-errors
```

It writes the filter's definition to `filters/build-errors.yaml` and adds
the entry to `startup.yaml`, keeping every line that was in the file. The
filter is not installed again. A file of that name that holds something
else is never overwritten.

`startup.yaml` and `filters/` are part of your
[versioned environment](settings.md#the-environment).

Only filters are declared this way. A tap belongs to the connection that
subscribed, and a filter's matcher, triggers and outputs are parts of its
definition, so they are declared with it.

## Filters an app installs

A [filter pane](termapp.md#filter-panes) installs filters itself. An app
may call the `filters.*` methods only with `filters.manage` in its grant
(a grant entry, not a method) and content read (`terminal.query`,
`terminal.read`, or `taps.subscribe`). Its filters only read:

- they watch panes within the app's own (`every_pane` needs the app to
  have `all_panes`), with a grant of at most `taps.subscribe` on them;
- they may record events (`event`) and decorate, but not publish, send,
  or type (`topic`, `recipient`, and `input` are refused);
- they end with the app's grant, if it expires.

An app pauses, resumes, and removes only filters an app installed within
its own panes, never one the user installed, and `filters.list` shows it
only those. A filter keeps running after the app quits; the user removes
it with `filters.remove`.

A [script](scripts.md) is under the same rule: one whose grant lists
`filters.manage` and a content-read method installs filters this way,
with `dreamer.filters.install`.

## Loops

A filter whose output produces its own match would run forever. Three
things stop that, whether the filter types the input itself or a
[script](scripts.md) does in answer to its `filters.matched` events:

- **Its own input is not matched.** Lines that contain the text the filter
  typed, within 5 s, are skipped (`skipped_own`): the shell echoing its
  command does not count.
- **Rate.** At most `per_second` matches are acted on.
- **Circuit breaker.** Triggers (publish, send, type) beyond `breaker` in any
  10 s trip the filter. It stops, its state becomes `tripped` with the
  reason, a `filters.tripped` event is recorded, and it stays stopped until
  `filters.resume`.

Text or a paste a script types while its `on_event` handles one of the
filter's `filters.matched` events counts as the filter's own: its echo is
skipped, and each one is a trigger for the breaker. Recording events on
their own is not a trigger, so a filter pane watching a busy log is not
tripped by it.

Messages a filter sends also carry the broker's causal depth limit
([messages.md](messages.md#loops-and-limits)).

## Decorations

A filter with `decorate` marks the lines it matches. A decoration is data
for clients to draw over the terminal, never part of the terminal stream:
what the program wrote and what tmux shows stay unchanged, and hiding or
folding a line is a local presentation choice.

`decorations.list` returns a pane's marks. Each names its line by `row`,
counted from the top of the pane's history, with the line's `text`, the
pane `generation`, and its width (`cols`), plus the style, badge, and
filter. A mark is valid only while all of these still hold:

- a respawn (new generation) or a resize (the text reflows) drops all of a
  pane's marks;
- a line that left the history, or moved because the history is at its
  limit, is dropped when the marks are next listed.

A mark can be made just before the mirror applies its line. Such a mark
is not listed yet, and is not dropped: `decorations.list` waits up to 3 s
for the mirror to reach it.

Each pane keeps at most 500 marks; the oldest go first. A
`decorations.changed` event (with the `pane`) says when to list again.
Listing a pane needs it in the grant. The desktop draws them over the
grid and can switch them off per pane; see
[desktop.md](desktop.md#decorations).
