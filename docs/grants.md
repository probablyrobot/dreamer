# Grants

A chart needs the measurements from your experiment. A control panel
might also need to start a new run. Placing them beside each other
says nothing about what either is allowed to do.

A **grant** answers two questions for a connection to `dreamerd`.
Which methods may it call? Which targets may it reach? The daemon
assigns the grant and checks it before acting on each request. A client
can't expand its own authority through a manifest, a model response,
or a line of terminal output.

These limits apply to Dreamer's API. An external harness or process
may also have file, shell, or network access through the operating
system. Review those permissions separately.

To choose how far an agent may act, give it an act level: `dream mcp
--level observe|own|elsewhere` for Claude Code, Codex, and other MCP
clients ([mcp.md](mcp.md#choose-what-the-agent-may-do)), or
`DREAMER_AGENT_LEVEL` for pi ([agents.md](agents.md#what-an-agent-can-see-and-do)).
[Act levels and approvals](#act-levels-and-approvals) says what each
level allows. Answer a waiting approval with `dream approvals`.

## Owner and narrow grants

- **Owner.** The daemon's socket is owner-only, so whoever connects to it is
  the user. The user's own clients (the desktop, `dream`, scripts the user
  runs) hold the owner grant: everything.
- **Narrow.** A registered pane app holds a narrow grant (see
  [Launching and registering apps](#launching-and-registering-apps)). So
  does an agent session, and a connection that narrowed itself. It lists:
  - **methods:** exact names such as `terminal.read`, or a whole service
    such as `tmux.*` (which covers `tmux.topology`, not `tmuxfoo.bar`);
  - **panes:** the panes it may read, follow, type into, or act on, or
    `all_panes`. Pane numbers are one machine's: for an extension they
    go in `local/extensions.yaml`, not in the versioned file
    ([extensions.md](extensions.md#what-differs-per-machine));
  - **an expiry:** after it, every request is refused;
  - **an act level**, for agents: see
    [Act levels and approvals](#act-levels-and-approvals);
  - **hosts:** the remote hosts it reaches, by name, or every host: see
    [Remote hosts](#remote-hosts).

`grants.current` returns the calling connection's own grant.
`grants.narrow` replaces it with one within it: a connection may give up
authority (for example `dream mcp --pane %3`), never gain it. That holds
for hosts too: the new grant names no host the current one does not.

## What the pane scope covers

| Request | Needs |
| --- | --- |
| `terminal.read`, `terminal.subscribe`, `terminal.input`, `terminal.set_tier`, `terminal.watch` | The named pane in scope |
| `terminal.run` | The pane it splits in scope; without one (a new window), `all_panes` |
| `taps.subscribe` | The listed panes in scope; `every_pane` needs `all_panes` (see [taps.md](taps.md)) |
| `agents.runs` | `all_panes`; each host in `hosts` is one the grant names |
| `processes.list` | The listed panes in scope; no panes (every process) needs `all_panes` |
| `jobs.start`, `jobs.cancel` | `all_panes` (a job gets its own window; cancelling signals a process) |
| `collect.create` | The listed panes in scope when `from` lists panes; any other `from` needs `all_panes` (see [collectors.md](collectors.md#grants)) |
| `collect.query` with `panes` | Those panes in scope: it returns rows from them only |
| `collect.list`, `collect.query` without `panes`, `collect.stop` | `all_panes` |
| `memory.*` | Only the method; memory touches no pane (see [memory.md](memory.md#grants)) |
| `terminal.query` | The listed panes in scope; no panes (every pane) or any `hosts` needs `all_panes`, and each host in `hosts` is one the grant names |
| `actions.submit` on a pane (split, resize, select, zoom, input, keys, kill) | That pane in scope |
| `actions.submit` on a window or session (select, rename, kill, new window) | `all_panes` |
| `terminal.mirrors`, `daemon.diagnostics`, `daemon.set_diagnostics`, `daemon.shutdown`, `tmux.prefix_key` (it runs whatever the user bound to the key), every `hosts.*` method | `all_panes` |
| A `hosts.*` method that names a host (`hosts.call`, `hosts.subscribe`, `hosts.watch`, `hosts.connect`, `hosts.forward`, …) | Also that host among those the grant names; see [Remote hosts](#remote-hosts) |
| `hosts.call` | Also the forwarded method in the grant, as for a call here |
| `grants.call` | The owner grant: it is the coordinator's, on the host's daemon |
| `hosts.forward`, `hosts.unforward` | `web.forward` in the grant (never the methods by name) and `all_panes`; see [Reaching a host's loopback](#reaching-a-hosts-loopback) |
| `hosts.call` of `web.open` or `web.navigate` at a loopback address | Also `web.forward` |
| `hosts.proxy` | `web.proxy` in the grant (never the method by name) and `all_panes`; see [Loading pages through a host](#loading-pages-through-a-host). `hosts.unforward` gives back its hold too |
| `forward.open`, `forward.write`, `forward.ack`, `forward.close` | The owner grant: they are the coordinator's, on the host's daemon |
| Metadata and the caller's own state (`tmux.topology`, `tmux.watch`, `terminal.list`, `daemon.version`, `actions.get`, `terminal.unsubscribe`, …) | Only the method |
| `approvals.list`, `approvals.answer` | The owner grant: an agent never answers its own approvals |
| `env.status`, `env.init`, `env.save`, `env.log`, `env.restore`, `env.held`, `env.approve`, `env.revoke` | The owner grant: the [environment](environment.md) is the user's to save, restore and approve |
| `agents.open` | The owner grant: it starts the user's harness with the user's authority |
| `apps.start`, `apps.open_window`, `apps.stop`, `apps.restart` | The owner grant: an instance runs a program the daemon starts, and a window app's window runs what its layout names. `apps.instances` needs only the method |
| `apps.open_view` | With `beside`, that pane in scope; else the owner grant. A view pane's own connection may call only `apps.tree` and `apps.input`, for its own view |
| `pins.show`, `pins.hide` | The owner grant: pins run the user's configured programs in any window. `pins.list` needs only the method |
| `extensions.restart`, `scripts.load`, `scripts.reload`, `scripts.stop` | The owner grant: no app, extension, script, or filter, whatever its grant lists |
| `apps.launch` | The owner grant, or an agent's grant at `own` or `elsewhere` for an app grant within its own ([below](#agents-and-apps)); with `split`, that pane in scope, else `all_panes` |
| `apps.view`, `apps.input` | The owner grant: app panes are the user's to read and type into |
| `apps.tree`, `apps.capture` | The owner grant, or an agent's grant at `own` or `elsewhere` for an app pane it launched ([below](#agents-and-apps)) |
| `apps.capture_wait`, `apps.capture_done` | The owner grant: images of panes are made by the user's desktop, for the user |
| `web.open`, `web.navigate` | The owner grant, or an agent's grant at `own` or `elsewhere` (never an app's); `web.open` with `pane` or `into`, that pane in scope, else `all_panes`; `web.navigate`, its pane in scope |
| `web.state`, `web.component` | The owner grant: the desktop drawing a page reports it, and whether it has Dreamer Web |
| `web.read`, `web.screenshot`, `web.click`, `web.type`, `web.usage` | `web.inspect` in the grant (never the methods by name) and the pane in scope; see [Reading and driving pages](#reading-and-driving-pages) |
| `apps.call` | The owner grant (the desktop showing an app's page). The call it carries is checked against that app's grant, as the app's own ([below](#web-pages-of-apps)) |
| `apps.publish`, `apps.publish_tree` | A registered app host's own connection, whatever its grant lists; it publishes for its own pane only |
| `filters.install`, `filters.list`, `filters.pause`, `filters.resume`, `filters.remove` | The owner grant, or `filters.manage` plus content read; see [Filters an app installs](filters.md#filters-an-app-installs) |
| `messages.*` | Only the method; messages never reach a pane (see [messages.md](messages.md)) |
| `agents.notifications`, `agents.clear_notifications` | Only the method; a notification's text is what the harness chose to tell the user |
| `system.usage` | Only the method; it reads the host, not a pane (see [usage.md](usage.md)) |
| `agent.sessions.*` | Only the method. A new session's grant must be within the caller's, and a caller other than the owner sees only the sessions it created (see [agents.md](agent-sessions.md#grants)) |
| `events.subscribe` | Only the method; it then delivers only events about panes in scope, and events about no pane only with `all_panes` (see [events.md](events.md)) |

Panes the connection created itself (a split, a new window, a job, a
`terminal.run`) are in its scope too, whatever its pane list says.

A refusal is the error `-32005` (`FORBIDDEN`), naming the method or the
pane. The grant is checked when a request arrives. A subscription that was
already allowed keeps streaming until it ends; an expired grant stops new
requests, not running streams.

## Act levels and approvals

An agent's grant has an act level on top of its methods and panes. The
level decides how far the agent may act on panes; the methods and panes
still decide what it may call at all. A grant without a level, such as
the owner's, is unaffected.

| Level | May | Asks the user |
| --- | --- | --- |
| `observe` | List, read, search, and watch every pane in scope | Never; any action is refused |
| `own` | Also type, run, and change the layout in panes and windows this connection created | Never; acting on another pane is refused |
| `elsewhere` | Also act on other panes | Each time, or once for the pane; closing always asks. Never with [`agents.approvals: never`](#working-without-approvals) |

What counts as acting, and on which panes:

| Request | Acts on |
| --- | --- |
| `terminal.input`, `actions.submit` input and keys | The pane |
| `leases.acquire` | The pane, but never asks: the input sent with the lease asks |
| `actions.submit` split, resize, select, zoom | The pane |
| `actions.submit` move a pane | The pane, and the panes of the window it moves into |
| `actions.submit` select or rename a window, rename a session | Every pane of that window or session |
| `actions.submit` close a pane or a window, `jobs.cancel` | Those panes; closing |
| `terminal.run` with `split` | The pane it splits |
| `apps.launch` with `split` | The pane it splits |
| `web.open` with `pane` or `into`, `web.navigate` | The pane it splits or takes, or the web pane it loads another address in |
| `web.click`, `web.type` | The pane whose page it clicks or types into |
| `jobs.start`, `terminal.run` without `split`, `actions.submit` new window, `apps.launch` without `split`, `web.open` without `pane` or `into` | Nothing: they create, and the connection owns what they create |

Reading, searching, watching, and listing are never acting. Neither is
starting or querying a collector: collectors only read panes, so any
level may create and query them. Stopping one is an action (it may be the
user's), given from `own` up ([collectors.md](collectors.md#grants)).
Memory is not acting either: every level may recall, list, get, and
remember. Changing or forgetting a memory, which may be one the user
wrote, is given from `own` up and never asks
([memory.md](memory.md#grants)).

**Ownership.** A connection owns the panes it creates: the new pane of a
split or new window, a job's pane, a `terminal.run` pane. Ownership
belongs to the connection and ends when it closes; a pane created by
another connection, or before this one connected, is not its own.

**Approvals.** At `elsewhere`, a request that acts on panes the connection
does not own waits while the user decides:

1. The daemon records a pending approval: who asks, the method, what it
   would do in words, the panes, and whether it closes something. An
   `approvals.requested` event announces it ([events.md](events.md)).
2. The user answers in the desktop, where every window's tab strip and
   the command palette show the question
   ([desktop.md](desktop.md#sidebar-status-and-the-saved-arrangement)),
   or with `dream approvals` (`approvals.answer`):
   - `once`: this action runs;
   - `pane`: it runs, and later actions of this connection in the same
     panes run without asking, except closing;
   - `deny`: it is refused.
3. With no answer within 60 seconds it is refused as denied. When the
   connection closes, its pending approvals go with it.

A refused or denied action fails with `FORBIDDEN` and a message saying
why; after a timeout the message also says where the user answers, so
the agent can ask them. `approvals.list`
lists what is waiting. Only the owner grant may list or answer approvals.

### Working without approvals

Asking suits agents you watch. If you would rather tell an agent "close
those windows" and have it done, turn the questions off in `dreamer.yaml`:

```yaml
agents:
  approvals: never   # ask (default) or never
```

- With `never`, a connection at `elsewhere` acts on any pane or window in
  its scope without asking: typing, rearranging, and closing. Nothing
  waits and nothing is listed by `dream approvals`.
- `own` and `observe` are as before: an agent held to its own panes, or
  to reading, is not widened by this.
- It applies when you save the file, to running sessions too, and the
  daemon's log says which is in force.
- It is one setting for every harness on that machine's daemon. Each
  machine reads its own `dreamer.yaml`, so a host you reach over SSH asks
  unless its file says otherwise.

An agent can then close a window with a program still running in it, and
nothing brings that back. Typing still goes through a lease, so your own
keystroke in a pane stops the agent's typing there.

**Typing** goes through an interaction lease as for any automation
([input.md](input.md)): a person's keystroke in the pane revokes the
lease at once, and the agent's next input with it fails.

**Narrowing** may lower the level, never raise it; no level counts as
above `elsewhere`. `dream mcp --level LEVEL` narrows its connection to an
agent's grant: every pane, the methods of its tools, and the level.

Levels govern what the agent does through a daemon. A program it runs
has the user's privileges. On a remote host the level holds as it does
here: a call forwarded with `hosts.call` carries the grant, and the
host's daemon checks it ([Remote hosts](#remote-hosts)). No level names
a host or includes `hosts.call`; `dream mcp --hosts NAME` adds both to a
server's grant, and `dream mcp OPTIONS --describe` shows what a set of
options reaches ([mcp.md](mcp.md#connected-hosts)).

### Remote hosts

A narrow grant reaches a [remote host](remote.md) only when it names
it. The grant's `hosts` holds the names, as `hosts.list` shows them, or
`all` for every host.

- **A host the grant does not name is refused.** That covers
  `hosts.call` and every other `hosts.*` method that names a host, and
  each host in `hosts` on `terminal.query` and `agents.runs`, where `*`
  means the live hosts the grant names. The refusal is ``host `NAME` is
  not one this connection's grant names``.
- **`hosts.call` adds no method.** It forwards a call only when the
  grant allows that method here: a grant without `jobs.start` starts no
  job on a host.
- **The host's daemon checks the grant.** The coordinator sends the call
  with the caller's grant (`grants.call`): its methods, act level, and
  expiry. The host's daemon checks it as it checks a call from a
  connection of its own holding that grant, so `observe` reads there and
  starts or changes nothing, `own` acts in the panes the caller created
  on that host, and `elsewhere` asks for approval on the host, where the
  user answers it (`dream approvals` on the host). What a caller created
  on a host stays its own until this machine's connection to the host
  closes.
- **Pane numbers do not travel.** Panes a grant lists are this
  machine's, so the host is given none of them; `hosts.call` needs
  `all_panes` here, which is every pane there too.
- **An older host is not asked.** A host whose daemon is older than API
  1.96 cannot check a grant. A `hosts.call` for it from a narrow grant
  is refused before anything is sent, and says the host needs an update
  (`dream hosts upgrade NAME`).
- **The owner is as before.** The desktop and the user's own `dream`
  commands hold the owner grant and act on a host with the user's full
  authority there.
- **A grant made without `hosts`.** An app's manifest, an extension, a
  script, and an agent session's grant do not name hosts yet. Such a
  grant reaches the hosts it reached before: every host through the
  `hosts.*` methods it lists, and `hosts` on `terminal.query` and
  `agents.runs` only when it lists `hosts.call`. What it does on a host
  is checked there like any other narrow grant's. `dream mcp` always
  names the hosts of a grant it narrows to.

### Agents and apps

An agent at `own` or `elsewhere` may open apps for the user, such as one
it built ([mcp.md](mcp.md#app-tools)):

- `apps.launch` is allowed when the agent's grant lists it (the agent's
  methods do from `own` up). The app's grant must be within the agent's:
  its methods in the agent's, its panes in the agent's scope, and its act
  level the agent's at most; an app grant without a level gets the
  agent's. So an agent never hands an app more than it holds.
- It acts like a split or a new window: beside a pane (`split`) it acts
  on that pane, so at `own` only beside a pane the agent created, and at
  `elsewhere` beside another pane once the user approves; in a new
  window it only creates. The connection owns the new pane.
- `apps.tree` and `apps.capture` are allowed for the app panes the
  connection launched, so an agent can wait for its preview to draw and
  take an image of it. Every other app pane stays the user's.
- A registered app's grant has no act level, so an app still never
  launches apps, and an agent session's grant never holds `apps.*`.

Installing an app copies files and touches no pane, so the daemon does
not see it. The app tools allow it exactly when the grant may launch
apps; `dream app install` run by the agent's own shell is not checked.

## Approval on arrival

A grant written in a file is a request. When files arrive from somewhere
else, what they ask for does not run on this machine until you say so.

`dream env restore`, `dream env pull` and `dream env clone` are arrivals.
Whatever one of them changes (for a clone, everything), among the things below, that this machine has not run
before is **held**: the daemon does not start it, and stops the version
it replaced.

| Held | Its content is |
| --- | --- |
| An extension | Its command, directory and grant as `extensions.yaml` writes them |
| A declared script | Its file, and the grant, events and limit in `startup.yaml` |
| A declared collector or filter | Its definition file |
| An installed app | Its package (`packages/NAME.dreamerapp`) |

The command says what it held, with what each thing asks for and, when
one of that name ran here before, what that one asked for:

```text
$ dream env pull
took 1 save(s) from the remote
2 thing(s) arrived that this machine has not run; they are off until you approve them:
  script build-bell
      file: scripts/build-bell.luau
      methods: events.subscribe, terminal.input
    the one that ran here before:
      file: scripts/build-bell.luau
      methods: events.subscribe
  extension notifier
      runs: ~/bin/notifier --all
      methods: messages.publish
    new on this machine
approve with `dream env approve` (one by name, or --all)
```

| Command | Does |
| --- | --- |
| `dream env approve` | List what is held |
| `dream env approve NAME...` | Approve these. A running Dreamer starts them at once, with no restart |
| `dream env approve --all` | Show everything held and ask once; `--yes` skips the question |
| `dream env revoke NAME` | Take an approval back: what runs under that name is held again, and stopped |

`dream env status`, `dream scripts`, `dream collect list`,
`dream filters`, `dream extensions` (state `held`) and `dream app list`
show what waits. A held app is not launched.

What is not an arrival:

- **Your own edits.** A file you change by hand, and anything you make
  with Dreamer's own commands (`dream scripts save`,
  `dream app install DIR`, ...), applies as it always did. If you edit a
  held file, it is yours from then on and runs.
- **This machine's overlay.** `local/extensions.yaml` never arrives, so
  changing it holds nothing. It also releases nothing: a held extension
  given a command there still waits for approval.
- **Content this machine has run or saved.** Each thing is remembered by
  a hash of its content, when a restore or a pull finds it here and when
  `dream env save` or one of Dreamer's own saves records it, so restoring
  one of your own earlier saves does not ask again.
- **git run by hand.** A `git pull` or `git clone` you run yourself in
  the configuration directory is not held. Use `dream env pull` or
  `dream env clone`.

The record is `arrivals.json` in Dreamer's state directory, readable only
by you and outside the environment, so it does not travel with it. Only
your own client may approve or revoke (`env.approve`, `env.revoke`,
`env.held`): an app, an extension, a script and an agent are refused.
The same holds for the rest of the environment (`env.status`,
`env.init`, `env.save`, `env.log`, `env.restore`).

## Launching and registering apps

An app gets its narrow grant through a launch the user starts:

1. **Launch.** `apps.launch` (the owner, or an agent as above; on the command line,
   `dream app run APP_ID --method … -- PROGRAM ARGS`) names the app, its
   grant, and the program. The daemon:
   - writes a random single-use ticket (32 bytes) to an owner-only file in
     its private runtime directory (`launch/<launch id>`, mode 0600);
   - creates a tmux window running the program (with `split`, a pane
     beside that one), with only
     `DREAMER_LAUNCH_ID`, `DREAMER_LAUNCH_TICKET` (the file's path), and
     `DREAMER_RUNTIME_DIR` added to its environment;
   - records the new pane.

   The ticket itself appears in no argv, pane, window name, tmux option,
   or log line.
2. **Register.** The program connects and calls `apps.register` with the
   launch id and the file's contents. The daemon:
   - uses the ticket up (removes it and its file), whatever happens next;
   - refuses an expired ticket (60 s by default, `ttl_ms` to change it) or
     a wrong one;
   - reads the connecting process from the socket's peer credentials and
     refuses unless it is the pane's process or descends from it.

   The connection then holds the app's grant. With no panes given, the
   scope is the app's own pane.
3. **Afterwards.** The grant belongs to that connection and ends with it.
   A registered connection cannot register again or launch apps, and no
   app's grant can include launching apps; only an agent's can
   ([Agents and apps](#agents-and-apps)).

A brand-new pane can take a moment to be mirrored. `terminal.read` on a
pane tmux already has waits up to 3 s for its mirror instead of failing,
so an app can read its own pane right after launch.

### Web pages of apps

An app's web page ([termapp.md](termapp.md#web-pages-and-web-apps)) runs
in the user's desktop, but calls the daemon as the app, never as the
desktop:

1. A page on the app's own origin calls `window.dreamer.call(method,
   params)`. The desktop answers only a frame on that origin, and passes
   the call on as `apps.call` with the app's pane.
2. `apps.call` is the owner's (any other connection is refused). The
   daemon finds the app registered in that pane, refused if there is none
   or its host has stopped (its grant ended with it), and runs the call
   as that app: its grant, its connection's identity and the panes it
   created, through the same checks (method, panes, act level) as a
   request on its own connection.
3. Only requests answered once are passed on: subscriptions, registering,
   publishing, narrowing a grant, messages, and agent sessions are
   refused, whatever the grant lists.

### Reading and driving pages

`web.read`, `web.screenshot`, `web.click`, and `web.type` read and drive
the page of a web pane, or of an app pane whose view is a page (a web
app), in the user's desktop ([desktop.md](web-panes.md#agents-and-pages)).
A page may hold whatever the user is logged in to, so they are allowed
only by one grant entry, `web.inspect`:

- **Not a method.** Listing `web.read` (or the others) by name allows
  nothing; `web.inspect` (or `web.*`) allows all four, and `web.usage`
  (what a page's process uses, which reads nothing of the page). The owner grant
  has it.
- **Never by default.** An agent's grant at any level does not hold it;
  it is given with `dream mcp --web-inspect`,
  `DREAMER_AGENT_WEB_INSPECT=1` for Dreamer's pi extension, or in the
  grant an agent session is created with
  ([agents.md](agent-sessions.md#grants)). An app holds it only when its
  manifest's `capabilities` list `web.inspect`, so a page's bridge is
  refused these methods otherwise.
- **Panes and levels.** The pane must be in scope. Reading and taking an
  image are not acting; clicking and typing act on the pane, so an agent
  at `observe` is refused them, at `own` they are allowed in the web
  panes it opened, and at `elsewhere` elsewhere after the user approves.
- **No clipboard.** Typing inserts the text as typed; nothing reads or
  writes the clipboard.

### Reaching a host's loopback

A page at a remote host's loopback address (`localhost`, `127.x.y.z`,
`[::1]`, over `http` or `https`) is shown in the desktop through a forward
over the host's SSH connection ([remote.md](remote.md#forwards)). That
reaches services the host exposes to no one else, so it takes one grant
entry, `web.forward`:

- **Not a method.** Listing `hosts.forward` by name (or `hosts.*`) allows
  nothing; `web.forward` (or `web.*`) allows `hosts.forward` and
  `hosts.unforward`. Like every `hosts.*` method they also need
  `all_panes`.
- **Pages on a host.** `hosts.call` of `web.open` or `web.navigate` whose
  address is on the host's loopback (as typed: `localhost:3000` counts) is
  refused without `web.forward`, so an agent cannot have the desktop
  forward a port it may not.
- **The owner may.** The owner grant has it: the desktop forwards the page
  of any web pane in a host's window, and the user's own `dream` may call
  `hosts.forward`.
- **Apps.** An app holds it only when its manifest's `capabilities` list
  `web.forward`. An agent session holds it only when its grant lists it.

### Loading pages through a host

`hosts.proxy` ([remote.md](remote.md#pages-through-a-host)) lets its
caller reach whatever a host's daemon may connect to, which can be a
whole private network. It takes its own grant entry, `web.proxy`:

- **Not a method, and not `web.forward`.** Listing `hosts.proxy` by name
  (or `hosts.*`) allows nothing, and `web.forward` reaches a host's
  loopback only. `web.proxy` (or `web.*`) allows `hosts.proxy`, with
  `all_panes` like every `hosts.*` method.
- **The owner may.** The owner grant has it.
- **Only where the user said so.** `hosts.proxy` is refused, for the
  owner too, unless the host's profile says `pages: host`
  ([remote.md](remote.md#profiles)).
- **Pages on such a host.** There the desktop loads every page of a web
  pane through the host, so `hosts.call` with `web.open` or
  `web.navigate` on that host needs `web.proxy` as well, whatever the
  address (the host's loopback included, for which `web.forward` is not
  asked then).
- **The host has the last word.** What the proxy reaches is bounded by
  `remote.outbound` on the host, whoever asks.
- **Apps and agents.** An app holds it only when its manifest's
  `capabilities` list `web.proxy`; an agent session only when its grant
  lists it.

### `fetch` in script apps

A script app's `fetch` ([termapp.md](termapp.md#fetch)) needs `net.fetch`
in the grant its launch was given, and reaches only the hosts its
manifest's `[net]` lists. `net.fetch` is not a method: the daemon never
sees the requests. The app host reads the grant from the daemon's answer
to `apps.register` (or `grants.narrow`) and checks it, and every request
and redirect against the hosts, before it connects. A manifest that
declares `net.fetch` gets it into the grant `dream app run` and the
desktop ask for; a launch granted less refuses `fetch`. Until the host
knows its grant, `fetch` is refused.

### Saving downloads

A download in a page writes a file to the user's disk, so an app's page
may start one only under one grant entry, `web.download`:

- **Not a method.** It allows no API method; it is what the desktop
  reads before an app's page may ask to save a download. `web.*` holds
  it too.
- **The browser has it.** A web pane is the user's own browser, so its
  downloads always ask, whoever opened the pane. A page an agent opened
  or drives (under `web.inspect`) can start a download, but only the
  user's Save in the pane writes it: no API method answers the prompt.
- **Apps.** An app's page asks only when the app's manifest lists
  `web.download` in `capabilities`; without it the download is refused,
  with a line over the page, and nothing is written. An agent can launch
  an app with it only when the agent's own grant holds it (an app's
  grant is within its launcher's).
- **Always a prompt.** Even with it, nothing is written until the user
  chooses Save, and the file goes only to the downloads folder
  ([settings.md](settings.md#downloads)), under a name that never
  replaces a file.

`crates/app-model/src/manifest.rs` checks that a package's pages may
save downloads only with `web.download` (or `web.*`), and the web smoke
([desktop.md](desktop-internals.md#web-pane-check)) that the example web app, without
it, is refused, while the browser asks and saves.

### What this does and does not protect

The socket is owner-only, so any process of the same user can still
connect directly and act as the owner. Grants confine apps started through
Dreamer's launch, sandboxed scripts, agent sessions, and connections that
narrowed themselves, such as `dream mcp --level`. They are not an OS
sandbox: an app with native code, or an agent's harness, runs with the
user's privileges.
