# API schema

You can drive the workbench from a shell script, a native app, or a
client you write yourself. Start with one read-only question. Which
sessions, windows, and panes are here?

`dream ls` prints the answer for a person. `dream ls --json` gives a
script structured output. The [JSON-RPC endpoint](#json-rpc-endpoint)
lets you ask the daemon directly.

```sh
echo '{"jsonrpc":"2.0","id":1,"method":"tmux.topology"}' | dream rpc
```

Look for the pane IDs in the result. They're the link between a view
of the [layout](topology.md), a request to read a terminal, and an
[action](actions.md) targeting a pane. The daemon checks the
[grant](grants.md) on the connection for each method and target.

The desktop, CLI, apps, scripts, and extensions share one contract,
[`crates/api/schema/api.yaml`](../crates/api/schema/api.yaml). These
files are generated from the schema and kept in the repository.

| File | What it is |
| --- | --- |
| `crates/api/src/generated.rs` | Rust SDK types. Each record encodes as Protobuf (prost) for the native wire and as JSON (serde) for JSON-RPC. Also includes the method table, typed `Request` and `Response`, the `Service` trait, and `dispatch` |
| `crates/api/generated/openrpc.json` | The JSON-RPC 2.0 surface as an OpenRPC 1.3 document |
| `crates/api/generated/dreamer.luau` | Luau module stubs for sandboxed scripts |
| `crates/api/generated/dreamer.d.ts` | TypeScript declarations for script apps (`app.ts`): the API, and the `ui` builders from `crates/api/schema/ui.yaml` |
| `crates/api/generated/app-types.json` | The same declarations as data, which `dream app check` checks an `app.ts` against |
| `crates/api/generated/dreamer.proto` | The records as a `.proto` file, for clients in other languages |
| `crates/api/schema/compat.lock` | The accepted contract, used by the compatibility check |

## Changing the API

1. Edit `crates/api/schema/api.yaml`.
2. Run `cargo xtask api`. It validates the schema, checks it against
   `compat.lock`, and rewrites the generated files and the lock.
3. Commit the schema and the generated files together.

`cargo xtask api --check` runs in the pre-commit gate and in Linux CI. It
fails if a generated file is stale or if the change breaks compatibility.

The `ui` builders in `dreamer.d.ts` and `app-types.json` come from
`crates/api/schema/ui.yaml`, not from the API. When a builder or one of its
properties changes in the app host (`crates/app-script/src/prelude.js`),
change `ui.yaml` and run `cargo xtask api`; an `app-script` test fails
while the two disagree.

## Evolution rules

Within one major version, peers of different minor versions must
interoperate. The check enforces this:

- **Allowed:** adding a message, enum, enum value, field, oneof variant, or
  method. An addition requires a minor version bump.
- **Refused:** removing or renumbering anything, or changing a field's name,
  type, or cardinality, a variant's type, a method's parameter or result
  type, or whether a method is a mutation.
- **Never reuse a field number.** List retired numbers under `reserved:`.
  The generator refuses a field that uses a reserved number.
- **Breaking changes need a major version bump.** A new major version is a
  new protocol, and the handshake refuses mismatched majors before any
  payload is decoded.

Enums need a value numbered 0 (`unspecified`), which is the default when a
field is absent.

## JSON conventions

- A JSON-RPC call's `params` is the method's parameter record as a JSON
  object. Its `result` is the result record.
- Absent fields take their defaults. Unknown fields are ignored, so an older
  peer can read a newer peer's records.
- Enums are written as their snake_case names (`"outcome_unknown"`). Numbers
  are accepted too, and a value this build does not know stays a number.
  This differs from the standard Protobuf JSON mapping.
- `bytes` fields are base64 strings (RFC 4648, padded).
- 64-bit integers are JSON numbers. Readers in JavaScript lose precision
  above 2^53.
- Errors are JSON-RPC 2.0 error objects (`RpcError`). The codes are in
  `api::code`: the standard JSON-RPC codes, plus `-32001` not found,
  `-32002` precondition failed, `-32003` idempotency conflict, `-32004`
  unavailable, `-32005` forbidden by the connection's grant, and `-32006`
  limited (a rate, or a message chain's depth).

## JSON-RPC endpoint

The daemon serves JSON-RPC 2.0 on its own socket, `dreamerd.rpc.sock`,
beside the native `dreamerd.sock` in the runtime directory (owner-only,
like it). The endpoint decides the protocol; nothing is guessed from the
bytes. `dream rpc` connects standard input and output to it.

- **Framing:** one JSON object (or batch array) per line, UTF-8, at most
  1 MiB. A longer line is answered with `-32600` and skipped.
- **Same service:** a JSON-RPC connection is an ordinary connection to
  the daemon. It starts with the same owner grant as a native client,
  `apps.register` narrows it the same way, and refusals, subscriptions,
  events, and messages behave identically. Its broker identity is its own
  `owner:<n>` or registered instance.
- **Requests:** `params` must be an object (by name) or absent. Unknown
  methods are `-32601`; params that do not fit the method's record are
  `-32602`; unparsable lines are `-32700`. None of these end the
  connection.
- **Notifications from the client** (no `id`) are not run: a notification
  gets no reply, so it could never confirm anything. Use a request.
- **Batches** run their calls in order and reply with an array, without
  entries for notifications.
- **Notifications from the daemon:** everything pushed on the native wire
  arrives as a notification whose `method` is its topic and whose `params`
  is the topic's record:

| Topic | Params |
| --- | --- |
| `terminal.records` | `RecordBatch` |
| `terminal.checkpoint` | `CheckpointData` (a bulk stream on the native wire) |
| `terminal.end` | `SubscriptionEnd` |
| `terminal.frame` | `ScreenFrame` (a bulk record on the native wire; only with the `terminal.frames` feature, see [wire.md](wire.md#features)) |
| `terminal.feed` | `FeedSwitch` (the daemon switched a subscription's feed on its own; see [mirrors.md](mirrors.md#screen-frames)) |
| `terminal.effects` | `EffectBatch` (effects of a subscription on the frames feed) |
| `tmux.topology` | `TopologyUpdate` |
| `events.batch` | `EventBatch` |
| `messages.deliver` | `MessageDelivery` |
| `taps.data` | `TapData` |
| `agent.sessions.events` | `AgentSessionEvents` |
| `forward.data` | `ForwardData` (a bulk record on the native wire) |
| `apps.input` | `AppInput` |

The topic table is part of the schema (`notifications:` in `api.yaml`), so
the Rust SDK (`api::Notification`), OpenRPC (`x-notifications`), and the
Luau types (`Notification`) are generated from it, and the compatibility
lock refuses removing or retyping a topic within a major version.

## Luau

`api::LUAU_MODULE` evaluates to a function. The host calls it with its own
`call(method, params)` function and gets back a frozen `dreamer` table with
one function per method, for example `dreamer.actions.submit{...}`. A
method named `service.group.name` sits in a nested table:
`dreamer.agent.sessions.create{...}`. Records
are plain tables with the same field names as JSON.
