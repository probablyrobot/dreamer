# The macOS gate in a guest

The macOS gate's on-screen stages open real windows and need them drawn
and in front. On the Mac you work on, that means an unlocked screen and
hands off the keyboard for the length of a run: a locked screen, a screen
saver, or another app in front leaves those stages "not run".

With a guest configured, the gate builds everything on the Mac as before
and opens the windows in a virtual Mac instead. The Mac's own screen can
be locked or in use; the stages pass or fail on what the guest drew.

The guest is a [tart](https://tart.run) virtual machine (Apple's
Virtualization framework) on the same Mac.

## Turning it on

```sh
git config dreamer.gate-guest NAME     # the virtual machine's name in tart
```

| Setting | Meaning | Default |
| --- | --- | --- |
| `dreamer.gate-guest` | The virtual machine that shows the on-screen stages | none: the stages run on this Mac's screen |
| `dreamer.gate-guest-user` | The account in the guest | your user name on the Mac |
| `dreamer.gate-guest-tmux` | tmux in the guest | `tmux`, looked up in `~/.local/bin`, `/opt/homebrew/bin`, `/usr/local/bin`, then the guest's `PATH` |

`DREAMER_GATE_GUEST` names the guest for one run and wins over the git
setting; set but empty, it runs the stages on this Mac's screen.

The settings are in the clone's git configuration, so they are yours and
never committed.

## What runs where

| Stage | On the Mac | In the guest |
| --- | --- | --- |
| `policy` to `gui`, `arm64` | all of it | nothing |
| `bundle` | builds, signs, and verifies the bundle | launches it to a presented frame |
| `matrix`, `cache`, `live`, `input`, `workspace`, `clipboard`, `screens`, `preview`, `remote` | builds the executables | all of the check |
| `web` | clippy with the web feature, the bundle and the Dreamer Web component, adding the component with the bundle's `dream`, and the WebAssembly example | every page drawn |
| `package` | the release packages, adding Dreamer Web away from the tree, and verifying what is in the app's zip | unpacks the zip and launches the app |

`cargo xtask release` and `cargo xtask web smoke --packaged` draw the
signed packages' pages in the guest too.

A stage's result line and its entry in the gate report name the guest and
its macOS version:

```
gate: input    passed    9120 ms  (in guest NAME, macOS 27.3)
```

```json
{ "name": "input", "result": "passed", "millis": 9120, "command": "...", "guest": "guest NAME, macOS 27.3" }
```

## How it works

- The gate starts the guest when the first on-screen stage needs it
  (`tart run NAME --no-graphics`, so no window opens on the Mac) and
  stops it at the end if it started it. A guest that is already running
  is used as it is, unless it does not show this clone's `target/gate`:
  then it is restarted.
- `target/gate` is shared with the guest, read and write. The gate makes
  a link in the guest so that the folder has the path it has on the Mac,
  because the executables and `xtask` carry that path. The guest's
  account therefore needs your user name, or the path has to exist there
  for it to make the link in.
- The gate copies its own `xtask` into `target/gate/guest/` and runs
  `xtask gate-stage NAME DIR` in the guest over SSH. That command does
  the on-screen part of one stage from what is already built: it runs no
  compiler and none of the developer tools.
- The web stage's bundle and component are copied to the guest's own
  disk for the run, so Chromium runs from a local disk as an installed
  app does.
- While a stage runs, the gate keeps the guest's user marked as active,
  and captures its screen a few times a second. A guest with
  no window on the Mac stops refreshing its display when nothing reads
  it, and windows then stop repainting a few seconds into a stage.
- A guest goes on saying that a name is not in a shared folder after
  the Mac has made it there. Before each stage the gate writes and
  removes a file, from the guest, in the folders the Mac builds into,
  which makes the guest look again.
- One gate run uses a guest at a time; a second run waits for it.

The guest's SSH host key is kept in `target/gate/guest/known_hosts`, apart
from your own known hosts.

## Preparing a guest

Once, by hand, in the guest:

1. Make its account with your user name on the Mac.
2. Turn on Remote Login (System Settings > General > Sharing) and put
   your public key in `~/.ssh/authorized_keys`.
3. Log the account in automatically (System Settings > Users & Groups),
   and set Lock Screen > "Require password after screen saver begins or
   display is turned off" to Never. The gate refuses a guest whose screen
   is locked.
4. Allow screen recording for what SSH starts: in System Settings >
   Privacy & Security > Screen & System Audio Recording, add
   `/usr/libexec/sshd-keygen-wrapper` with the + button (it is not
   listed until added) and switch it on.
5. Install `tmux` and `git` where the gate looks (`~/.local/bin`, or
   Homebrew). The clipboard stage's environment check runs `git`. A bare
   macOS has neither, and its `/usr/bin/git` only offers to install the
   developer tools.
6. Leave no app open in front, and turn off "Reopen windows when logging
   back in": a window in front of a stage's window stops it repainting.

The guest needs no Rust, no Xcode, and no copy of the repository.

## What it does not show

- A guest draws more slowly than the Mac. A check with a short time
  limit can fail there and pass on a second run: the web stage's page
  snapshot under the palette, which the app waits 400 ms for, has.

- The guest's display is not wide-gamut and its GPU is virtual. The web
  stage's Display P3 check is not run there (nor on a Mac whose display
  is not wide-gamut).
- Evidence from a guest is evidence for that guest's macOS version, named
  in the report. It is not a run on the Mac's own display and GPU.
