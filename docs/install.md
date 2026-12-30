# Installing Dreamer

Install the desktop where you want to sit and work. To use a second
machine for builds, experiments, or a whole session, you can
[install just the server over SSH](remote.md#installing-a-server).

| What you need | Supported systems |
| --- | --- |
| macOS | Apple Silicon, macOS 15 or later |
| Linux | x86-64 or ARM64 with glibc 2.39 or later, including Ubuntu 24.04, Debian 13, Fedora 40, RHEL 10 and newer, and Arch Linux and derivatives such as Omarchy |
| Linux desktop | Wayland or X11 and a working Vulkan driver. The server and CLI need neither. |
| Web panes | Dreamer Web on macOS Apple Silicon or Linux x86-64. A remote Linux ARM64 host can still serve a page to a supported desktop. |

Every machine running a session needs [tmux](https://github.com/tmux/tmux)
3.8 or later. Check with `tmux -V`. Use `brew install tmux`,
`sudo apt install tmux`, or `sudo dnf install tmux` as appropriate. If
your distribution has an older package, use Homebrew or build tmux from
a [release](https://github.com/tmux/tmux/releases). The Arch package
includes tmux as a dependency.

The installer tells you if tmux is missing or too old. You can also
open the desktop first. It explains what's missing and opens a session
once tmux is available.

## Install

One command installs the latest release. The macOS and Linux archive
installs run as your user. On [Arch Linux and Omarchy](#arch-linux-and-omarchy)
the default x86-64 install uses `sudo pacman`.

```sh
curl -fsSL https://github.com/probablyrobot/dreamer/releases/latest/download/install.sh | sh
```

The script downloads the release, checks its SHA-256, and installs it:

| | macOS | Linux |
| --- | --- | --- |
| The app | `Dreamer.app` in `/Applications` (or `~/Applications` if you cannot write there) | `~/.local/share/dreamer`, with an entry in your app launcher |
| Commands | `dream`, `dreamerd`, `dreamer-termapp` in `~/.local/bin` | `dreamer`, `dream`, `dreamerd`, `dreamer-termapp` in `~/.local/bin` |

On macOS the app is signed with a Developer ID and notarized by Apple. The
script checks the signature before it installs anything.

On Linux, from 0.16.2, the x86-64 archives and packages each have a build
attestation: a signed statement, kept by GitHub, that this repository's
release workflow built the file from the tagged commit. The script does
not check it. To check a file you downloaded, with the
[GitHub CLI](https://cli.github.com):

```sh
gh attestation verify dreamer-x86_64-unknown-linux-gnu.tar.gz --repo probablyrobot/dreamer
```

The ARM64 Linux files are built on the development Mac, not by that
workflow, so they have a checksum and no attestation.

If `~/.local/bin` is not on your `PATH`, the script prints the line to add
to your shell profile.

### Arch Linux and Omarchy

On Arch Linux and the distributions built on it (Omarchy, EndeavourOS,
CachyOS, Manjaro, and any other whose `/etc/os-release` names `arch` in
`ID` or `ID_LIKE`), the same command installs Dreamer's pacman package
instead, on x86-64:

```sh
curl -fsSL https://github.com/probablyrobot/dreamer/releases/latest/download/install.sh | sh
```

The script downloads `dreamer-<version>-x86_64-unknown-linux-gnu.pkg.tar.zst`,
checks its SHA-256, and runs `sudo pacman -U` on it, so sudo asks for your
password. pacman installs tmux and the libraries Dreamer needs, and puts
Dreamer in `/usr`, in your app launcher, and in `pacman -Q`. If pacman
cannot download a dependency, update the system with `sudo pacman -Syu`
and run the script again.

If Dreamer was installed for your user before, in `~/.local/share/dreamer`,
the script removes that copy once the package is in, so the two do not
compete on your `PATH` or in the launcher. Dreamer Web and your settings
stay. `dream update` keeps an install the way it was made, so to move a
per-user install to the package, run the command above again.

To install for your user alone, as on any other Linux, pass `--user` (or
`--prefix`). That is also what happens on ARM64, where there is no
pacman package, and where there is no sudo or doas.

Then open Dreamer from your launcher, or run `open -a Dreamer` (macOS) or
`dreamer` (Linux). [The desktop app](desktop.md) describes what you see.

To read the script before running it:

```sh
curl -fsSLO https://github.com/probablyrobot/dreamer/releases/latest/download/install.sh
less install.sh
sh install.sh
```

### Options

| Option | Meaning |
| --- | --- |
| `--version V` | Install release `V` instead of the latest |
| `--from FILE` | Install an archive you already have: a `.tar.gz` on Linux, a `.zip` on macOS, a `.pkg.tar.zst` on Arch |
| `--prefix DIR` | Install under `DIR` instead of `~/.local` (for your user alone, on Arch too) |
| `--user` | Arch: install for your user under `~/.local` instead of as a pacman package |
| `--package` | Install the pacman package (the default on Arch) |
| `--app-dir DIR` | macOS: where `Dreamer.app` goes |
| `--enable-service` | Linux: also start `dreamerd` as a systemd user service |
| `--no-web` | Do not add Dreamer Web, which web panes need ([below](#web-pages-in-panes)); on an update, leave an installed one as it is |
| `--web` | Add Dreamer Web with `--from` too, and fail if it cannot be added |
| `--web-from SRC` | Add Dreamer Web from its archive, an unpacked copy, or an address |
| `--no-skills` | Do not write Dreamer's agent skills ([below](#set-up-your-agents)) |
| `--no-rust-target` | Do not add Rust's WebAssembly target with `rustup` |
| `--uninstall` | Remove what the script installed |

Pass options after `sh -s --`:

```sh
curl -fsSL https://github.com/probablyrobot/dreamer/releases/latest/download/install.sh | sh -s -- --version 0.32.0
```

`DREAMER_VERSION`, `DREAMER_PREFIX`, and `DREAMER_APP_DIR` in the
environment do the same as the options.

## Update

```sh
dream update            # install the latest release over this one
dream update --check    # only say whether a newer release exists
dream update --version 0.32.0
```

`dream update` runs the new release's installer into the place Dreamer is
already installed. The installer restarts a running Dreamer server on the
new version (through systemd or launchd when the server runs as its
service; `DREAMER_NO_RESTART=1` leaves it running), and open windows
reconnect to it. This works whether or not `~/.local/bin` is on your
`PATH`. If the server cannot be restarted, the installer says why and
prints the full command to do it yourself. Quit and reopen Dreamer's windows to use the new app too. Your tmux
sessions keep running through an update: Dreamer draws them, tmux owns
them. `dream restart` restarts the server by hand.

On Linux the installer keeps the version you had before, in
`~/.local/share/dreamer/versions/`, and removes older ones.

If the install script installed the pacman package, `dream update` updates
it the same way, with `sudo pacman -U`. If you installed a `.deb` or
`.rpm`, `dream update` leaves it alone and tells you so. Install the newer
package the same way you installed the first one.

`dream hosts upgrade NAME`, run from another machine, does not update a
packaged Dreamer on that host: it installs the server alone, for your
user, and tells you the command to run on the host for the package. See
[A host with its own Dreamer](remote.md#a-host-with-its-own-dreamer).

## Uninstall

```sh
curl -fsSL https://github.com/probablyrobot/dreamer/releases/latest/download/install.sh | sh -s -- --uninstall
```

This stops Dreamer's server and removes Dreamer Web, the per-user install,
and, on Arch, the pacman package (with `sudo pacman -R dreamer`). If you
installed with `--prefix`, `--user`, or `--app-dir`, pass the same option;
then the pacman package is left alone. Your settings in
`~/.config/dreamer` and your tmux sessions are not touched.

## Other ways to install

Every release on the
[releases page](https://github.com/probablyrobot/dreamer/releases) has
these files, each with a `.sha256` beside it.

### macOS, by hand

Download `dreamer-<version>-aarch64-apple-darwin.zip`, unzip it, and move
`Dreamer.app` to `/Applications`. The command-line tools are inside the
app. To put `dream` on your `PATH`:

```sh
mkdir -p ~/.local/bin
ln -s /Applications/Dreamer.app/Contents/MacOS/dream ~/.local/bin/dream
```

### Ubuntu and Debian

For Ubuntu 24.04 or later and Debian 13:

```sh
sudo apt install ./dreamer-<version>-x86_64-unknown-linux-gnu.deb
```

Use the `aarch64` file on ARM64. `apt` installs tmux and the libraries
Dreamer needs. Remove it with `sudo apt remove dreamer`.

### Fedora and RHEL

For Fedora 40 or later, and RHEL, AlmaLinux, or Rocky Linux 10:

```sh
sudo dnf install ./dreamer-<version>-x86_64-unknown-linux-gnu.rpm
```

Remove it with `sudo dnf remove dreamer`.

### Arch Linux

The install script installs the pacman package for you
([above](#arch-linux-and-omarchy)). To install a downloaded one yourself:

```sh
sudo pacman -U dreamer-<version>-x86_64-unknown-linux-gnu.pkg.tar.zst
```

Remove it with `sudo pacman -R dreamer`. To build one from a checkout,
see [Packaging](packaging.md#arch-linux-from-source).

### Any Linux, from the tarball

`dreamer-<triple>.tar.gz` is what the install script uses. With the file
already downloaded:

```sh
sh install.sh --from dreamer-x86_64-unknown-linux-gnu.tar.gz
```

On a system where you manage libraries yourself, the desktop needs xcb,
xkbcommon, Wayland, fontconfig, and a working Vulkan driver. On Ubuntu
24.04 those are:

```sh
sudo apt install tmux libxcb1 libxkbcommon0 libxkbcommon-x11-0 \
  libwayland-client0 libvulkan1 mesa-vulkan-drivers libfontconfig1
```

Dreamer runs on Wayland and on X11.

### A server with no display

`dreamer-server-<version>-<triple>.tar.gz` holds `dreamerd`, `dream`, and
`dreamer-termapp` with no graphical dependencies. You do not usually
install it by hand: `dream hosts install NAME` puts it on a host you reach
over SSH. See [Remote hosts](remote.md).

### Rust developers

`dream` and `dreamerd` build from crates.io; neither needs Zig:

```sh
cargo install dreamer-cli dreamer-server
```

The SDK for writing extensions and apps in Rust is on crates.io:

```sh
cargo add dreamer-sdk
```

See [Extensions](extensions.md) and [the app protocol](app-protocol.md).

## Web pages in panes

Web panes need Dreamer Web, a Chromium component that is kept apart from
the app so the app stays small. The install script adds it in the same
run (about 150 MB to download) on the systems that have one. To leave it
out:

```sh
curl -fsSL https://github.com/probablyrobot/dreamer/releases/latest/download/install.sh | sh -s -- --no-web
```

Without it, Dreamer offers to add it the first time you open a web pane.
You can also run:

```sh
dream web install
dream web status
dream web remove
```

- **If it cannot be added**, the script says so and Dreamer is installed
  all the same. With `--web` the script fails instead.
- **With `--from FILE`** the script downloads nothing you did not ask
  for: pass `--web`, or `--web-from SRC` with an archive, an unpacked
  copy, or an address you already have.
- **`DREAMER_WEB=1`** is the same as `--web`, and `DREAMER_WEB=0` as
  `--no-web`.
- **Updates.** An update (the script again, or `dream update`) keeps an
  installed Dreamer Web when the new version can use it, which is the
  case unless the web engine changed; otherwise it downloads the new
  version's. It adds Dreamer Web if it is missing; `--no-web` leaves
  things as they are. The desktop also checks when it starts, and
  replaces an installed one that does not fit
  ([web-panes.md](web-panes.md#kept-up-to-date)).
- **`--uninstall`** removes it too.

It is available for macOS (Apple Silicon) and Linux (x86-64). The x86-64
Linux packages (tarball, `.deb`, `.rpm`, and Arch) are built with web
panes; Linux on ARM64 has none yet. See [Dreamer Web](web-panes.md#dreamer-web).

## Set up your agents

Dreamer ships skills that teach Claude Code, Codex, and opencode how to
configure Dreamer and build pane apps for you:

```sh
dream skills install
```

The install script does this for you, and `dream update` brings the
skills up to date: for each of the three agents whose directory is here
(`~/.claude`, `~/.codex`, `~/.config/opencode`) it writes Dreamer's
skills into that agent's `skills/` directory, replacing the ones an
earlier version wrote. It makes no directory for an agent you do not
have, so run `dream skills install` yourself after you add one.
`--no-skills` (or `DREAMER_SKILLS=0`) leaves them alone. The script
compares each installed skill with the one the new version ships, writes
only the ones that are missing or differ, and says how many it wrote or
that they were that version's already. `dream skills status` makes the
same comparison and writes nothing. Uninstalling
Dreamer leaves the skills where they are; delete the `dreamer-*`
directories there to remove them.

To let an agent see and drive your panes as well, install the Dreamer
plugin, which bundles those skills with Dreamer's MCP server:

```sh
claude plugin marketplace add probablyrobot/dreamer
claude plugin install dreamer@dreamer
```

[MCP](mcp.md#connect-claude-code-codex-or-opencode) covers Codex,
opencode, other clients, and how much the agent may do.

## Web apps in Rust

Building a web app written in Rust (`dream app build`, see
[termapp.md](termapp.md)) compiles it to WebAssembly, which needs Rust's
`wasm32-unknown-unknown` target. Where [rustup](https://rustup.rs) is
installed, the install script adds that target to your default toolchain
(`rustup target add wasm32-unknown-unknown`, one download), on macOS
and on Linux, for the per-user install and the Arch package alike. It
never installs Rust: without rustup it does nothing, and you can add the
target yourself later. `--no-rust-target` (or `DREAMER_RUST_TARGET=0`)
leaves it out. Installing or running an app that is already built needs
none of this.

A package you install yourself runs no script and leaves your Rust
toolchain as it is: the `.deb` with apt, the `.rpm` with dnf, and the
pacman package with `pacman -U` (downloaded, or built from source). With
one of those, add the target once, as the user who builds the apps:

```sh
rustup target add wasm32-unknown-unknown
```

## Build from source

See [Building Dreamer](building.md).
