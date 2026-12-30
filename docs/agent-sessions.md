# Agent sessions

A conversation can be part of an application. Imagine selecting a
failed run, asking what changed, then reopening the conversation in a
different view while the agent investigates. Your app chooses the
context it sends and the way it presents the answer.

An **agent session** is a conversation that `dreamerd` runs through a
harness. It needs no terminal of its own. It can keep working when
the last client disconnects, and its transcript survives a daemon
restart. For the harness's own interactive terminal, use
[an agent in a pane](agents.md#a-harness-in-a-pane).

Try [the chat example](../examples/apps/chat) or build with the
[transcript and composer](termapp.md#agent-sessions-transcript-and-composer).
Apps and scripts use `agent.sessions.*`. In a shell, use
[`dream agents sessions`](cli.md#agent-runs).

| Method | What it does |
| --- | --- |
| `agent.sessions.create` | Start a session: the harness (default `agents.default`), its directory, a model, a name, and a grant |
| `agent.sessions.send` | Send a prompt. Sent while a turn runs, it waits for that turn to end. A detached session is resumed first |
| `agent.sessions.events` | The transcript after a sequence number; with `follow`, then every new event as it happens |
| `agent.sessions.cancel` | Stop the running turn; it ends with stop reason `cancelled` |
| `agent.sessions.approve`, `agent.sessions.deny` | Answer an approval request |
| `agent.sessions.list` | Sessions, open and closed |
| `agent.sessions.resume` | Start a detached (or closed) session's harness again |
| `agent.sessions.close` | End the harness process; the transcript stays |

Sessions run on every protocol: pi, Claude Code, Codex, opencode, and
ACP agents (see [The harness process](#the-harness-process)). A prompt sent while a
turn runs waits for that turn to end.

**No model turn without the harness's own login.** Before a prompt is
sent, Dreamer checks the login the way `dream config check` does: pi as
[pi.md](pi.md#no-model-turn-without-a-login); Claude Code with `claude auth
status`; Codex with `codex login status`. A harness that is logged out, or
logged in with an API key, gets no prompt, and `send` is refused with the
reason. Codex is also asked (`account/read`) when the session starts, and
runs only on a ChatGPT login. Claude Code reports where its key comes
from at the start of each turn; if that is an API key, the session's
harness is stopped at once. An ACP agent that needs a login says so when
the session starts, or when a prompt needs one; Dreamer never
authenticates for it. For opencode, the reason names `opencode auth
login`.

An app shows a session with a `transcript` and writes to it with a
`composer` ([termapp.md](termapp.md#agent-sessions-transcript-and-composer)):
the session's events go from the daemon to the pane's terminal interface
and to the desktop without passing through the app.

A session's first prompt reaches the harness with the memory index of
its scopes before it ([memory.md](memory.md#the-index-in-the-first-prompt));
the transcript keeps the prompt as it was sent.

## Events

Every harness's output becomes the same events, shaped after the Agent
Client Protocol. Each has a sequence number (`seq`, from 1), a time, and
one kind:

| Kind | What it holds |
| --- | --- |
| `user_message` | A prompt that was sent |
| `text_delta`, `thinking_delta` | Text and thinking, as they stream |
| `tool_call` | One tool call's `id` and `name`, with `status` `started` (and its `input` as JSON), `updated` (partial `output`), then `finished` or `failed` (its `output`) |
| `approval_request` | The harness asks before going on: an `id`, a `title`, a `message`, `options` to choose from (none for yes or no), and when it stops waiting |
| `approval_answer` | How a request was answered, and by whom |
| `plan` | The agent's plan entries |
| `usage` | Tokens of the latest model response, and its cost when the harness reports one |
| `turn_end` | The turn is over: `end_turn`, `cancelled`, or `error` |
| `error` | What went wrong, in the harness's words |
| `status` | The session's state changed (the harness started, resumed, or ended, or the session closed) |

`agent.sessions.events` with `follow` replies first, then pushes
`agent.sessions.events` notifications: the stored events after `after`,
then each new one, in order and none missing. It ends with
`terminal.unsubscribe`, or with a `terminal.end` notification when the
session closes.

With `for_pane`, `agent.sessions.events`, `agent.sessions.approve`, and
`agent.sessions.deny` are asked for the app in that app pane: the desktop
drawing the app's transcript uses it. The daemon then checks the app's
grant as well as the caller's: the app must hold the method, and the
session must be one the app may see (one it created, unless it holds the
owner grant). `taps.subscribe` takes `for_pane` the same way.

A session's state is `starting`, `idle`, `working`, `waiting` (for an
approval), `detached` (no harness runs), or `closed`.

## Transcripts and restarts

Each event is written to `<state dir>/sessions/<id>.jsonl`, one JSON
object per line, before any client sees it. `<id>.json` beside it holds
the session's harness, directory, model, grant, and the harness's own
session (pi's session id and file, Claude Code's session id, Codex's
thread id, or the ACP agent's session id). The state directory is
`DREAMER_STATE_DIR`, then `$XDG_STATE_HOME/dreamer`, then
`~/.local/state/dreamer`.

When the daemon stops, it ends every harness, and its sessions become
`detached` ("the daemon stopped"). After it starts again they are listed
with their transcripts. Sending to a detached session, or resuming it,
starts the harness again on its own session, so the conversation goes on
where it was: pi with `--session <file>` (pi keeps a session on disk
once it has a message; one that never had any starts afresh), Claude Code
with `--resume <id>`, Codex with `thread/resume`, and an ACP agent with
`session/resume` or `session/load` when it offers them (history a load
sends again is not added to the transcript), else a new session.

## The harness process

- A child process of the daemon, in its own process group, started in the
  session's directory. Closing the session closes its input, then sends
  SIGTERM to its group, then SIGKILL.
- Its environment is the daemon's, without `ANTHROPIC_API_KEY`,
  `ANTHROPIC_AUTH_TOKEN`, `OPENAI_API_KEY`, or `CODEX_API_KEY`, so it uses
  its own login only. It also gets `DREAMER_RUNTIME_DIR`,
  `DREAMER_SESSION_ID`, and `DREAMER_SESSION_TICKET` (see below).
- pi runs as `pi --mode rpc` (plus `--model` when one is set, with
  `--provider` for a bare model id, and `--session <file>` to resume),
  with `PI_CODING_AGENT_DIR` set to its agent directory,
  `PI_SKIP_VERSION_CHECK=1`, and `PI_OFFLINE=1` when pi reported no login
  as it started. A prompt needs a login
  ([pi.md](pi.md#no-model-turn-without-a-login)).

**Starting checks the harness.** Dreamer sends pi `get_state` and `abort`
before the session counts as started. A pi that refuses either, or whose
`get_state` has no session id, is not used, and the error names the pi
version and the command it lacks. Dreamer uses these parts of pi's RPC
mode:

| Direction | Records |
| --- | --- |
| To pi | `get_state`, `abort`, `get_available_models` and `set_model` (holding pi to the pinned provider), `prompt` (with `streamingBehavior: followUp` while a run is going), `extension_ui_response` |
| From pi | `response`, `agent_start`, `agent_settled`, `message_update` (`text_delta`, `thinking_delta`, `toolcall_end`), `message_end`, `tool_execution_start`, `tool_execution_update`, `tool_execution_end`, `auto_retry_end`, `compaction_end`, `extension_error`, `extension_ui_request` |

pi's `confirm` and `select` dialogs become approval requests. Its `input`
and `editor` dialogs, which a session has no place for, are dismissed.
pi has no plan of its own, so pi sessions have no `plan` events.

**Dreamer's tools for Claude Code, Codex, opencode, and ACP agents** are
one MCP server, `dream mcp`, found beside `dreamerd` (or at `DREAMER_DREAM`). It
gets the session's environment, so it takes the session's grant. Without
`dream` the harness runs with no Dreamer tools, and the daemon log says
so.

**Claude Code** runs as one long-lived process:

```
claude -p --input-format stream-json --output-format stream-json --verbose
  --include-partial-messages --permission-prompt-tool stdio
  --permission-mode manual --strict-mcp-config --mcp-config <dream mcp>
  --allowedTools mcp__dreamer [--model M] [--resume ID]
```

These flags were checked against Claude Code 2.1.326. Starting sends the
`initialize` control request; a Claude Code that does not answer is not
used. A prompt is a `user` message; a cancel is the `interrupt` control
request. Claude Code's `can_use_tool` requests become approval requests,
and its own tools ask every time (`manual`), whatever your own permission
mode. Dreamer's tools are allowed without asking, since the grant already
bounds them; `--strict-mcp-config` leaves out your other MCP servers.
Text and thinking come from `stream_event` deltas, tool calls from
`assistant` and `user` messages, usage and cost and the end of the turn
from `result`. A `TodoWrite` call also becomes a `plan` event.

**Codex** runs as `codex app-server` (its JSON-RPC interface), with
Dreamer's tools given as `-c mcp_servers.dreamer.command=...`, `args`,
and `env` before `app-server`. Dreamer sends `initialize`, `initialized`,
`account/read`, then `thread/start` (the session's directory,
`approvalPolicy: on-request`, `sandbox: workspace-write`, and the model
when set) or `thread/resume`. A prompt is `turn/start`; a cancel is
`turn/interrupt`. Codex starts Dreamer's tools with the thread but does
not wait for them, so a prompt waits until Codex reports them ready
(`mcpServer/startupStatus/updated`), or failed, which the transcript
says, or for at most 30 seconds. Command and file-change approval requests become
approval requests (`accept` or `decline`); requests for more permissions
are granted nothing, and MCP elicitations are declined. Text, reasoning,
command, file-change, MCP, and web search items, the plan, and token
usage map to the events above. This adapter follows the app server's
protocol as published with Codex 0.169.0, and was run with Codex
0.170.0; the per-turn `codex exec
--json` mode is used only for [delegation](pi.md#delegation-to-claude-code-and-codex).

**ACP agents** run as their `command`, speaking the Agent Client
Protocol, version 1, as JSON-RPC 2.0 lines on standard input and output.
Dreamer is the client:

| Direction | Method | Use |
| --- | --- | --- |
| To the agent | `initialize` | The start check: an agent of another protocol version is refused |
| To the agent | `session/new`, `session/resume`, `session/load` | A session in the session's directory, with Dreamer's MCP server |
| To the agent | `session/set_mode` | The `mode` in the settings, when given, before any prompt |
| To the agent | `session/prompt` | A prompt; its answer's `stopReason` ends the turn |
| To the agent | `session/cancel` | Cancelling; open permission requests are answered `cancelled` |
| From the agent | `session/update` | `agent_message_chunk` and `agent_thought_chunk` as text and thinking, `tool_call` and `tool_call_update` as tool calls, `plan`, and the cost in `usage_update` |
| From the agent | `session/request_permission` | An approval request whose options are the agent's |

**opencode** runs as `opencode acp` (the `command`, then `acp`): an ACP
agent as above. `mode` selects its primary agent; the mode ids are
opencode's own. Its permission requests offer once, always, and reject.

Approving picks the option you name if it allows, else the agent's
`allow_once`, else its first allowing option; denying picks a rejecting
one the same way, or answers `cancelled` when it offers none. Dreamer
offers no file system or terminal methods to the agent, and refuses them
if asked.

Whatever the harness, its approval requests are answered only by you (or
a client you allow), and Dreamer's grant still bounds what any tool does
through Dreamer.

## Grants

Each session holds a grant (see [grants.md](grants.md)):

- It must be within the grant of the connection that creates it. Without
  one, it is the terminal tools on every pane at the `observe` level.
- It holds `web.inspect`, to read and drive pages, only when the grant it
  is created with lists it
  ([grants.md](grants.md#reading-and-driving-pages)).
- It never holds the owner grant, `agent.*`, `apps.*`, or `approvals.*`:
  a harness neither starts sessions nor answers approvals.
- A program the harness starts reaches Dreamer with that grant: it calls
  `apps.register` with launch id `session:<id>` and the contents of the
  file `DREAMER_SESSION_TICKET` names. The daemon checks that the calling
  process descends from the harness. `dream mcp`, `dream memory`, and
  Dreamer's pi extension do this by themselves when those variables are
  set.
- A caller that is not the owner sees and acts on only the sessions it
  created. A session's own connection never answers its approval
  requests.

The harness runs with your privileges, like any program you start; the
grant limits what it does through Dreamer, not what it does on its own.

## Contract test

`crates/providers/tests/pi_session.rs` drives the adapter against a
scripted stand-in for pi (`crates/providers/testdata/fake-pi`), so it
needs no model or login. The stand-in answers `auth check` from a list
of logged-in providers and logs the provider each turn would reach, so
`crates/server/tests/sessions.rs` and `crates/cli/tests/agents_install.rs`
show that no turn starts without a login. Its `pi_contract` test runs against a real pi
when `DREAMER_PI_CONTRACT` names the executable: the start check, pi's
version, resuming a kept session with `--session`, and closing. It sends
no prompt, so it calls no model.

`crates/server/tests/harness_sessions.rs` runs the same conversation
through the daemon on scripted stand-ins for Claude Code, Codex, and an
ACP agent (`fake-claude`, `fake-codex`, `fake-acp` in
`crates/providers/testdata`; opencode runs the ACP stand-in through its
own `command`, which shows it is started with `acp`): turns, a tool call
approved and one denied, a cancel, and resuming after a restart. The stand-ins follow the
published shapes; they are not the real programs.

## Not yet

- The scripted stand-ins described under [Contract test](#contract-test)
  are the only test of the Claude Code, Codex, and opencode adapters; no
  test runs against the real programs.
