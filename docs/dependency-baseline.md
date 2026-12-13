# Dependency baseline

The toolchains and native dependencies Dreamer is built with, each pinned
to an exact version. Read this page before you change a pin or add a
dependency. The machine-readable source of truth is
[`deps/baseline.toml`](../deps/baseline.toml); this page explains it.
Changing any pin means re-running the parser, renderer, ABI, and native smoke
tests on both verification lanes: Linux CI and the macOS gate.

To fetch and build what a build of this repository needs:

```sh
cargo xtask deps prepare
```

[Using the pins](#using-the-pins) lists the other commands.

## Rust

| Item | Pin | Where |
| --- | --- | --- |
| Toolchain | 1.99.1 | `rust-toolchain.toml` |
| Crates | exact versions | `Cargo.lock`, always built with `--locked` |

## libghostty-vt

| Item | Value |
| --- | --- |
| Release | 1.0.1 (newest stable library release on 2026-11-12) |
| Tag | `vt-1.0.1` |
| Source commit | `108cacb17ed8990840cd14abfce43d8ed8503ca1` |
| Source tarball | `libghostty-vt-1.0.1.tar.gz`, SHA-256 `333dfce97641ef9b536bb9e08907ad86abaaada50e8f7417b70d9284adef37aa` |
| Zig package tarball | `libghostty-vt-1.0.1-deps.tar.gz`, SHA-256 `91a4e10960a52bf5bf4b15aa2a2cddaff8a89d6cd903d3055bda4fd17de3356d` |
| Signature | `SHA256SUMS.minisig` verified with key `RWQlAjJC23149WL2sEpT/l0QKy7hMIFhYdQOFy0Z7z7PbneUgvlsnYcV` when pinned |
| ABI | C ABI 1.x (SONAME major 1); headers at the pinned release |
| Build | `zig build -Doptimize=ReleaseFast -Dcpu=baseline -Dtarget=<below>`, offline via `--system`, fresh Zig cache |
| Features | Default set: every optional VT feature, including snapshots, render state, input encoding, selection, search, and Kitty graphics |
| Linking | Static (`libghostty-vt.a`) into each executable that needs it |
| License | MIT |

Source tarball and Zig package tarball are the official release files, not
GitHub's tag archive (which builds the Ghostty app instead of the library).

### Zig

| Item | Value |
| --- | --- |
| Required | 0.17.x (from `minimum_zig_version = "0.17.0"`; minor must match exactly) |
| Pinned | 0.17.1 |
| Hosts | `aarch64-macos`, `x86_64-linux`, `aarch64-linux` tarballs with SHA-256 pins |

Zig is downloaded into the dependency cache by `cargo xtask deps prepare`; a
Zig on `PATH` is not used.

### Targets

| Rust target | Zig target | Baseline |
| --- | --- | --- |
| `aarch64-apple-darwin` | `aarch64-macos.15.0` | macOS 15 |
| `x86_64-unknown-linux-gnu` | `x86_64-linux-gnu.2.39` | glibc 2.39 (Ubuntu 24.04) |
| `aarch64-unknown-linux-gnu` | `aarch64-linux-gnu.2.39` | glibc 2.39 (Ubuntu 24.04) |

### Prebuilt archives (crates.io builds)

A build of `dreamer-ghostty-sys` from crates.io has no `deps/baseline.toml` beside
it and no prepared cache. It uses a prebuilt `libghostty-vt` instead,
pinned in `crates/ghostty-sys/prebuilt.toml`:

- one archive per target above, holding the static library, the headers,
  the build fingerprint, Ghostty's license, and `THIRD_PARTY_NOTICES.md`;
- attached to the GitHub release named for the build
  (`libghostty-vt-1.0.1-108cacb17ed8`), so the pins change only when the
  library does;
- downloaded with `curl` and refused unless its SHA-256 matches the pin.
  `DREAMER_GHOSTTY_ARCHIVE` names a file already on disk instead, and
  `DREAMER_GHOSTTY_PREFIX` a prepared prefix.

A build inside the repository never downloads; it links the prepared cache.

`cargo xtask deps prebuilt` builds the three targets (Zig cross-compiles
the Linux ones on the Mac), packs the archives into
`target/ghostty-prebuilt/`, and rewrites the pins. Upload the archives to
the release it names. `cargo xtask deps prebuilt --check` fails while the
pins name another libghostty-vt than this baseline, and `cargo xtask deps
prepare` runs that check first.

### Code linked into libghostty-vt

From `deps/libghostty-vt-third-party.json` in the release source:

| Project | Version | License |
| --- | --- | --- |
| highway | 1.2.0 | Apache-2.0 OR BSD-3-Clause |
| simdutf | 9.0.0 | Apache-2.0 OR MIT |
| translate_c | 2.0.0 | MIT |
| uucode | 0.2.0 | MIT AND Unicode-3.0 |
| wuffs | 0.4.0-alpha.10 | Apache-2.0 OR MIT |

`aro` (MIT AND Unicode-3.0) runs only during the build.

## Image decoding

| Crate | Version | Used by | License |
| --- | --- | --- | --- |
| `png` | `=0.18.1` (pure Rust) | `terminal-ghostty`: Ghostty's PNG decode callback for Kitty images; `dreamer-app`: cropping a pane's capture for `dream app preview --png` | MIT OR Apache-2.0 |
| `resvg` | `=0.46.0` (pure Rust, default features off) | `xtask icons`: renders `packaging/icons/dreamer.svg` into the Linux PNGs and the macOS `icns` | Apache-2.0 OR MIT |

Both are pinned exactly and already in `Cargo.lock` through GPUI's graph.
They have no native code, and headless crates may use `png`; `resvg` is
used only by the build tool.

## Scripts, matching, and pane apps

| Crate | Version | Used by | License |
| --- | --- | --- | --- |
| `mlua` (features `luau`, `vendored`, `async`) | `0.12.2`, with its vendored Luau | `script-runtime`: sandboxed scripts | MIT (Luau: MIT) |
| `regex` | `1.13.1` | `matcher`: the linear-time match stage of queries and filters | MIT OR Apache-2.0 |
| `ratatui` (no default features; `crossterm`) | `=0.30.2` | `dreamer-termapp`: pane app views | MIT |
| `crossterm` | `=0.29.0` | `dreamer-termapp`: raw mode, alternate screen, keys | MIT |
| `rmcp` (features `server`, `macros`, `transport-io`) | `=3.10.0` | `dream mcp`: the official MCP Rust SDK, MCP up to 2026-07-28 | Apache-2.0 |
| `rquickjs` (default features off; `std`) | `=0.14.0`, with its vendored QuickJS (`rquickjs-sys` 0.14.0) | `app-script`: script apps (`app.ts`) in `dreamer-termapp` | MIT (QuickJS: MIT) |
| `swc_ts_fast_strip` | `=60.0.1` (with `swc_common` 27.0.0 and the swc parser crates it pins) | `dream app check`, `preview`, `install`: strips an `app.ts`'s types | Apache-2.0 |
| `swc_ecma_parser` (default features off; `typescript`), `swc_ecma_ast`, `swc_ecma_visit`, `swc_ecma_transforms_base` | `=47.0.2`, `=30.0.2`, `=30.0.0`, `=51.0.3`: the versions `swc_ts_fast_strip` 60.0.1 already pins | `dream app check`, `install`: parse an `app.ts` and check its uses of `dreamer`, `ui`, and `app` | Apache-2.0 |

All are pure Rust except Luau (C++, built by `mlua` from its vendored
source) and QuickJS (C, built by `rquickjs-sys` with the `cc` crate from
its vendored source, using the bindings it ships for each of our three
targets, so no `bindgen` or libclang). None pulls in a UI framework,
windowing, GPU, or font crate, so headless crates may use them (`cargo
xtask headless --check`).

Why these two: QuickJS through `rquickjs` was chosen over Boa for a
script app's engine because it has an interrupt handler (a time limit
per call, where Boa has only a loop-iteration cap) and a memory limit,
starts a context in under a millisecond, and adds about 1.5 MB to a
stripped binary. Only `dreamer-termapp` links it; the server and the
desktop do not. `swc_ts_fast_strip` in strip-only mode replaces types
with spaces, so positions in the JavaScript are positions in the
TypeScript without a source map; it lives in the CLI only, so the app
host carries no TypeScript tooling.

## HTTP client (`fetch` in script apps)

| Crate | Version | Used by | License |
| --- | --- | --- | --- |
| `ureq` (default features off; `rustls`) | `=3.5.2`, with `ureq-proto` 0.7.1 | `app-script`: `fetch` in script apps, in `dreamer-termapp`; `dreamer-server`: the `openai` memory embedder | MIT OR Apache-2.0 |
| `rustls` (through `ureq`, provider `ring`) | `0.23.46`, with `rustls-webpki` 0.103.17 and `rustls-pki-types` 1.16.0 | same | Apache-2.0 OR ISC OR MIT (`rustls-webpki`: ISC) |
| `ring` | `0.17.14` | same: rustls's cryptography | Apache-2.0 AND ISC |
| `webpki-roots` | `1.0.12` | same: the root certificates | CDLA-Permissive-2.0 |

All four were already in `Cargo.lock` (CEF's build tooling resolves the
same versions), so adding `fetch` added no new package to the lock.
`ureq` is pinned exactly; the others are pinned by the lock and move only
with it.

Why these:

- **A small blocking client, off the app's thread.** A script app's
  engine runs on a thread of its own with a single-threaded Tokio runtime
  for its timers. `fetch` sends each request on a thread of its own and
  hands the answer back to the engine, as a call's answer comes back
  from the daemon, so neither a slow server nor the client's I/O can
  hold up the app or count against its 250 ms per entry. A blocking
  client fits that with no second async runtime: `ureq` is HTTP/1.1 only,
  has a timeout for the whole exchange (`timeout_global`, which covers
  connecting, redirects as we follow them, and reading the body), a body
  size limit, and can stop following redirects (`max_redirects(0)`) so
  `fetch` checks each one against the manifest's hosts before connecting.
  `reqwest` and `hyper` would bring a multi-threaded runtime, HTTP/2, and
  several times the code for features `fetch` does not offer.
- **rustls with `ring`.** Pure Rust TLS with a small amount of C and
  assembly in `ring`, built by the `cc` crate with the C compiler every
  target already needs (QuickJS and Luau are built the same way). The
  other rustls provider, `aws-lc-rs`, builds a much larger C library and
  can need CMake (and, for some configurations, NASM or Go), which the
  headless builds, the ARM64 Linux container included, do not otherwise
  need. No OpenSSL or system TLS library is linked, so the
  macOS and Linux builds behave the same.
- **`webpki-roots`, not the platform verifier.** The roots are Mozilla's
  set, compiled in: the same on every machine, with nothing read from the
  system at run time and no Security.framework or OpenSSL probing.
  The cost is that a certificate from a private or corporate CA that the
  system trusts is refused, and the roots move only when Dreamer is
  updated (`webpki-roots` is part of the lock). `rustls-platform-verifier`
  would accept those CAs but adds a platform-specific dependency tree per
  target; it can be switched to if apps need it.

The server uses the same client, at the same pin and features, for the
`openai` memory embedder (`memory.embedder.kind: openai`,
[memory.md](memory.md#openai)): one blocking POST per batch of texts, on
the thread a memory call already runs on off the event loop, with
`timeout_global` for each request, no redirects, and no proxy. Every
`dreamerd` links it; it sends nothing unless the user configured the
embedder.

`cargo xtask policy` allows `ureq` in two product files and nowhere else:
`crates/app-script/src/fetch.rs` (app `fetch`, to the hosts a manifest
lists) and `crates/server/src/memories/openai.rs` (the embedder, to the
API base its settings name: `https`, or `http` to this machine only).
Neither opens sockets of its own. None of these crates pulls in a UI
framework, GPU, or font crate (`cargo xtask headless --check`).
`dreamer-termapp` and `dreamerd` link them; the CLI and the desktop do
not.

## SQLite

| Crate | Version | Used by | License |
| --- | --- | --- | --- |
| `rusqlite` (feature `bundled`) | `=0.43.0` | `memory`: the `sqlite` memory provider ([memory.md](memory.md#sqlite)) | MIT |
| `libsqlite3-sys` (through `rusqlite`) | `0.40.0`, which compiles SQLite 3.54.1 | same | MIT; SQLite itself is in the public domain |
| `hashlink`, `fallible-iterator`, `fallible-streaming-iterator` | as `Cargo.lock` records them | same: `rusqlite`'s statement cache and row iterators | MIT, or MIT OR Apache-2.0 |

`rusqlite` is pinned exactly; the others are pinned by the lock and move
only with it. `Cargo.lock` also lists `sqlite-wasm-rs`, `rsqlite-vfs`,
and `rand` 0.8 for `libsqlite3-sys` on WebAssembly targets; no Dreamer
build compiles them.

Why these:

- **SQLite compiled in.** With `bundled`, `libsqlite3-sys` builds the
  SQLite amalgamation with the `cc` crate and the C compiler every target
  already needs (QuickJS, Luau, and `ring` are built the same way). No
  system SQLite is linked or looked for, so macOS and Linux run the same
  SQLite version; the library is linked into `dreamerd`. No extension is
  loaded; JSON functions, which the provider uses for lists of keys, are
  part of SQLite itself.
- **Plain SQL is enough.** One user's memories are small. Recall reads the
  memories of the scopes a call reaches and ranks them in Rust (the same
  ranking the `files` provider gives), follows edges with indexed joins,
  and compares vectors in Rust; vectors are blobs of little-endian
  `f32`. A vector index or full-text index can be added if memory counts
  grow large.
- **No UI, windowing, GPU, or font crate**, so the headless crates may use
  it (`cargo xtask headless --check`).

## Kosmonaut

| Item | Value |
| --- | --- |
| Server | `kosmonaut-server` at tag `v0.24.0` (commit `dbd5af275a7efa3f2ff3ca45afc45b40a214430e`), built with its `grpc` feature: what the `kosmonaut` memory provider talks to ([memory.md](memory.md#kosmonaut)) |
| Used by | `memory` and `dreamer-server`, behind their `kosmonaut` feature, through the gRPC client below. No Kosmonaut crate is a dependency |
| Source | `https://github.com/DeytaHQ/kosmonaut`, not public yet |

Dreamer does not depend on Kosmonaut's source: it is not in `Cargo.toml`
or `Cargo.lock`, so a clone of this repository builds with
`cargo build --locked` without access to it, with or without the
`kosmonaut` feature. Kosmonaut inside `dreamerd` (the embedded mode)
returns as a crates.io dependency behind the same feature once Kosmonaut
is published.

Only the CI job that tests the provider against a real server needs the
server's source. It clones the pinned tag with the `KOSMONAUT_TOKEN`
secret (a fine-grained, read-only token), checks the commit, builds the
server once per pin, and caches the binary. Without the secret, as in a
pull request from a fork, the server tests say they were skipped.

## gRPC client (Kosmonaut server mode)

| Crate | Version | Used by | License |
| --- | --- | --- | --- |
| `tonic` (default features off; `channel`, `codegen`, `tls-ring`, `tls-webpki-roots`) | `0.14.9` | `memory` (with the `kosmonaut` feature): the `kosmonaut` memory provider | MIT |
| `tonic-prost` | `0.14.9` | same: the protobuf codec | MIT |
| `prost` | `0.14.5` | same: the messages | Apache-2.0 |
| `hyper`, `hyper-util`, `h2`, `tower`, `tokio-rustls`, `tokio-stream`, and their small helpers (`http-body-util`, `hyper-timeout`, `sync_wrapper`, `tower-layer`, `tower-service`, `try-lock`, `want`) | as `Cargo.lock` records them | same: through `tonic` | MIT, or MIT OR Apache-2.0 (`sync_wrapper`: Apache-2.0) |

`prost`, `rustls` (provider `ring`), `webpki-roots`, and Tokio were
already in the lock; the rest are new, and only a build with the
`kosmonaut` feature links them.

Why these:

- **gRPC is Kosmonaut's server protocol** at the pinned release, next to
  an HTTP JSON API with the same statements and sessions. The design
  names gRPC, and `tonic` is the client Kosmonaut's own server is built
  on, at the same major version.
- **No code generation.** The handful of messages Dreamer uses
  (`QueryRequest`, `QueryResponse`, the session and table-listing
  messages) are written out with `prost`'s derive, with the field
  numbers of Kosmonaut's `.proto` files, so the build runs no `protoc`
  and has no build script. Fields Dreamer does not use are skipped when a
  reply is decoded.
- **TLS as for the HTTP client**: rustls with `ring` and the
  `webpki-roots` certificates, so nothing is read from the system and no
  C library beyond `ring` is built.
- **One small runtime.** Memory calls are synchronous and run on the
  daemon's blocking threads; the client keeps a one-thread Tokio runtime
  of its own and each call waits for its answer, bounded by a timeout.

`cargo xtask policy` allows `tonic` in one product file,
`crates/memory/src/kosmonaut/server.rs`.

## GPUI

| Item | Value |
| --- | --- |
| Source | `https://github.com/zed-industries/zed` (crates `gpui`, `gpui_platform` and their platform crates) |
| Revision | `6ceb6fee8738274589b59139df27efc191ec2231` (main, 2026-11-12) |
| Why not crates.io | The published `gpui` 0.2.2 (2025-10) predates the `gpui_platform` split; upstream recommends tracking the repository |
| Features | macOS: `font-kit` (Metal renderer, glyph rasterization); Linux: `wayland`, `x11` |
| Zed toolchain at this revision | Rust 1.98.1; builds with our 1.99.1 |
| License | Apache-2.0 |

Zed's root `Cargo.toml` patches several crates that GPUI relies on. Patches
in a dependency's workspace are ignored by Cargo, so the four that GPUI's
graph uses are repeated in our `[patch.crates-io]` at zed's pinned revisions:
`async-process`, `async-task`, `calloop`, `khronos-egl`. When moving the GPUI
revision, re-copy them from zed's `Cargo.toml` at the new revision and check
that `Cargo.lock` has no `[[patch.unused]]` entries.

Only `crates/app` may depend on GPUI. Headless crates must not, and
`cargo xtask headless --check` fails if one does.

### macOS build requirements

Full Xcode with the Metal Toolchain component
(`xcodebuild -downloadComponent MetalToolchain`); `cargo xtask doctor` checks
that the Metal compiler actually runs.

### Linux build packages (Ubuntu 24.04)

`libfontconfig-dev libfreetype-dev libwayland-dev libxkbcommon-dev
libxkbcommon-x11-dev libx11-xcb-dev libxcb1-dev libvulkan-dev`

## Web engine

Web panes on the desktop ([desktop.md](web-panes.md)) embed
Chromium through the Chromium Embedded Framework (CEF). Only `dreamer`
built with its `web` feature uses it. On macOS it links only CEF's C++
wrapper: the framework itself is loaded at run time from the Dreamer Web
component ([packaging.md](packaging.md#dreamer-web)), which ships apart
from the app. On Linux it links nothing of CEF: `libcef.so` is in the
Linux Dreamer Web component too, and `cef-sys` loads it at run time with
`dlopen` and resolves CEF's C functions from it (`cef_sys::loader`, the
job CEF's own `libcef_dll_dylib.cc` does on macOS, which CEF builds only
there). `.cargo/config.toml` replaces the `cef-dll-sys` build script on
x86-64 Linux (`[target.x86_64-unknown-linux-gnu.cef_dll_wrapper]`), since
all it does there is link `libcef.so` and copy CEF's files into the
target directory; the crate's bindings are checked in. So a Linux build
with the feature needs no CEF distribution, and a CEF function missing
from the loader fails the link with its name. The macOS release package
builds `dreamer` with the feature; the default build and the Linux
packages do not, and Linux CI runs clippy with it. `cargo xtask headless
--check` fails if `dreamerd`, `dream`, `dreamer-termapp`, or any library
of theirs could depend on `cef`, `cef-dll-sys`, `cef-sys`, or
`web-engine`. (`web-component`, which describes the component for `dream
web install` and the desktop, holds no Chromium and is headless.)

| Item | Pin |
| --- | --- |
| Bindings | `cef` crate (tauri-apps/cef-rs) `=156.6.0`, with `cef-dll-sys` 156.6.0; default features off (no sandbox, no bundler, no resources) |
| CEF | 156.0.30 (`+g6028375`), Chromium 156.0.8078.96 |
| Distribution (macOS arm64) | `cef_binary_156.0.30+g6028375+chromium-156.0.8078.96_macosarm64_minimal.tar.bz2` from `cef-builds.spotifycdn.com`, SHA-256 `731b599e78c71bf33530d65bfa18963f7d1d59902c1f381f5452188e5116b855` (SHA-1 `6393d8a838d3b29f6b6939b970b5931dde2082aa`, as the CDN's index lists it) |
| Distribution (Linux x86-64) | `cef_binary_156.0.30+g6028375+chromium-156.0.8078.96_linux64_minimal.tar.bz2` from `cef-builds.spotifycdn.com`, SHA-256 `356db99d653698aa9ba78b22965032b4fa5b23ba079ffdbaa5d28a8530f04011` (SHA-1 `0b4c2189e3b93033bbef13add1a86f66849c1e62`, as the CDN's index lists it) |
| cmake (macOS) | 4.4.5, from Kitware's GitHub release: `cmake-4.4.5-macos-universal.tar.gz`, SHA-256 `679e77a96b9ef9484cc6c1445255fc4f84206b48a65420efbedf16bdab55fbff` |
| Ninja (macOS) | 1.13.2, from the ninja-build GitHub release: `ninja-mac.zip`, SHA-256 `c99048673aa765960a99cf10c6ddb9f1fad506099ff0a0e137ad8960a88f321b` |
| wasm-bindgen (macOS) | 0.2.130, from the wasm-bindgen GitHub release: `wasm-bindgen-0.2.130-aarch64-apple-darwin.tar.gz`, SHA-256 `b90ddb9357f584b1af897d58ad77e4cce2b48fc17e2a967bc249a87f72809444`. Only the web smoke uses it, to build `examples/apps/particles`, whose `wasm-bindgen` crate is pinned to the same version |
| Linux surfaces | `x11rb` 0.13.2 (CEF's child window on X11); `wayland-client` 0.31.15, `wayland-backend` 0.3.17, and `wayland-protocols` 0.32.13 (the subsurface on Wayland, on the toolkit's own connection); `ash` 0.38.0 (the GPU copy of Chromium's offscreen frames). All were already in `Cargo.lock` through GPUI |
| License | CEF: BSD-3-Clause; Chromium's own third-party notices are `CREDITS.html` in the distribution |

`cargo xtask deps web` downloads these into the dependency cache, verifies
them, and lays CEF out where the `cef-dll-sys` build script looks for it
(`<cache>/cef/156.0.30/cef_macos_aarch64`, or `cef_linux_x86_64` with
Chromium's resources beside `libcef.so`, with the `archive.json` that
script checks the version against). On macOS, builds with the feature get
that directory as `CEF_PATH` and cmake and Ninja first on `PATH`; the
build script then compiles CEF's C++ wrapper with them. On Linux the
distribution is only what the Dreamer Web component is made from
(`cargo xtask web bundle`, `cargo xtask package --platform web`). That build script would
otherwise download CEF from a changing index: `.cargo/config.toml` points
`CEF_DOWNLOAD_URL` at an address that cannot resolve, so a missing or
wrong `CEF_PATH` fails the build instead. The macOS archive is 144 MB
and the unpacked distribution 351 MB, most of it the framework. The
Linux archive is 333 MB; its `libcef.so` is 1.5 GB with debugging
symbols, 278 MB as the component has it.

### Chromium updates

Chrome's stable channel gets a new major version every four weeks, and
security fixes between them, often weekly; CEF publishes a release for
each. Web panes show arbitrary sites, so the pin follows:

- **Each new Chromium stable major:** move to the newest CEF release for
  it, within its first two weeks.
- **A Chromium security fix rated High or Critical** in a stable update
  the pin does not have yet: move to the CEF release that carries it,
  within a week.

Moving the pin is one change:

1. The `[cef]` section of `deps/baseline.toml` (version, Chromium version,
   URL, name, SHA-256, and the CDN's SHA-1) and this section's table.
2. The `cef` crate in `crates/cef-sys/Cargo.toml`: cef-rs publishes one
   release per CEF release, its build metadata naming it
   (`=156.6.0` is `156.6.0+156.0.30`).
3. `web_component::CEF_VERSION` in `crates/web-component/src/lib.rs`. The
   engine does not compile while it differs from the version string of
   the `cef` crate's bindings, and `cargo xtask package` refuses a
   component whose version is not the one `deps/baseline.toml` pins.
4. `cargo xtask deps web`, then the macOS gate. Its `web` stage is the
   gate stage for Chromium: clippy with the `web` feature; the app
   bundled without Chromium and the component built beside it (manifest,
   signatures, a helper loading the framework); the component added with
   `dream web install` to an empty data directory; and pages drawn with
   it in a real window. Its `package` stage builds the release's two zips
   and adds the component from its zip away from the tree.
5. On Linux, `cargo xtask deps web`, then `cargo xtask web bundle`: the
   component built and a page drawn from it offscreen. A new CEF release
   can add C functions: one the `cef` crate calls but `cef_sys::loader`
   does not list fails the link with its name, and is added there. On a
   Linux desktop, `cargo xtask gate linux-desktop`: its `web` runs draw a
   page in a pane on X11 and on Wayland
   ([linux-desktop-gate.md](linux-desktop-gate.md)).

A Dreamer release ships its app and its Dreamer Web together, at the
same version, and Dreamer Web is only usable with the Dreamer of that
version. Users of a release with a new pin run `dream web install` once
after updating.

## Bindings

`crates/ghostty-sys/src/bindings.rs` is generated by bindgen from the pinned
headers with `-DGHOSTTY_STATIC` and checked in. Enums are generated as
constant modules so values added by later 1.x releases stay representable.
Struct layout assertions are compile-time. CI and the local gate run
`cargo xtask bindings --check`, which fails if the headers and the checked-in
file disagree.

## Using the pins

```sh
cargo xtask deps prepare                     # fonts, Zig, and libghostty-vt for the host target
cargo xtask deps prepare --target <triple>   # cross targets
cargo xtask deps path                        # print the install prefix
cargo xtask deps tmux                        # build the tmux baseline, print its path
cargo xtask deps fonts                       # fetch and check the bundled fonts
cargo xtask deps web                         # CEF for web panes (macOS arm64, Linux x86-64), and cmake, Ninja, and wasm-bindgen on macOS
cargo xtask deps prebuilt [--check]          # pack (or check the pins of) the crates.io archives
cargo xtask bindings [--check]
```

The dependency cache is `~/Library/Caches/dreamer/deps` on macOS and
`$XDG_CACHE_HOME/dreamer/deps` (default `~/.cache/dreamer/deps`) on Linux.
Set `DREAMER_DEPS_DIR` to move it. `crates/ghostty-sys/build.rs` only reads
the cache; it never downloads or builds.

## Agent CLIs

Runtime dependencies on the user's machine, not bundled. See
[providers.md](providers.md#versions).

| CLI | Tested | Read by the adapter |
| --- | --- | --- |
| Claude Code (`claude`) | 2.1.325 | Major version 2 |
| Codex (`codex`) | 0.170.0 | `exec --json` events |
| `curl` (API adapters only) | 8.x (macOS 8.7.1 here) | `--config -`, `--no-buffer`, `--write-out` |

pi is installed by Dreamer, not by the user, and follows its newest release
unless `agents.pi.version` pins one ([agents.md](pi.md)).
The install was run against pi 1.5.1 and 1.5.2 (darwin-arm64); it reads
`pi --version` and `pi auth check --json`. It needs `curl` and `tar`.

## tmux

| Item | Value |
| --- | --- |
| Baseline | 3.8 |
| Source | `tmux-3.8.tar.gz` from the tmux GitHub release, SHA-256 `e79c699c7e949dccd0a4a125e17b8d1261e311b16979dbc8eb34542f3966d82e` |

tmux is a runtime dependency on the user's machine and is not bundled.
The tests run against the baseline: `cargo xtask deps tmux` builds it
from the pinned source into the dependency cache, never system-wide, and
prints the executable's path, which CI passes to the tests as
`DREAMER_TMUX`. Building it needs a C compiler, make, pkg-config, bison,
and the libevent and ncurses headers. `cargo xtask doctor` fails when the
tmux it finds (`DREAMER_TMUX`, else `tmux` on `PATH`) is older than the
baseline.

## Terminal color schemes

| Item | Value |
| --- | --- |
| Source | alacritty-theme, <https://github.com/alacritty/alacritty-theme> |
| Commit | `95615789c5eddee1c5407a520cd9959a86fa4716` (2026-10-29) |
| Files | 31 schemes, vendored unchanged in `crates/terminal-core/schemes/` (list and original projects in `SOURCES.md`) |
| Built into | `crates/terminal-core/src/schemes_data.rs` by `cargo xtask schemes`; `--check` runs in the gate and CI |
| License | Apache-2.0 (collection); original projects MIT, MIT/X11, or Apache-2.0 (Nord); see `THIRD_PARTY_NOTICES.md` |

## Bundled fonts

| Family | Archive (Nerd Fonts 3.5.1) | SHA-256 |
| --- | --- | --- |
| JetBrainsMono Nerd Font Mono | `JetBrainsMono.tar.xz` | `04d5e8f903693f9dd13e16f867e994834e681eb3c72c0d337a770dcda09010cf` |
| FiraCode Nerd Font Mono | `FiraCode.tar.xz` | `68e3bd6164864b8b514605bc34e3a87ac401c8c48682fcce6478c70263340207` |
| Hack Nerd Font Mono | `Hack.tar.xz` | `cdd389472e10e2261520140ff1b382b4f8a226af5fd0b2735b975d31151d9c3c` |
| CaskaydiaCove Nerd Font Mono | `CascadiaCode.tar.xz` | `ae598e9401e2846aa3ee364513715de0490b844a4b54f0768991f45f23aa8369` |
| SauceCodePro Nerd Font Mono | `SourceCodePro.tar.xz` | `50ead7bb7addce27cf4b55f4fffb669b5f1899fece675fad623a2a75a478c8c7` |

Pinned in `deps/baseline.toml`. `cargo xtask deps fonts` fetches them and
checks that each file's `name` table carries the family settings use.
