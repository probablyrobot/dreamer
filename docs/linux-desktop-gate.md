# Linux desktop gate

Hosted CI can build and test Dreamer on Linux, but it cannot show that a
window renders on a real display. That evidence comes from a person running
`cargo xtask gate linux-desktop` in a graphical session on a Linux machine.
Run it when a change touches rendering, input, windows, or the clipboard
on Linux, and before a release.

## What it does

1. Prepares the pinned native dependencies and builds debug `dreamer`,
   `dreamerd`, and `dreamer-termapp`.
2. For each display backend:
   - **Wayland:** runs with the session's `WAYLAND_DISPLAY`. This must be a
     native Wayland compositor, not XWayland.
   - **X11:** runs with `WAYLAND_DISPLAY` removed so GPUI connects to
     `DISPLAY`. Under a Wayland desktop that is XWayland, which counts as X11
     evidence only.
3. Launches `dreamer --smoke` on the built-in demo, on every snapshot
   fixture, and on the renderer text matrix in
   `crates/terminal-render/fixtures`. Each matrix fixture must also paint
   the statistics listed in its `expected.txt` (runs, wide cells,
   decorations, backgrounds, and cursor shape). A run passes only if the
   app reports the expected backend and presents a frame. A session
   without a display server fails instead of drawing nothing.
4. Runs the input smoke (`dreamer --smoke-input`, see [input.md](input.md)) on
   each backend against an isolated tmux server and daemon. It types and
   commits an IME composition, then clicks and scrolls; the run passes only
   if the shell in the pane received exactly that input.
5. Runs the workspace smoke (tabs, panes, divider drag, palette, restore)
   and the remote smoke: a host's session through the local daemon's
   coordinator and a stand-in `ssh`. Typing must reach the host;
   disconnecting must mark the window stale with the pane's content kept;
   reconnecting must resume it ([desktop.md](desktop.md#remote-hosts)).
   The workspace smoke's click, keyboard, sizing, and drag checks need a
   window that receives new frames. When the display does not refresh
   (on Wayland, an output turned off by idle power saving, or a locked
   session), the run is reported as NOT RUN with `"not_run": true` in the
   report, not as a failure. The gate still exits non-zero, because the
   evidence is incomplete: wake the monitor and run it again.
6. Runs the clipboard smoke (`dreamer --smoke-clipboard`, see
   [desktop.md](desktop-internals.md#clipboard-check)) on each backend: copy and
   paste in a terminal pane, through tmux's buffers, in a harness pane
   opened from the palette, and in a native app pane, with an in-memory clipboard. On X11
   the run must also show that a finished selection became the primary
   selection. A window that does not refresh is reported as NOT RUN, as
   for the workspace smoke.
7. Runs the preview check
   ([desktop-internals.md](desktop-internals.md#preview-check)) on each
   backend, in both schemes: a template app and the charts example
   (`examples/apps/charts`) are previewed in the desktop and drawn as
   images by it (`dream app preview --png`), and a save to the
   template's `app.ts` must show in the pane within a second. Each image
   must be mostly the scheme's background with more than a few colors on
   it, and the chart's must have both of its series. The images are in
   `target/gate/linux-desktop/preview-wayland/` and `preview-x11/`
   (`app-charts-dark.png`, `app-charts-light.png`, and the template's),
   and the run's lines give each one's size and counts. Where the
   desktop cannot capture its window the run is reported as NOT RUN with
   the desktop's reason: on Wayland outside Hyprland and sway or without
   `grim`, on X11 without ImageMagick's `import`
   ([termapp.md](termapp.md#live-preview)).
8. Last, when `cargo xtask deps web` has provisioned the pinned CEF,
   builds the app with web panes and the Dreamer Web component
   (`cargo xtask web bundle`, which also checks that the component draws
   a page offscreen), adds the component to the scene's own data
   directory, and, on each backend, opens a one-color
   page in a pane beside a terminal (the `web-pane` scene) and captures
   Dreamer's window: the run passes only if the capture shows the page's
   color. On X11 the page is Chromium's own child window; on Wayland it is
   a subsurface the compositor draws. The captures are
   `target/gate/linux-desktop/web-pane-wayland.png` and
   `web-pane-x11.png`. Without CEF, outside Hyprland and sway (captures
   use `hyprctl` or `swaymsg`, and `grim`), with the display asleep, or with the session
   locked (a capture would show the lock screen), the `web` runs are
   reported as NOT RUN. `cargo xtask screenshot --scene web-pane [--x11]`
   makes the same capture alone.
9. Writes `target/gate/linux-desktop/<commit>.json` (the commit's first
   12 characters) with distribution,
   kernel, desktop, session type, compositor, which X server answered the
   X11 runs (`xwayland` or `xorg`), whether the run was over SSH, and each
   run's result and output.

Both backends are required. If the machine cannot offer one (for example a
pure X11 session), pass `--allow-missing wayland` or `--allow-missing x11`;
the report then shows the missing backend, and the evidence is incomplete.

## Running it

From a terminal inside the graphical session:

```sh
git clone https://github.com/probablyrobot/dreamer && cd dreamer
git checkout <revision under review>
cargo xtask doctor
cargo xtask gate linux-desktop
```

Attach the JSON report to the pull request or issue it is evidence for.

### Over SSH

An SSH login has no display of its own, so both backends report "not
available". Someone must be logged in to the desktop on that machine; then
point the SSH shell at that session before running the gate (zsh-safe):

```sh
export XDG_RUNTIME_DIR=/run/user/$(id -u)
export WAYLAND_DISPLAY=$(basename "$(ls $XDG_RUNTIME_DIR/wayland-* | grep -v lock | head -1)")
export DISPLAY=:0   # see `ls /tmp/.X11-unix`: X0 is :0
export DBUS_SESSION_BUS_ADDRESS=unix:path=$XDG_RUNTIME_DIR/bus
# X11 access file: GNOME, KDE, or the classic location; empty is fine for
# compositors whose XWayland does not require one (for example Hyprland).
export XAUTHORITY=$(sh -c 'ls "$1"/.mutter-Xwaylandauth.* "$1"/xauth_* ~/.Xauthority 2>/dev/null | head -1' - "$XDG_RUNTIME_DIR")
cargo xtask gate linux-desktop
```

The windows open on the machine's own screen. The report records
`"remote": true` and the compositor found from the running processes.

### On a headless display

```sh
cargo xtask gate linux-desktop --headless
```

runs every check on a display of the gate's own. Nothing opens in your
session, so it can be locked, its monitor asleep, or in use. The same
command works from a shell with none of the session's variables, such as
an SSH login, as long as `XDG_RUNTIME_DIR` is set (sway puts its sockets
there).

- **What draws.** The gate starts [sway](https://swaywm.org) on wlroots'
  headless backend (`WLR_BACKENDS=headless`): one 1920x1200 output at
  scale 1 with no monitor behind it, no input device, its own Wayland
  socket, and its own Xwayland for the X11 runs. The machine's GPU draws,
  through its Vulkan driver, as in a session. The gate stops sway at the
  end.
- **What it needs.** `sway`, `Xwayland`, for the preview and web runs
  `grim`, and for the X11 preview run ImageMagick's `import` (Arch:
  `sway xorg-xwayland grim imagemagick`). It does not matter which
  desktop the machine itself runs.
- **Captures.** The web runs find Dreamer's window in sway's tree
  (`swaymsg -t get_tree`) where a Hyprland session uses `hyprctl`. The
  lock and sleep checks do not apply: a headless output has neither.
- **The report** is `target/gate/linux-desktop/<commit>-headless.json`,
  beside a real display's and never over it, with
  `"headless": "sway version 1.12, headless, 1920x1200"` (null in a session's
  report) and `"compositor": "sway"`. The captures are
  `web-pane-wayland-headless.png` and `web-pane-x11-headless.png`, and
  the preview images are in `preview-wayland-headless/` and
  `preview-x11-headless/`.

`cargo xtask headless-display -- COMMAND [ARGS]` runs any other command
on such a display, for example `cargo xtask headless-display -- cargo
xtask screenshot --scene web-pane` or `... -- cargo xtask bench gui
--load text`. A bench result from it says so (`"headless"` under
`hardware`): the output is 1920x1200, and on Wayland the window has no
keyboard focus there, so its numbers compare only with other headless
runs on the same machine.

A headless run is its own kind of evidence. It shows that the app
presents frames, takes input, and draws pages under a Wayland compositor
and under Xwayland on this machine's GPU. It does not show a monitor:
scaling other than 1, a display's refresh, the session's own compositor,
or what a person sees. Before a release, run the gate once in a session
too.

## Build packages

The Rust toolchain installs itself from `rust-toolchain.toml`. Zig and
libghostty-vt are fetched and verified by `cargo xtask deps prepare`.
Besides those, building the desktop app needs a C toolchain, `pkg-config`,
and the windowing and font development packages:

| Distribution | Packages |
| --- | --- |
| Arch | `base-devel pkgconf wayland libxkbcommon libx11 libxcb fontconfig freetype2 vulkan-icd-loader` |
| Ubuntu 24.04 | `build-essential pkg-config libfontconfig-dev libfreetype-dev libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev libx11-xcb-dev libxcb1-dev libvulkan-dev` |

A working Vulkan driver for the GPU is needed at run time.

The web runs also need the system libraries Chromium links (NSS, ATK,
CUPS, ALSA, and others a desktop usually has): `ldd
target/web-bundle/dreamer-web/libcef.so | grep 'not found'` lists any
that are missing.
