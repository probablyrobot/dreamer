# Building Dreamer

This guide is for working on Dreamer itself, from the headless server
and app runtime to the native desktop. If you're building a tool *in*
Dreamer, [install a release](install.md) and start with [Apps](apps.md).
The built-in TypeScript templates need no Rust toolchain.

## Prerequisites

- **Rust**, through [rustup](https://rustup.rs). The toolchain version
  comes from `rust-toolchain.toml`; rustup installs it on first use.
- **tmux 3.8 or later.** If your system's tmux is older, `cargo xtask deps
  tmux` builds the pinned one and prints its path; set `DREAMER_TMUX` to
  it.
- **macOS:** full Xcode with the Metal toolchain:

  ```sh
  xcodebuild -downloadComponent MetalToolchain
  ```

- **Ubuntu 24.04:**

  ```sh
  sudo apt install build-essential pkg-config libfontconfig-dev \
    libfreetype-dev libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev \
    libx11-xcb-dev libxcb1-dev libvulkan-dev
  ```

  Building the pinned tmux also needs `libevent-dev libncurses-dev bison`.

## Build and test

```sh
cargo xtask doctor          # checks the tools above and says what is missing
cargo xtask deps prepare --locked # fetches and builds the pinned native dependencies
cargo build --workspace --locked
cargo test --workspace --locked
```

`deps prepare` downloads the fonts, Zig, and the libghostty-vt source,
checks each against the SHA-256 pinned in `deps/baseline.toml`, and builds
the library into a cache in your home directory. Later builds are offline.
[The dependency baseline](dependency-baseline.md) lists every pin.

To build only the four executables:

```sh
cargo build --locked -p dreamer-app -p dreamer-server -p dreamer-cli -p dreamer-termapp
```

Run the desktop from the checkout with `cargo run --locked -p dreamer-app`.

Web panes (macOS arm64 and Linux x86-64) are the `web` feature of
`dreamer-app`. On macOS building it needs one more step, `cargo xtask
deps web`, which fetches the pinned Chromium Embedded Framework; on
Linux it builds as is (`cargo build --locked -p dreamer-app --features web`), and
Chromium comes at run time from the Dreamer Web component. `cargo xtask
deps web` then `cargo xtask web bundle` builds the desktop with web panes
and that component ([desktop.md](web-panes.md#a-build-with-web-panes)).

## The layout

| Path | What it is |
| --- | --- |
| `crates/app` | `dreamer`, the desktop client |
| `crates/server` | `dreamerd`, the headless daemon |
| `crates/cli` | `dream`, the command-line interface |
| `crates/tui-runtime` | `dreamer-termapp`, the runtime for apps in panes |
| `crates/sdk` | `dreamer-sdk`, for extensions and apps written in Rust |
| `crates/api`, `schema/` | The shared API and generated bindings |
| `crates/providers` | Harness protocols and one-shot provider adapters |
| `crates/app-model`, `crates/app-script`, `crates/view-tree` | App behavior, sandboxed TypeScript, and native component trees |
| `crates/web-engine`, `crates/web-component` | Chromium integration and its installable component |
| `crates/tmux-backend`, `crates/mirror`, `crates/replica` | Process/layout control, terminal state, and client replicas |
| `crates/environment`, `crates/workspace-config` | Versioned setup and configuration |
| `crates/*` | The other libraries those programs are built from |
| `xtask` | Build tooling: `cargo xtask <command>` |
| `packaging` | The install script, package templates, and icons |
| `examples/apps` | Example pane apps |
| `docs` | This documentation |

The headless crates (daemon, CLI, app runtime) build without any GUI,
font, or GPU dependency. `cargo xtask headless --check` enforces that.

## Checks before you push

```sh
cargo xtask hooks install   # once per clone
```

This points git at the hooks in `.githooks/`:

- **pre-commit** runs `cargo xtask gate --staged` on exactly what is
  staged: formatting, lints, tests, and, on a desktop, checks that drive
  real windows.
- **pre-push** runs `cargo xtask gate --full`, which adds the release
  package and, on a Mac with Docker, the headless tests on ARM64 Linux in
  a container.

A change to the project's own documentation alone builds and tests
nothing: files under `docs/`, the Markdown files at the top of the
repository, `LICENSE`, and `NOTICE`. No build reads them. Both hooks then
run only the policy, plugin, and formatting checks, and the pull
request's Linux job is skipped. Markdown inside a crate or a plugin (a
skill, a crate's README) is shipped, so a push that changes it runs
everything.

Reports are written to `target/gate/<platform>/<tree>-<mode>.json`. A
check that needs a display records "not run" when the screen is locked;
it does not pass silently. A window check that fails says how the
desktop exited and quotes the last lines it wrote, to standard error
(which the desktop keeps in its log when no terminal reads it) and to
standard output; a check that ran out of time names what it was waiting
for.

On a Mac, the checks that drive windows can run in a virtual Mac instead
of on your screen, so that the screen can be locked or in use while they
run: see [mac-gate-guest.md](mac-gate-guest.md).

Pull requests run formatting, lints, the build, and the tests on x86-64
Linux in GitHub Actions. The slower Linux checks run weekly, on version
tags, and on demand.

## Benchmarks

```sh
cargo xtask bench headless [--panes N] [--history LINES]  # daemon: memory, key to echo, tiers, typing under load
cargo xtask bench headless --panes 1000 --linux           # the same in the gate's ARM64 Linux container
cargo xtask bench busy [--panes N] [--idle M [--sessions S]]  # typing under load, split between tmux and the daemon
cargo xtask bench streams [--panes N] [--corpus NAME]... [--seconds S]  # cost of replayed byte corpora
cargo xtask bench tiers [--panes N] [--stream text|escape] [--rate KIB]  # a pane's cost in each tier
cargo xtask bench memory [--scenario NAME]... [--seconds S] [--warm-memory M]  # memory under pressure
cargo xtask bench extensions [--panes N] [--without PART]  # typing next to slow and stalled extensions
cargo xtask bench remote [--samples N] [--container [--netem SPEC]]  # key to echo through a host
cargo xtask bench gui [--panes N] [--visible N] [--load text|escape|image] [--backend wayland|x11]  # the desktop: launch, paint, key to echo
cargo xtask bench compare [--terminal NAME]... [--frames off|on|always] [--seconds S]  # next to other terminals (Linux)
cargo xtask bench report target/bench/<workload>-*.json   # result files as Markdown tables
```

Each workload builds release binaries and runs them against a private
tmux server and private daemon directories, never yours. It prints a
table and writes `target/bench/<workload>-<time>.json`, which records the
machine (model, CPU, cores, memory, system) and the revision (commit,
uncommitted changes, build profile, toolchain, tmux, and the pinned
libghostty-vt). Quote numbers with that machine and revision.

`--debug` runs the debug binaries instead: a check that the harness works,
never a measurement, and its results say so. CI runs it on every pull
request and discards the numbers.

To see where time goes in a running daemon, turn on its
[diagnostics](daemon.md#diagnostics).

## Packages and releases

[Packaging](packaging.md) covers building the macOS app, the Linux
archives and packages, and making a release.
[The Linux desktop gate](linux-desktop-gate.md) covers collecting evidence
that windows render on a real Linux display.

## Where the permission model is tested

[Grants](grants.md) says what each connection may do. These tests hold
the daemon to it, each against a real tmux on a private socket:

- `crates/server/tests/agent_tools.rs` checks this against a real tmux: an
  observing agent reads and searches a pane it did not create without being
  asked and is refused acting; at `own`, typing into another pane is
  refused; at `elsewhere`, typing waits for an approval, is refused when
  denied, works once allowed for the pane, and closing still asks and times
  out as denied; a person's keystroke ends the agent's lease.
- `crates/cli/tests/cli.rs` (over MCP) and `crates/cli/tests/pi_profile.rs`
  (Dreamer's pi extension) check this against a real tmux: an agent at `own` (over MCP) or
  `elsewhere` (in pi) opens an app beside a pane it created and owns the
  new pane; over MCP at `own` it is refused beside a pane it did not
  create, and refused an app that needs a method it lacks; at `observe`,
  installing and launching are refused in both.
- `crates/tui-runtime/tests/web_app.rs` checks this against a real tmux:
  the example web app, granted `tmux.topology`, lists the panes through
  `apps.call`; `terminal.list` and `actions.submit` are refused, as are a
  subscription, publishing, narrowing, and `daemon.shutdown`; a pane
  without an app is not found; a narrowed connection may not call
  `apps.call`; and after the app quits, its calls are refused.
- `crates/server/tests/web.rs` checks this against a real tmux: an agent
  without `web.inspect` is refused `web.read`; with it, reading passes the
  grant at `observe` and clicking does not, at `own` clicking in the user's
  page is refused, and typing in its own page is routed to the desktop. With
  no desktop the call fails at once, and a desktop that does not show the
  pane says so to the caller. `crates/tui-runtime/tests/web_app.rs` checks
  that a web app's bridge is refused `web.read` without it.
- `crates/server/src/grants.rs` and `crates/server/tests/hosts.rs` check
  that a connection with `hosts.*` and every pane, but not `web.forward`,
  is refused both `hosts.forward` and a `web.open` of `localhost:PORT` on a
  host.
- `crates/cli/tests/cli.rs` launches a probe app into a real tmux pane. It
  registers, reads its own pane, is refused another pane, `daemon.shutdown`,
  and launching an app, and cannot register twice. An expired ticket and a
  process outside the pane are refused. The ticket appears in no process's
  argv, the pane, tmux's environment, options, or window names, or the
  daemon log.
