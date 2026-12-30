# Scripts

A script can connect pieces of the workbench that already exist. When
a window opens, publish a [message](messages.md). When a
[filter](filters.md) spots a warning, react to the match. A script runs
in the daemon and needs no pane of its own.

Dreamer runs scripts in a [Luau](https://luau.org) sandbox. The same
sandbox runs [Luau modules](termapp.md#modules) in pane apps. Use a
[TypeScript app](apps.md) to build a new interactive view, or a
[supervised extension](extensions.md) for work that needs direct access
to files, the network, or other programs.

## A first script

Save this as `watcher.luau`. It publishes the kind of each tmux event on
the topic `watch.seen` ([messages.md](messages.md)):

```lua
function on_event(event)
  dreamer.messages.publish({
    topic = "watch.seen",
    payload = base64.encode(event.kind),
  })
end
```

Load it with the methods it may call and the events it receives.
`--all-panes` is needed here because events reach a script only for panes
in its grant, and tmux layout events are about no single pane:

```sh
dream scripts check watcher.luau    # compile only; prints "ok"
dream scripts load watcher watcher.luau \
    --method events.subscribe --method messages.publish --all-panes --event tmux
dream scripts                       # list: state, events handled, errors
dream scripts reload watcher watcher.luau
dream scripts stop watcher
```

`dream scripts load` takes these options:

| Option | Meaning |
| --- | --- |
| `--method M` | A method the script may call; repeat it for more |
| `--pane %N` | A pane the script may read or act on; repeat it for more |
| `--all-panes` | Every pane, and events about no pane |
| `--event KIND` | An event kind prefix to receive (see [events.md](events.md)); repeat it for more. Needs `events.subscribe` among the methods |
| `--call-ms N` | The running-time budget of each call into the script, in milliseconds |

A script's name is letters, digits, `-`, `_`, or `.`. A script loaded
this way lasts until it is stopped or the daemon stops; it is not loaded
again when the daemon restarts. To have one start with the daemon,
declare it.

## Scripts that start with the daemon

`startup.yaml` in the configuration directory (`dream config-dir`) lists
the scripts the daemon loads by itself:

```yaml
scripts:
  - name: build-bell
    file: scripts/build-bell.luau     # under scripts/, in the configuration directory
    methods: [events.subscribe, messages.publish]
    events: [actions.outcome]
    all_panes: true
    call_ms: 20
```

An entry takes what `dream scripts load` takes as options:

| Key | Meaning |
| --- | --- |
| `name` | The script's name |
| `file` | Its file: a path under `scripts/`, relative to the configuration directory. No `..`, and no absolute path |
| `methods` | The methods it may call |
| `panes` | Panes it may read or act on, by number. Pane numbers differ on every machine, so `dream config check` notes them; `all_panes` travels |
| `all_panes` | Every pane, and events about no pane |
| `events` | Event kind prefixes to receive. Needs `events.subscribe` among the methods |
| `call_ms` | The running-time budget of each call into the script |

The daemon reads the file when it starts, and again whenever it or a
file under `scripts/` changes. No command is needed:

| You change | The daemon |
| --- | --- |
| Add an entry | Loads the script |
| A script's file | Reloads it. If the new version does not compile, the one that was running keeps running |
| An entry's options | Stops the script and loads it anew, with the new grant, events or limit. If its file does not compile, the one that was running keeps running |
| Remove an entry | Stops the script |
| Break `startup.yaml` itself | Nothing: what runs keeps running until the file reads again |

Whatever could not be applied as written is shown by `dream scripts`, in
lines that start `startup.yaml:`, and by `dream config check`, which
also compiles each declared script.

A declared script runs in the same sandbox, with the same kind of grant
and the same budgets, as one loaded by hand. `dream scripts` marks it
`(declared)`.

- **Stopping one by hand** (`dream scripts stop NAME`) lasts until
  `startup.yaml` or a script's file next changes, or the daemon restarts;
  the command says so. To keep it stopped, remove its entry.
- **A script of the same name loaded by hand** is left alone, and
  `dream scripts` says the declared one waits for it to be stopped.

To declare a script you loaded by hand and are happy with:

```sh
dream scripts save build-bell
```

It writes the source that is running to `scripts/build-bell.luau`, adds
the entry to `startup.yaml` with the options the script was loaded with,
and keeps every line that was in the file. The running script is not
restarted: it is the declared one from then on. A file of that name that
holds something else is never overwritten.

`startup.yaml` and `scripts/` are part of your
[versioned environment](settings.md#the-environment), so your scripts
travel with it.

The same file declares
[collectors](collectors.md#collectors-that-start-with-the-daemon) and
[filters](filters.md#filters-that-start-with-the-daemon), under
`collectors:` and `filters:`.

## The sandbox

Each script instance has its own Luau VM:

- Only Luau's safe standard libraries: no `io`, no `os.execute` or
  `os.getenv`, no `require` of files, no native modules.
- Built-in libraries and globals are read-only. A script's own globals are
  private to it.
- The only way out is the `dreamer` module.
- `base64.encode(text)` and `base64.decode(text)` convert to and from the
  base64 strings the API uses for bytes.

## The `dreamer` module

`dreamer` is generated from the API schema
(`crates/api/generated/dreamer.luau`), one function per method:

```lua
local text = dreamer.terminal.read({ pane = 3, history = 0 })
local ok, err = pcall(dreamer.daemon.shutdown)   -- refused outside the grant
```

- Parameters and results are tables following the JSON conventions in
  [api.md](api.md#json-conventions): records have string keys, lists are
  sequences, enums are names, and bytes are base64 strings.
- Numbers are doubles. Integers must be within ±2^53, and larger ones are
  refused rather than rounded. NaN and infinities are refused.
- Every call is performed under the script's grant
  ([grants.md](grants.md)). A refusal, or any other error from the
  daemon, is a Luau error whose message carries the code and the method
  (for example `-32005 in daemon.shutdown: ...`); catch it with `pcall`.
- A call is asynchronous: the script yields while it is in flight, and
  other work goes on.

## Budgets

| Budget | Default | On overrun |
| --- | --- | --- |
| Memory per VM | 16 MiB | The call fails with a memory budget error |
| Running time per call into the script | 50 ms | The interrupt hook stops it with a time budget error |
| Each host call | 5 s | The call fails with `-32004` (`no answer within 5000 ms`) |

`scripts.load` can set each budget in `limits`: `memory_bytes` (1 MiB to
256 MiB), `call_ms` (1 to 10000), and `host_call_ms` (1 to 60000). Values
outside a range are moved to its nearest end.

The running-time budget counts only time the script itself runs: the CPU
time of the thread running it, so a busy machine that keeps the script
waiting for a processor does not use it up. Time spent waiting for host
calls does not count, and each host call has its own deadline instead.
After an overrun the VM stays usable. What happens next (terminate,
report, restart) is up to whoever hosts the script.

## Running scripts in the daemon

`dreamerd` runs scripts loaded through the `scripts` service:

| Method | Does |
| --- | --- |
| `scripts.validate` | Compile a script without running it |
| `scripts.load` | Start a script with a `name`, its `source`, a `grant`, the event kinds it receives, and optional `limits` (the user only) |
| `scripts.reload` | Replace a script's source atomically (the user only) |
| `scripts.stop` | Stop and unload it (the user only) |
| `scripts.list` | Each script's state, revision, handled events, errors, restarts, and last error |

`dream scripts` calls these methods; see [A first script](#a-first-script).

- **Isolation.** Each script runs in its own VM on its own worker thread,
  never on a thread that handles terminals. Its `dreamer.*` calls go
  through its own connection to the daemon, which holds the script's grant
  and the sender identity `script:<name>`
  ([messages.md](messages.md)). A script reaches only what that grant
  allows.
- **Loading.** The source's top level runs once. If it fails (a syntax
  error, an error, a refused call, a budget), the script is not loaded and
  the error is returned.
- **Events.** With `events` (kind prefixes, as in [events.md](events.md)),
  the script's global `on_event(event)` is called for each event, with the
  event record. A gap arrives as an event of kind `events.gap` with `first`
  and `last`. Receiving events needs `events.subscribe` in the grant.
- **Filter loops.** Text a script types while handling a
  `filters.matched` event counts as that filter's own input, so a script
  that keeps feeding a filter its own match trips the filter's circuit
  breaker ([filters.md](filters.md#loops)).
- **Errors.** An error in `on_event` is counted and kept as the last
  error; the script keeps running.
- **Budgets.** A budget overrun in `on_event` terminates the instance
  (its VM and connection end), records a `scripts.failed` event, and
  starts the script again from the last source that loaded, after
  0.5 s, doubling per failure up to a minute. After 8 failures it is parked as `failed`
  until a reload, which also resets the count.
- **Reloading.** The new source is checked and started first. Only once it
  has loaded does it replace the running version. A version that does not
  compile or does not load leaves the last-good one running, and the
  reload returns the reason.
