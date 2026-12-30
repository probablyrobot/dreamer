# Remote hosts

A build on a machine in the next room, an experiment on a rented GPU,
and a shell on your laptop can all be open in Dreamer at once. Each
session belongs to one host. Switch between them on the same desktop,
with the name of the host to tell you where you're working.

Dreamer streams terminal state and native app views over your existing
SSH connection. Your desktop draws them locally. There's no remote
desktop to capture and no public Dreamer service port to open. Your
system SSH client handles the connection using your own configuration
and keys.

## What runs where

| Part of a remote session | Where it runs |
| --- | --- |
| Shells, builds, jobs, and terminal harnesses | In tmux on the remote host |
| Native app logic, collectors, and daemon-managed conversations | On the remote host |
| Terminal rendering and native app views | On your desktop, from the state sent over SSH |
| Chromium and page JavaScript | On your desktop |
| A web development server you started on the host | On the host, with its loopback port reached through SSH |

Suppose you start a server on `localhost:3000` in a remote shell and
open that address in a web pane in the host's window. Dreamer forwards
the remote loopback address. By default (`pages: local`), ordinary web
requests still leave from your desktop. With `pages: host`, the host's
network handles them. [Pages of a remote host](web-panes.md#pages-of-a-remote-host)
explains the difference.

Disconnecting leaves the remote work running. Dreamer reconnects the
views when the link returns. If a command was in flight, check its
outcome before repeating it. Dreamer won't replay it for you.

## Temporary instances and containers

A container can be a Dreamer host when you can reach **the container
itself** over SSH and run tmux and the server there. A shell opened with
`docker exec` inside a pane on the parent host still belongs to that
parent's tmux session. Use that simpler arrangement if all you need is
a shell inside the container.

1. Provision the instance or container with your usual tools. Give it
   a supported [operating system](install.md), a writable home directory,
   tmux 3.8 or later, and an SSH destination your machine can reach.
   The [headless archive](#installing-a-server) needs no display or GPU.
2. [Connect](#connect-to-a-host) and install the server if prompted.
   Open the host's session and set up the project, dependencies, apps,
   and any harness login you want to use there. Connecting leaves your
   local files and logins on your machine.
3. In a shell **on that host**, run `dream workspace check` with the
   name or path of your [recipe](workspaces.md). A saved
   [environment](environment.md) can bring the settings and installed
   packages. Check the project paths separately.
4. Before destroying the host, save results and source changes to
   storage that will survive it. tmux survives an SSH disconnect. The
   processes end when the machine or container stops.

## Connect to a host

Use a host alias, `user@host`, or an `ssh://` URI. A host you reach with `ssh devbox` needs only that word; for
another destination, give it a name of your own first:

```sh
dream hosts connect devbox           # what `ssh devbox` reaches
dream hosts connect box me@10.0.0.5  # NAME DESTINATION
dream hosts list                     # each host's state, and why one is not live
```

A first connection often fails for one of two reasons. The failed command
names the one to run next, and `hosts list` says which it was:

```sh
dream hosts verify devbox    # host_key or auth: answer SSH's questions here, once
dream hosts install devbox   # not_installed: put this version's server on the host
```

Both work on a host the daemon already knows: one from `hosts.yaml`
([Profiles](#profiles)) or one you tried to connect. For a host you use
often, add a profile and run `dream hosts connect devbox`.

| Command | Does |
| --- | --- |
| `dream hosts connect NAME DESTINATION [--dream PATH] [--remote-tmux PATH] [--remote-socket NAME \| --remote-socket-path PATH] [--auto-reconnect \| --manual]` | Connect and keep the connection. The options name the remote `dream`, the remote tmux, and its tmux server |
| `dream hosts connect NAME [--auto-reconnect \| --manual]` | Connect to the profile of that name in `hosts.yaml`. With no such profile, `NAME` is the destination, as in `ssh NAME` |
| `dream hosts list [--json]` | Every host, its state, the remote daemon, the encryption its connection negotiated ([Encryption](#encryption)), and why a host is not live |
| `dream hosts verify NAME [--wait]` | Answer SSH's questions in this terminal ([First connection](#first-connection)) |
| `dream hosts install NAME [--artifacts DIR] [--yes] [--wait]` | Install the server ([Installing a server](#installing-a-server)) |
| `dream hosts upgrade NAME [--artifacts DIR] [--yes] [--allow-older] [--wait]` | Install and restart the host's daemon ([Upgrading a server](#upgrading-a-server)) |
| `dream hosts reconnect NAME` | Connect again now ([Reconnecting](#reconnecting)) |
| `dream hosts call NAME METHOD [JSON]` | Run one API call on the host, for example `dream hosts call devbox tmux.topology` |
| `dream hosts disconnect NAME` | Close the SSH connection. The remote daemon and its tmux keep running |

`--wait` waits for Enter before the command ends, for windows that close
with their command.

## How it works

The local daemon runs `ssh -T` with the command `dream bridge --stdio` on
the remote host, and the protocol travels over that SSH session's
standard streams ([cli.md](cli.md#bridge), [wire.md](wire.md)).

SSH is the only way between hosts. Dreamer opens no network sockets of its
own, so every byte between your machine and a host is SSH's
encrypted, authenticated channel, under your own SSH configuration and
keys. `cargo xtask policy` (the gate's first stage) fails if product code
uses a TCP or UDP socket. The one exception is a host's pages
([forwards](#forwards) and [pages through a host](#pages-through-a-host)),
all in `crates/server/src/forward.rs`. There the policy allows a listener
only on this machine's 127.0.0.1, and a connection only to the loopback
or, on the host, to an address the host's own `remote.outbound` setting
allowed. Neither is a way between machines: the bytes still travel over
the host's SSH session. The HTTP client is allowed in two files only,
neither of which reaches a Dreamer host: app `fetch`
([dependency-baseline.md](dependency-baseline.md#http-client-fetch-in-script-apps)) and the
`openai` memory embedder ([memory.md](memory.md#openai)), which runs only
when configured.

## The coordinator

The local daemon is the coordinator: it owns outbound connections and
exposes them to local clients through its API (`hosts.connect`,
`hosts.list`, `hosts.call`, `hosts.disconnect`; on the command line,
`dream hosts`, see [cli.md](cli.md#remote-hosts)).

- **Connecting.** `hosts.connect` runs system `ssh` with the command below,
  then performs the ordinary client handshake over the SSH child's pipes,
  allowing 30 seconds for SSH and the remote daemon together. The remote
  `dream bridge --stdio` starts the remote daemon if it is not running.
- **Ownership.** A connection belongs to the local daemon, not to the
  client that asked for it. It stays up after that client (the GUI, or a
  `dream` command) exits.
- **Diagnostics.** SSH's standard error is read separately and never
  parsed as protocol. The last eight lines are kept per host, written to
  the daemon log, and shown in the host's `detail` when it is not live.
- **State.** `hosts.list` reports `connecting`, `live`, `failed`, or
  `closed`, the remote daemon's host, process ID, instance, and version,
  and the time of the last successful exchange. When the connection drops
  (SSH ends, the network goes, the remote daemon stops), the host becomes
  `failed` with the reason, the kind of failure, and SSH's last lines.
  See [Reconnecting](#reconnecting).
- **Forwarding.** `hosts.call` sends one typed call to the remote daemon
  as encoded Protobuf, without decoding it, and returns the encoded result.
  From the user's own clients it runs there with the user's full
  authority. From a connection with a narrow grant (an agent, an app) it
  is sent only for a host that grant names and a method it allows, and
  it travels with the grant (`grants.call`): the remote daemon checks it
  as it checks its own connections, act level included
  ([grants.md](grants.md#remote-hosts)). A remote daemon older than API
  1.96 cannot do that, and a narrow grant's call for it is refused with
  `dream hosts upgrade NAME`. A call for a profile that is not connected
  answers that it is not connected, with `dream hosts connect NAME`.
  Streaming methods (`terminal.subscribe`, `terminal.unsubscribe`,
  `tmux.watch`) are refused there; they go through `hosts.subscribe` and
  `hosts.watch` ([Remote streams](#remote-streams)). `hosts.*` methods are
  refused too: a remote daemon never becomes a path to further hosts.
  A call in flight when the link drops fails and is never sent again, so
  input and actions are never replayed automatically.
- **Disconnecting.** `hosts.disconnect` closes SSH's input; the remote
  bridge ends, and the remote daemon, its tmux, and every pane keep running.
- **Non-interactive.** The daemon has no terminal to prompt on, so it runs
  SSH with `BatchMode=yes`: keys must be available from an agent or an
  unencrypted key file, and the host key must already be known. An
  unknown host key or a passphrase prompt fails with SSH's own message in
  `detail`.

Remote daemons receive none of the local user's keys or grants.

**Survival.** A host's link, its relayed subscriptions, and its automatic
reconnects belong to the local daemon, so they continue when every local
client (the desktop included) has gone. When SSH drops, the remote daemon,
its tmux, and its programs keep running, and the reconnect reaches the
same daemon instance with the same journal. `crates/server/tests/hosts.rs`
checks both.

## First connection

The coordinator's SSH never prompts (`BatchMode=yes`). A host whose key is
not yet known, or whose key needs a passphrase that no agent holds, fails
with `host_key` or `auth` and is not retried. You answer SSH's
questions in a visible connection instead:

- `dream hosts verify NAME` runs your own `ssh -- DESTINATION true`
  in the current terminal. SSH asks its usual questions there, and the
  answers go into your own `known_hosts` and agent. On success it
  asks the coordinator to reconnect; on failure SSH's message stays on
  screen and the host stays as it was. `--wait` waits for Enter before
  ending.
- In the desktop, clicking such a host in the place strip or the sidebar, or "Verify host in a
  terminal…" in the palette, opens a local tmux window running that
  command, so the prompt appears in an ordinary pane.

Dreamer never accepts a host key for you, never turns off host-key
checking, and never stores a passphrase. A changed host key fails exactly
as SSH reports it, with no option to bypass it. For the coordinator to keep
connecting after a passphrase prompt, the key must stay available
non-interactively, for example in an agent; that is your SSH
configuration.

## Installing a server

The coordinator can install this daemon's own server version on a host,
from the headless archives ([packaging.md](packaging.md#headless-server-archive)).
It is one reviewable operation:

1. **Probe.** `hosts.install_plan` runs a fixed script on the host over
   SSH: `uname -s`, `uname -m`, `$HOME`, the installed `VERSION`, if
   any, and whether the host has a Dreamer of its own
   ([A host with its own Dreamer](#a-host-with-its-own-dreamer)). Linux
   x86-64, Linux ARM64, and macOS ARM64 have archives. The
   archive for that target and this exact version is found
   ([Where the archive comes from](#where-the-archive-comes-from)), with
   its size and SHA-256.
2. **Review.** The plan lists every change in plain words, with the
   archive (a file, or the address it is downloaded from), its size and
   SHA-256, and the remote paths. It also says what it leaves as it is
   (`notes`). It has an id.
3. **Install.** `hosts.install` probes again and refuses if the plan is no
   longer the one reviewed: another host, version, archive, or checksum.
   An archive to download is downloaded now, and kept only if its size
   and SHA-256 are the plan's. It streams the archive over SSH's standard
   input to a script that:
   - checks the SHA-256 on the host before unpacking anything;
   - unpacks into `~/.local/share/dreamer/versions/<version>/`, and runs
     the unpacked `dream --version` there;
   - points `~/.local/share/dreamer/current` at it with one atomic rename
     (`mv -T`, or `mv -fh` on BSD).

   A failure at any step leaves the previous version in place and removes
   the partial upload.

### Where the archive comes from

The first of these that applies:

1. **A directory you name:** `--artifacts DIR` (the `artifacts` parameter),
   else `DREAMER_SERVER_ARTIFACTS`. The archive must be there; nothing is
   downloaded. Use this offline, or for an archive you built
   (`cargo xtask package --platform server --target TRIPLE`).
2. **One already on this machine:** in `share/dreamer/server` beside the
   daemon, or kept from an earlier download in `server-archives/` in
   Dreamer's data directory (`~/.local/share/dreamer`, or
   `DREAMER_DATA_DIR`).
3. **This version's release:**
   `https://github.com/probablyrobot/dreamer/releases/download/v<version>/dreamer-server-<version>-<target>.tar.gz`.
   The plan reads the SHA-256 from the `.sha256` published beside it and
   the size from the server, and says it will download it.
   `DREAMER_SERVER_URL` names another place to download from: an address
   (`https://…` or `file://…`) of a directory holding the archives and
   their `.sha256` files, such as a mirror.

A file on this machine is checked against the `.sha256` beside it when the
plan is made. A download is made with `curl` (the daemon opens no network
sockets of its own) into `server-archives/`, and the daemon's log says how
far it got. If its size or SHA-256 is not the plan's, it is deleted and
nothing is installed. Otherwise it is kept, so the next install of this
version to a host of the same kind needs no network.

Nothing outside `~/.local/share/dreamer` on the host changes: no root, no
package manager, no shell profiles. Scripts run under `sh` whatever the login
shell is (`sh -c '<script>' sh <arguments>`), and their variable parts are
quoted arguments, never text pasted into the script.

When a host's profile names no `dream`, the bridge command prefers
`~/.local/share/dreamer/current/bin/dream` and falls back to `dream` on the
remote `PATH`, then to `~/.local/bin/dream`
([Finding `dream` on the host](#finding-dream-on-the-host)).

`dream hosts install NAME [--artifacts DIR] [--yes]` prints the plan, asks
before installing (unless `--yes`), installs, and connects. In the desktop,
a host that failed as `not_installed` or `incompatible` says "click to
install"; the click, or "Install or update the server on a host…" in the
palette, opens a local tmux window running that command.

### A host with its own Dreamer

A host may have Dreamer installed for use at its own screen: from the
install script's pacman package, a `.deb`, or an `.rpm`, with `dream` and
the desktop in `/usr/bin`. Installing or upgrading the server from another
machine never replaces that one. It uses no root and no package manager,
so it cannot; it puts the server alone, with no desktop, under
`~/.local/share/dreamer`, and connections from other machines use that
copy first.

So after `dream hosts upgrade NAME` such a host has two versions: the
daemon runs the new server, and the host's own desktop and the `dream` on
its `PATH` stay at the package's version until you update the package on
the host.

The probe looks for this. It takes the `dream` on the `PATH` of the
host's SSH sessions, follows its links, and, unless it is the server
under `~/.local/share/dreamer` itself, runs its `--version`, looks for
`dreamer` beside it, and asks `pacman -Qqo`, `dpkg-query -S`, or
`rpm -qf` which package owns it. Nothing is changed. The plan then has:

- **`system`**: the `dream` found, its version, the desktop beside it,
  the package manager and package that own it, whether it is the version
  being installed (`matches`), the package this version's release has
  for that manager and architecture (`package_file`, `package_url`), and
  the command that updates it (`update`).
- **`notes`**: the same in plain words, which `dream hosts install` and
  `dream hosts upgrade` print under "not changed by this:" before asking,
  and with `--yes` too.

```text
not changed by this:
  - This host has its own Dreamer 0.21.0 (/usr/bin/dream, pacman's package `dreamer`), installed from a system package, with the desktop /usr/bin/dreamer.
  - It is not replaced: nothing here uses root or a package manager. Only the server (no desktop) goes under ~/.local/share/dreamer, where connections from other machines look first.
  - The host's own desktop and the `dream` on its PATH stay at 0.21.0, which will not match the 0.22.0 daemon this starts there.
  - To update the package too, run this at a terminal on the host; it asks for the sudo password, so it cannot be run from here: dream update --version 0.22.0 (it installs dreamer-0.22.0-x86_64-unknown-linux-gnu.pkg.tar.zst with `sudo pacman -U FILE`, and removes the copy under ~/.local/share/dreamer, so the package is the one used)
```

The command to update depends on what owns the host's Dreamer:

| The host's Dreamer | To update it, on the host |
| --- | --- |
| Dreamer's pacman package (the install script on Arch), x86-64 | `dream update --version V` at a terminal: it runs `sudo pacman -U`, which asks for your password. It also removes the copy under `~/.local/share/dreamer`, so connections from other machines use the package afterwards |
| A `.deb` or `.rpm` | Download this version's package from the release and install it as the first one was: `sudo apt install ./FILE.deb`, or `sudo dnf install ./FILE.rpm`. The plan gives the whole command |
| A package the release has no file for (pacman on ARM64, a package under another name) | The way it was installed; the plan says there is no package to offer |
| An install script's `--prefix`, or `Dreamer.app` | `dream update --version V` |
| Anything else, such as a build from source | The way it was installed |

- If the host's Dreamer is already the version being installed, the plan
  says they match and names no command.
- If it is newer, the plan says so and names no command: update Dreamer
  on this machine instead.
- Once installed, the result repeats in one sentence that the host's own
  Dreamer was not changed, if it is another version (`note` in the
  result of `hosts.install`, and the end of `note` in `hosts.upgrade`'s).
  `dream hosts upgrade NAME` run again says it again.
- `dream hosts list` shows the version of the daemon that is running on
  the host, not the package's. `dream --version` on the host shows the
  package's.

Nothing here runs `sudo` or a package manager on the host. Updating the
package first, at the host, is the other order: when the host has no
copy under `~/.local/share/dreamer`, connections use the package's
`dream`, and there is nothing to upgrade from here.

## Incompatible hosts

A host's daemon that speaks another protocol major version, or comes from
another build family, refuses the coordinator in the handshake, before
`Welcome`. Nothing of the host's (no topology, no snapshot) is decoded.
The host is marked `incompatible`, is never retried by itself, and says
what it is and what this one is. `dream hosts list` shows each live host's
version, protocol, and build family.

The fix is an upgrade. With no usable link to the old daemon, the newly
installed `dream shutdown` stops it on the host; a daemon from another
build is stopped by the process ID in its startup lock. Then the
coordinator connects to the new one.

**A host with the install script's per-user install** (`install.sh`
without root, on Linux other than Arch) keeps Dreamer, desktop included,
under `~/.local/share/dreamer`: the same place the server goes. There
the server alone takes the desktop's place, and `dreamer` on the host no
longer starts. The plan has a step that says so before you agree, and
the result says it again, each with the command that installs the
desktop again at the new version, run on the host:
`dream update --version VERSION`. The earlier version's files stay in
`~/.local/share/dreamer/versions`.

## Upgrading a server

`hosts.upgrade` installs the reviewed plan, then restarts the host's
daemon on it:

1. Install as above.
2. Ask the running daemon to shut down through the link. Its tmux
   sessions, panes, and programs keep running.
3. Reconnect: the bridge starts the new version.

This is a restart, not a handover. Relayed subscriptions end with
`host_restarted`, and views start again from fresh checkpoints. The
result says so, with the daemon's process ID before and after.

- **Same version:** if the same version is installed and running, nothing
  changes.
- **Older version:** if the host has a newer version than this one, the
  upgrade is refused unless `allow_older` is set
  (`dream hosts upgrade NAME --allow-older`).

`dream hosts upgrade NAME [--artifacts DIR] [--yes] [--allow-older]` shows
the plan plus the restart step and asks first. On a host that has Dreamer
from a system package, the package is not upgraded
([A host with its own Dreamer](#a-host-with-its-own-dreamer)). The desktop's "Install or
update the server on a host…", and its "click to install" on a host,
run `dream hosts upgrade NAME`, which installs where nothing is installed.

## Remote streams

- **`hosts.subscribe`** follows a pane on a connected host. The reply and
  the `terminal.records`, `terminal.checkpoint`, and `terminal.end` events
  are exactly those of `terminal.subscribe`, under a subscription id of the
  local connection. `terminal.unsubscribe` ends it and unsubscribes on the
  host.
- **`hosts.watch`** returns the host's topology, then sends it as
  `tmux.topology` events after every change. The coordinator renumbers
  revisions, so they keep increasing across reconnects and remote
  restarts. One topology watch (local or a host) per connection.

**When SSH drops.** The local subscription stays open while the host
reconnects ([Reconnecting](#reconnecting)). On the new link the
coordinator subscribes again, resuming after the last record it
delivered. The remote daemon kept running and its mirror stayed valid, so
its journal replays only what was missed. tmux is not captured again and
no checkpoint is sent. Records already delivered are not sent twice.

When it cannot resume, the subscription ends with a reason, and the client
subscribes again for a fresh checkpoint:

| End reason | When |
| --- | --- |
| `host_restarted` | The remote daemon restarted (new instance), so its journal is gone |
| `connection_lost` | The remote daemon lost its tmux connection (new epoch) |
| `lagged` | The remote journal no longer holds the missed records, or the local client fell behind the relay |
| `pane_closed` | The pane no longer exists on the host |
| `host_lost` | The host was disconnected, or failed in a way that is not retried |

Relayed data waits in bounded queues: up to 1024 items per relay, and up
to 4096 per remote subscription that arrived before its reply. A relay
that overflows them ends as `lagged` rather than holding up other panes on
the same host.

`crates/server/tests/hosts.rs` follows a remote pane through the
coordinator into a replica and cuts SSH under it while the pane keeps
printing. The replica catches up from the journal with no second
checkpoint and matches the remote mirror. Killing the remote daemon then
ends the subscription with `host_restarted`. A second test keeps a host's
topology updating across a cut.

`cargo xtask bench remote` times key to echo in a host's pane through
this path, split into the link, the host's processing, and the rest.

## Forwards

A web pane in a host's window shows a page on that host's own loopback
(a dev server on `localhost:3000`) through a forward over the host's
existing SSH connection ([desktop.md](web-panes.md#pages-of-a-remote-host)).

The loopback is read as Chromium reads it: `localhost` and any name under
`.localhost`, with or without a trailing dot; `127.x.y.z` and the short
and numeric forms of it (`127.1`, `2130706433`, `0x7f.0.0.1`); `0.0.0.0`;
and `[::1]` however it is written. All of them are the host's loopback
and go through the forward. An address this reading is not sure of (user
information, percent-encoding, or other characters in the host) is not
loaded for a host's window at all: its pane shows its placeholder text,
as in a terminal. So no page of a host's window reaches this machine's
own loopback services.

- **`hosts.forward`** `{name, port}` returns a port on this machine's
  127.0.0.1 (ephemeral, chosen by the system) that reaches `port` on the
  host's loopback (127.0.0.1, else ::1). Nothing is bound on any other
  address, here or on the host, and the host side only connects.
- **Holds.** The forward is held by the calling connection until
  `hosts.unforward` `{forward}` or until that connection closes. Holds of
  one host port share one listener, which closes, with every connection
  through it, when its last hold goes. `hosts.unforward` of the last hold
  returns once the port is closed.
- **Streams.** Each connection accepted on the local port becomes a
  stream on the host's link: `forward.open` `{port}` on the host's daemon
  connects there, `forward.write` carries the browser's bytes (with `eof`
  for the end of its side), the host's bytes come back as `forward.data`,
  and `forward.close` ends the stream. `forward.*` are the coordinator's:
  the owner grant only, and never forwarded by `hosts.call`. A host's
  streams close with the connection that opened them; when the link drops,
  connections through the forward close, and new ones use the next link.
- **Terminal output first.** Data from the host travels only within the
  credit the coordinator gives as it passes data on (`forward.ack`, at most
  2 MiB per stream; a host older than 0.18.0 caps it at 128 KiB, about
  10 MiB/s for one download at 10 ms round trip), as bulk records that the host's daemon writes only
  when no terminal record, reply, or other frame is waiting. Data to the
  host goes one 16 KiB `forward.write` at a time per stream. A busy
  forward therefore never queues terminal records behind it; what remains
  is SSH's own buffering of the data already in flight.
- **Grants.** The owner may forward. A narrow grant needs `web.forward`
  ([grants.md](grants.md#reaching-a-hosts-loopback)).

## Pages through a host

A forward reaches one port of a host's own loopback. A proxy reaches
whatever the host can: a site on its network, a name only its DNS knows.
The requests travel over the host's existing SSH connection, as forward
streams do, and leave from the host's daemon. Nothing listens on any
network, and no second SSH connection is made.

- **`hosts.proxy`** `{name}` returns a port on this machine's 127.0.0.1,
  a user name, and a secret. The port speaks HTTP proxy: `CONNECT
  host:port` for https and WebSockets, and absolute-form requests (`GET
  http://host/path`) for plain http. Give it to a browser or to
  `curl --proxy http://dreamer:SECRET@127.0.0.1:PORT`.
- **The secret.** Any process on this machine can connect to a loopback
  port, so every request must carry the secret in `Proxy-Authorization`
  (Basic, with the user name returned). It is 256 random bits, made when
  the host's listener starts, kept in memory, and given only to callers
  of `hosts.proxy`. A request without it is answered 407 and opens
  nothing. A new listener has a new secret.
- **Names resolve on the host.** The host's daemon looks the name up with
  the host's resolver and connects from there, so `localhost` is the
  host's own.
- **The host decides what it connects to.** `remote.outbound` in the
  host's `dreamer.yaml` ([settings.md](settings.md#what-a-host-connects-to)):
  `any` (the default), `loopback`, or a list. The rule is asked about
  each address a name resolves to. A refused target is answered 403 with
  the host's name and the setting; one that does not answer, 502.
- **What the proxy can read.** A `CONNECT` tunnel carries TLS it cannot
  read. A plain http request is read to send it on: the proxy's own
  headers are removed, and the origin is asked to close after its
  response, so each plain request is checked on a connection of its own.
- **Holds, streams, and order.** As for a forward: held by the calling
  connection until `hosts.unforward` or until it closes, one listener
  per host shared by its holds, the same credit per stream, and terminal
  output always first on the link.
- **The profile decides whether there is one.** `hosts.proxy` is refused
  for a host whose profile in `hosts.yaml` does not say `pages: host`
  ([Profiles](#profiles)), whoever asks: sending a pane's traffic through
  another machine is something the user wrote down. A host connected
  with a destination and no profile is never proxied. `hosts.list`
  reports the key as `pages_through_host`.
- **Grants.** The owner may. A narrow grant needs `web.proxy`
  ([grants.md](grants.md#loading-pages-through-a-host)); `web.forward`
  does not include it.

The desktop's web panes in such a host's window load every page this way
([web-panes.md](web-panes.md#pages-of-a-remote-host)).

`crates/server/tests/hosts.rs` loads a page through a proxy behind a
stand-in SSH, as a plain request and through a tunnel, byte for byte;
checks that a request without the secret, or with another, gets 407; that
a port nobody listens on gets 502; that `remote.outbound: loopback` and a
list that leaves the target out get 403 while the loopback still loads;
that a connection with `web.forward` alone is refused, and the owner too
until the profile says `pages: host`; and that the listener closes with
its last hold and the next has a new secret.

`crates/server/tests/hosts.rs` forwards a port through a stand-in SSH:
four 8 MiB pages at once arrive byte for byte while terminal echoes on
the host stay on time, the listener refuses connections from this
machine's other addresses, a second hold shares the listener, and the
listener closes with its last hold and with a closed connection's holds.
A connection without `web.forward` is refused.

## Profiles

Hosts can be defined in `hosts.yaml` in the configuration directory
(`~/.config/dreamer/hosts.yaml`, or under `DREAMER_CONFIG_DIR`):

```yaml
hosts:
  - name: devbox                  # the label; unique
    destination: devbox           # SSH host alias, user@host, or ssh:// URI
    dream: ~/.local/bin/dream     # optional; default: found on the host (see "Finding dream on the host")
    tmux: /usr/bin/tmux           # optional remote tmux executable
    tmux_socket: work             # optional; or tmux_socket_path, not both
    workspace: default            # optional workspace namespace
    tags: [work, linux]           # optional, for grouping
    reconnect: auto               # auto (default) or manual
    pages: local                  # local (default) or host: where its windows' web pages load from
```

`pages: host` sends every request of the web panes in that host's
windows through the host ([Pages through a host](#pages-through-a-host));
`local` loads them from this machine, except a page on the host's own
loopback, which is reached through a [forward](#forwards).

Profiles hold no credentials. Unknown keys and invalid values are errors
with the file, line, and column; `hosts.list` reports such an error in
`profiles_error` and still lists hosts connected directly. The daemon reads
the file on every `hosts.list`, `hosts.connect`, and `hosts.reconnect`, so
edits take effect without a restart.

`hosts.connect` with only a name connects to that profile. `hosts.list`
shows every profile (`not connected` until first used), then hosts given
directly with a destination, which reconnect only when asked unless
`auto_reconnect` is set.

## Reconnecting

Every failed attempt is classified, and only a `transient` failure is
retried by itself:

| Failure | Seen as | Retried automatically |
| --- | --- | --- |
| `transient` | Network errors, SSH ending, the remote daemon going away | Yes, under `reconnect: auto` |
| `auth` | SSH says `Permission denied`, `Too many authentication failures`, or `No more authentication methods` | No |
| `host_key` | `Host key verification failed`, a changed host identification, or no matching host key type | No |
| `incompatible` | The remote daemon rejects the handshake (protocol or build family). The detail names both sides' version, protocol, and build family, and the fix: `dream hosts upgrade NAME` | No |
| `not_installed` | The remote shell cannot find `dream` (exit status 127 or `command not found`), or `ssh` itself cannot be run | No |

Retries wait 1 s, doubling to at most 60 s, with up to a fifth taken off at
random so hosts that dropped together do not retry together. The status
shows the failed attempts and the next retry time. A failure that is not
retried stays until `hosts.reconnect` (`dream hosts reconnect NAME`), so a
refused login never becomes a loop. `hosts.disconnect` cancels any pending
retry. A reconnect reaches the same remote daemon if it kept running; the
remote side's `remote_instance` changes only when that daemon restarted.

## Encryption

Everything between this machine and a host travels inside one connection
of your system's OpenSSH: API calls, terminal streams, forwards, and
pages loaded through the host. Dreamer has no transport or cryptography
of its own, so the encryption is what your `ssh` and the host's `sshd`
negotiate, under your SSH configuration.

`dream hosts list` shows what was negotiated for each live host, in
OpenSSH's own names:

```text
devbox (devbox) live: dreamerd pid 4172 on devbox ...
  encryption: key exchange mlkem768x25519-sha256 (post-quantum), cipher chacha20-poly1305@openssh.com
```

With `--json` (and in `hosts.list`) these are the host's `kex`, `cipher`,
and `kex_post_quantum`. The cipher is the one for what the host sends.

A key exchange counts as post-quantum when it is one of OpenSSH's hybrids:
`mlkem768x25519-sha256`, which OpenSSH 10.0 and later prefer, or
`sntrup761x25519-sha512` (also named `sntrup761x25519-sha512@openssh.com`),
the default from 9.0. A connection that got another one is marked, with
what to do about it:

```text
oldbox (oldbox) live: dreamerd pid 911 on oldbox ...
  encryption: key exchange curve25519-sha256 (not post-quantum), cipher chacha20-poly1305@openssh.com
  to get a post-quantum key exchange, update OpenSSH on the host: 9.0 and later negotiate one by default
```

The same holds for this machine's OpenSSH (`ssh -V`), and for a
`KexAlgorithms` line in an SSH configuration on either side that leaves
the hybrids out.

Dreamer only reports this. It learns it by running the connection's `ssh`
with `-v` and reading two of the lines OpenSSH then prints as it connects
(`kex: algorithm:` and `kex: server->client cipher:`); the rest of that
output is discarded. It does not read or change your SSH configuration,
and passes no option that affects what is negotiated. To see the same
lines yourself:

```sh
ssh -v devbox true 2>&1 | grep 'kex:'
```

When there is nothing to read, the line is `encryption: not known (ssh did
not report it)` and the three fields are absent. That says nothing about
the connection, good or bad. It happens when your SSH configuration shares
connections (`ControlMaster`) and this one reused an existing connection,
which negotiates nothing of its own; with an `ssh` that prints no such
lines; and when the local daemon is older than API 1.99. Through a jump host
(`ProxyJump`), what is shown is the connection to the host itself, not the
one to the jump.

To refuse anything but a post-quantum key exchange, say so in your own
`~/.ssh/config`. Dreamer never writes this for you:

```text
Host devbox
    KexAlgorithms mlkem768x25519-sha256,sntrup761x25519-sha512,sntrup761x25519-sha512@openssh.com
```

A host whose `sshd` offers none of these then fails to connect, in
Dreamer as in `ssh devbox`, with SSH's own message in the host's status
(`Unable to negotiate ... no matching key exchange method found`). Remove
from the list a name your `ssh` does not know (`ssh -Q kex` lists the ones
it does): before 9.9 that is `mlkem768x25519-sha256`.

## The SSH command

`client::ssh::command` builds it, and `client::ssh::link_command` adds
`-v` for the connection the daemon keeps ([Encryption](#encryption)). For
a host alias `devbox` whose profile names `dream: ~/.local/bin/dream`:

```text
ssh -T -a -x -o BatchMode=yes -v -- devbox '~/.local/bin/dream bridge --stdio'
```

When no `dream` is named, the remote command is a short `sh -c` script
instead. It runs the first `dream` it finds, with the same arguments.

### Finding `dream` on the host

In order: `~/.local/share/dreamer/current/bin/dream` (what
`dream hosts install` puts there), `dream` on the remote `PATH`, and
`~/.local/bin/dream` (where the desktop app links it). The last is there
because a command run over SSH gets the host's bare `PATH`, without what
your shell's start-up files add, so a `dream` that works in a terminal
on the host can still be missing from it. For any other
place, pass `--dream PATH` or set `dream:` in the profile.

| Part | Why |
| --- | --- |
| `-T` | No PTY: the session is a byte pipe |
| `-a`, `-x` | No agent or X11 forwarding |
| `-o BatchMode=yes` | SSH fails instead of prompting (the daemon has no terminal) |
| `-v` | Only on the connection the daemon keeps: SSH says what it negotiated ([Encryption](#encryption)); the rest of its debug output is discarded |
| `--` | Ends options; the destination cannot be read as one |

Everything else comes from your SSH configuration: host aliases,
keys, agents, `known_hosts`, `ProxyJump`, and connection sharing. Dreamer
never disables host-key checking, enables agent forwarding, or edits SSH
configuration. Credentials stay in your SSH facilities.

The destination must be non-empty, must not start with `-`, and must not
contain whitespace or control characters. `user@host` and `ssh://` URIs are
accepted.

### Two escaping layers

1. **Local arguments.** `ssh` is started from an argv, never through a
   local shell.
2. **The remote command.** sshd passes the command string to the remote
   user's login shell. The command is built from words, each quoted for a
   POSIX shell: bare when it contains only letters, digits, and `-_./:=@%+,`,
   otherwise in single quotes with any `'` written as `'\''`. A remote
   executable path that starts with `~/` keeps that prefix bare so the
   remote shell expands it to the remote home.

Words with control characters (such as a newline) are refused, since no
remote shell quotes them portably. The remote login shell must accept POSIX
single-quote syntax (sh, bash, zsh, dash, and fish do).

The remote command is fixed: the remote `dream`, `bridge --stdio`, and the
remote daemon's tmux options (`--tmux`, `--tmux-socket`,
`--tmux-socket-path`). Application data never goes into these arguments.
Without `tmux_socket` or `tmux_socket_path` in the host's profile, the
remote daemon drives what its own `dreamer.yaml` chooses: Dreamer's own
server on that host (`tmux -L dreamer`) by default.

`crates/client/tests/ssh.rs` runs the generated argv through a stand-in
`ssh` that hands the command to `/bin/sh -c`, as sshd does, and checks that
the remote side receives exactly the original words for a socket name full
of quotes, `$(…)`, backquotes, globs, and separators.

## Acceptance through real OpenSSH

`cargo xtask remote-acceptance` runs the remote cases below through
real OpenSSH on this machine, with nothing of your own SSH setup
involved:

- **Setup:** an unprivileged `sshd` listens on a free loopback port. It
  has a generated host key and accepts only a generated client key, with
  its own `sshd_config`, `known_hosts`, and client config.
- **Privacy:** its sessions get a private HOME and private daemon
  directories through `SetEnv`. Before installing anything, the run
  checks that the session's HOME really is the private one.
- **Cases:**
  - probe and plan;
  - install this build's server archive;
  - connect with no PTY and no listener;
  - the key exchange and cipher in the host's status, which are the ones
    this OpenSSH names for the same destination with `ssh -v`;
  - cut SSH under a followed pane, which resumes from the journal with no
    second checkpoint and the same remote daemon;
  - input sent while the link is down, which is never replayed;
  - a new view's megabyte checkpoint while timing small calls, to show
    there is no starvation;
  - a page served only on the host's loopback, fetched through a
    forward (`hosts.forward`) byte for byte while the host's terminal
    output is timed, and the forward closed with its hold;
  - a remote daemon restart, which ends the view with `host_restarted`.
- **Cleanup:** everything started from the private directory is stopped,
  and the directory is removed.

It needs `sshd` (on Linux, the `openssh-server` package). The pre-push
gate on macOS runs it on ARM64 Linux in a container, as root;
the weekly Linux workflow (`.github/workflows/full.yml`, also run on
version tags and on demand) runs it on x86-64 as an unprivileged user.
Incompatible-build cases run against a stand-in SSH in
`crates/server/tests/hosts.rs`.
