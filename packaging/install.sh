#!/bin/sh
# Dreamer installer for macOS and Linux. No root needed, except on Arch.
#
#   curl -fsSL https://github.com/probablyrobot/dreamer/releases/latest/download/install.sh | sh
#
# Requirements:
#   macOS 15 or later on Apple Silicon, or Linux on x86-64 or ARM64 with
#   glibc 2.39 or later (Ubuntu 24.04, Debian 13, Fedora 40, RHEL 10, Arch).
#   tmux 3.8 or later, which you install yourself (the Arch package brings
#   it). Check with `tmux -V`; where a system's own package is older, take
#   tmux from Homebrew or build it from https://github.com/tmux/tmux/releases.
#   On Linux, for the desktop: Wayland or X11, and a working Vulkan driver.
#
# On Arch Linux and the distributions built on it (Omarchy, EndeavourOS,
# CachyOS, Manjaro), it installs Dreamer's pacman package with
# `sudo pacman -U`, which also brings tmux; --user installs for this user
# alone instead, as on any other Linux.
#
#   sh install.sh --version 0.28.2
#   sh install.sh --from dreamer-x86_64-unknown-linux-gnu.tar.gz
#   sh install.sh --uninstall
#
# Options:
#   --version V        install release V (default: the latest release)
#   --from FILE        install this archive instead of downloading one
#                      (a .tar.gz on Linux, a .zip on macOS, a
#                      .pkg.tar.zst on Arch)
#   --prefix DIR       install under DIR (default: ~/.local); a per-user
#                      install, on Arch too
#   --user             Arch: install for this user under ~/.local instead
#                      of as a pacman package
#   --package          install the pacman package (the default on Arch)
#   --app-dir DIR      macOS: where Dreamer.app goes (default: /Applications
#                      if you can write there, else ~/Applications)
#   --enable-service   Linux: also enable the dreamerd systemd user service
#   --no-web           do not add Dreamer Web, the Chromium component that
#                      web panes need, and on an update leave an installed
#                      one as it is. Without this the script adds it
#                      (about 150 MB to download) where there is one:
#                      macOS on Apple Silicon and Linux on x86-64
#   --web              add Dreamer Web with --from too, and fail when it
#                      cannot be added
#   --web-from SRC     add Dreamer Web from SRC instead of downloading it:
#                      its archive, an unpacked copy, or an address
#   --no-skills        do not write Dreamer's agent skills. Without this
#                      the script writes them (as `dream skills install`
#                      does) for each of Claude Code, Codex and opencode
#                      that has its directory here (~/.claude, ~/.codex,
#                      ~/.config/opencode), and an update brings them up
#                      to date
#   --no-rust-target   do not add Rust's wasm32-unknown-unknown target.
#                      Without this the script adds it where rustup is
#                      installed (`rustup target add`, one download of Rust's
#                      library for it): `dream app build` needs it to build a
#                      web app written in Rust. Without rustup nothing is
#                      done
#   --uninstall        remove what this script installed
#
# Environment: DREAMER_VERSION, DREAMER_PREFIX and DREAMER_APP_DIR mirror
# the options; DREAMER_WEB=1 is --web and DREAMER_WEB=0 is --no-web;
# DREAMER_SKILLS=0 is --no-skills; DREAMER_RUST_TARGET=0 is
# --no-rust-target. Run
# it again, or `dream update`, to update. A running Dreamer server is
# restarted on the new version (tmux sessions keep running);
# DREAMER_NO_RESTART=1 leaves it as it is. Dreamer Web is made for one
# Dreamer version, so an update brings an installed one up to date too.
#
# Arch layout: what the pacman package installs, under /usr (`pacman -Ql
# dreamer` lists it); `pacman -R dreamer` removes it.
#
# Linux layout:
#   PREFIX/share/dreamer/versions/<version>/   unpacked release
#   PREFIX/share/dreamer/current               -> the active version
#   PREFIX/bin/{dreamer,dreamerd,dream,dreamer-termapp} -> current/bin/...
#   XDG_DATA_HOME/fonts/dreamer/               JetBrains Mono Nerd Font
#   XDG_DATA_HOME/applications/dev.dreamer.Dreamer.desktop
#   XDG_DATA_HOME/icons/hicolor/*/apps/dev.dreamer.Dreamer.{png,svg}
#   XDG_CONFIG_HOME/systemd/user/dreamerd.service
#
# macOS layout:
#   APP_DIR/Dreamer.app                        the signed, notarized app
#   PREFIX/bin/{dream,dreamerd,dreamer-termapp} -> the tools inside the app
set -eu

REPO="probablyrobot/dreamer"
RELEASES="${DREAMER_RELEASES_URL:-https://github.com/$REPO/releases}"
PREFIX="${DREAMER_PREFIX:-$HOME/.local}"
PREFIX_SET=0
[ -n "${DREAMER_PREFIX:-}" ] && PREFIX_SET=1
VERSION="${DREAMER_VERSION:-latest}"
APP_DIR="${DREAMER_APP_DIR:-}"
FROM=""
SERVICE=0
UNINSTALL=0
# Arch: 1 is --user, 2 is --package; 0 decides by the system.
HOW=0
# Dreamer Web: 1 adds it and fails when that fails, 0 leaves it alone;
# when neither was said, `keep` (found below) brings an installed one up
# to date and `default` adds it where there is one.
WEB="${DREAMER_WEB:-}"
WEB_FROM=""
WEB_FAILED=0
# Agent skills: written unless 0.
SKILLS="${DREAMER_SKILLS:-1}"
# Rust's WebAssembly target: added where rustup is, unless 0.
RUST_TARGET="${DREAMER_RUST_TARGET:-1}"

say() { printf 'dreamer: %s\n' "$*"; }
die() { printf 'dreamer: error: %s\n' "$*" >&2; exit 1; }

while [ $# -gt 0 ]; do
  case "$1" in
    --from) FROM="${2:?--from needs a file}"; shift 2 ;;
    --version) VERSION="${2:?--version needs a value}"; shift 2 ;;
    --prefix) PREFIX="${2:?--prefix needs a directory}"; PREFIX_SET=1; shift 2 ;;
    --user) HOW=1; shift ;;
    --package) HOW=2; shift ;;
    --app-dir) APP_DIR="${2:?--app-dir needs a directory}"; shift 2 ;;
    --enable-service) SERVICE=1; shift ;;
    --web) WEB=1; shift ;;
    --web-from) WEB_FROM="${2:?--web-from needs an archive, a directory or an address}"; WEB=1; shift 2 ;;
    --no-web) WEB=0; shift ;;
    --no-skills) SKILLS=0; shift ;;
    --no-rust-target) RUST_TARGET=0; shift ;;
    --uninstall) UNINSTALL=1; shift ;;
    -h|--help) sed -n '2,/^# Arch layout:/p' "$0" 2>/dev/null | sed -e '$d' -e 's/^# \{0,1\}//'; exit 0 ;;
    *) die "unknown option $1 (see --help)" ;;
  esac
done

OS="$(uname -s)"
DATA="${XDG_DATA_HOME:-$HOME/.local/share}"
CONFIG="${XDG_CONFIG_HOME:-$HOME/.config}"
HOME_DIR="$PREFIX/share/dreamer"
DESKTOP="$DATA/applications/dev.dreamer.Dreamer.desktop"
ICONS="$DATA/icons/hicolor"
FONTS="$DATA/fonts/dreamer"
UNIT="$CONFIG/systemd/user/dreamerd.service"
MAC_TOOLS="dream dreamerd dreamer-termapp"
# Dreamer's own data directory (Dreamer Web, the agents it manages). The
# per-user install shares it by default, and it must be closed to others.
DATA_DIR="${DREAMER_DATA_DIR:-$DATA/dreamer}"
case "$WEB" in ""|0|1) ;; *) die "DREAMER_WEB is 1 or 0, not $WEB" ;; esac

# Arch Linux or a distribution built on it, by /etc/os-release, with pacman.
is_arch() {
  [ "$OS" = Linux ] && [ -r /etc/os-release ] && command -v pacman >/dev/null 2>&1 || return 1
  # shellcheck disable=SC1091
  (. /etc/os-release; case " ${ID:-} ${ID_LIKE:-} " in *" arch "*|*" archarm "*) exit 0 ;; esac; exit 1)
}

# Run as root: directly when this is root, else through sudo or doas.
as_root() {
  if [ "$(id -u)" = 0 ]; then "$@"
  elif command -v sudo >/dev/null 2>&1; then sudo "$@"
  elif command -v doas >/dev/null 2>&1; then doas "$@"
  else return 127; fi
}
can_be_root() {
  [ "$(id -u)" = 0 ] || command -v sudo >/dev/null 2>&1 || command -v doas >/dev/null 2>&1
}

# Close a directory of this user's to everyone else.
tighten() {
  if [ -d "$1" ] && [ -O "$1" ]; then chmod 700 "$1"; fi
}

# How to install: `pacman` (the package, on Arch) or `user` (the tarball
# under PREFIX). An archive named with --from decides by its kind.
MODE=user
case "$FROM" in
  *.pkg.tar.zst) MODE=pacman ;;
  "") if [ "$HOW" = 2 ] || { [ "$HOW" = 0 ] && [ "$PREFIX_SET" = 0 ] && is_arch; }; then MODE=pacman; fi ;;
esac
if [ "$MODE" = pacman ] && [ "$UNINSTALL" = 0 ]; then
  [ "$OS" = Linux ] && command -v pacman >/dev/null 2>&1 || die "the pacman package is for Arch Linux; this system has no pacman"
  if ! can_be_root; then
    [ "$HOW" = 0 ] && [ -z "$FROM" ] || die "installing the pacman package needs root, sudo, or doas"
    say "this is Arch, but there is no sudo or doas to install the pacman package; installing for this user instead"
    MODE=user
  fi
fi

# The `dream` of an installation that exists: the per-user one, else the
# package's.
installed_dream() {
  for d in "$PREFIX/bin/dream" /usr/bin/dream; do
    if [ -x "$d" ]; then printf '%s\n' "$d"; return 0; fi
  done
  return 1
}

if [ "$UNINSTALL" = 1 ]; then
  if OLD_DREAM="$(installed_dream)"; then
    # Dreamer Web lives in Dreamer's data directory, which `dream` knows.
    if "$OLD_DREAM" web status >/dev/null 2>&1; then
      if "$OLD_DREAM" web remove >/dev/null 2>&1; then say "removed Dreamer Web"; fi
    fi
    # Stop Dreamer's server; tmux and its sessions keep running.
    "$OLD_DREAM" shutdown >/dev/null 2>&1 || true
  fi
  if [ "$OS" = Darwin ]; then
    for b in $MAC_TOOLS; do
      case "$(readlink "$PREFIX/bin/$b" 2>/dev/null || true)" in
        */Dreamer.app/Contents/MacOS/*) rm -f "$PREFIX/bin/$b" ;;
      esac
    done
    # Only the directory you named, or else the two default places.
    if [ -n "$APP_DIR" ]; then set -- "$APP_DIR"; else set -- /Applications "$HOME/Applications"; fi
    for d in "$@"; do
      if [ -d "$d/Dreamer.app" ]; then rm -rf "$d/Dreamer.app"; say "removed $d/Dreamer.app"; fi
    done
  else
    if command -v systemctl >/dev/null 2>&1; then
      systemctl --user disable --now dreamerd >/dev/null 2>&1 || true
    fi
    for b in dreamer dreamerd dream dreamer-termapp; do
      if [ -L "$PREFIX/bin/$b" ]; then rm -f "$PREFIX/bin/$b"; fi
    done
    rm -rf "$HOME_DIR" "$FONTS"
    rm -f "$DESKTOP" "$UNIT"
    find "$ICONS" -name 'dev.dreamer.Dreamer.*' -type f -exec rm -f {} + 2>/dev/null || true
    command -v fc-cache >/dev/null 2>&1 && fc-cache -f "$DATA/fonts" >/dev/null 2>&1 || true
    # The pacman package, unless this was about a per-user install alone.
    if [ "$HOW" != 1 ] && [ "$PREFIX_SET" = 0 ] && command -v pacman >/dev/null 2>&1 \
      && pacman -Qq dreamer >/dev/null 2>&1; then
      say "removing the pacman package (sudo may ask for your password)"
      as_root pacman -R --noconfirm dreamer </dev/null || die "pacman could not remove dreamer; run: sudo pacman -R dreamer"
    fi
  fi
  say "removed. Your settings in $CONFIG/dreamer and any tmux sessions are untouched."
  exit 0
fi

case "$OS-$(uname -m)" in
  Linux-x86_64|Linux-amd64) TRIPLE=x86_64-unknown-linux-gnu ;;
  Linux-aarch64|Linux-arm64) TRIPLE=aarch64-unknown-linux-gnu ;;
  Darwin-arm64) TRIPLE=aarch64-apple-darwin ;;
  Darwin-*) die "Dreamer needs a Mac with Apple Silicon" ;;
  *) die "unsupported system $OS $(uname -m)" ;;
esac
if [ "$OS" = Darwin ]; then
  MAJOR="$(sw_vers -productVersion | cut -d. -f1)"
  [ "$MAJOR" -ge 15 ] || die "Dreamer needs macOS 15 or later (this is $(sw_vers -productVersion))"
fi

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1
  else shasum -a 256 "$1" | cut -d' ' -f1; fi
}

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT INT TERM

if [ -n "$FROM" ]; then
  [ -f "$FROM" ] || die "no such file: $FROM"
  ARCHIVE="$FROM"
  if [ -f "$FROM.sha256" ]; then
    [ "$(sha256 "$FROM")" = "$(cut -d' ' -f1 "$FROM.sha256")" ] || die "checksum mismatch for $FROM"
    say "checksum verified"
  fi
else
  command -v curl >/dev/null 2>&1 || die "curl is needed to download a release"
  if [ "$VERSION" = latest ]; then
    # Where releases/latest redirects to names the version.
    LANDED="$(curl -fsSLI -o /dev/null -w '%{url_effective}' "$RELEASES/latest")" \
      || die "could not reach $RELEASES/latest"
    case "$LANDED" in
      */tag/v*) VERSION="${LANDED##*/tag/v}" ;;
      *) die "no published release found at $RELEASES" ;;
    esac
  fi
  VERSION="${VERSION#v}"
  if [ "$MODE" = pacman ]; then
    NAME="dreamer-$VERSION-$TRIPLE.pkg.tar.zst"
    # Releases before 0.17.3, and ARM64, have no pacman package.
    if ! curl -fsSLI -o /dev/null "$RELEASES/download/v$VERSION/$NAME" 2>/dev/null; then
      [ "$HOW" = 0 ] || die "release $VERSION has no pacman package for $TRIPLE"
      say "release $VERSION has no pacman package for $TRIPLE; installing for this user instead"
      MODE=user
    fi
  fi
  if [ "$OS" = Darwin ]; then NAME="dreamer-$VERSION-$TRIPLE.zip"
  elif [ "$MODE" = user ]; then NAME="dreamer-$TRIPLE.tar.gz"; fi
  URL="$RELEASES/download/v$VERSION/$NAME"
  say "downloading $URL"
  curl -fSL --progress-bar -o "$WORK/$NAME" "$URL" || die "download failed: $URL"
  curl -fsSL -o "$WORK/$NAME.sha256" "$URL.sha256" || die "checksum download failed"
  [ "$(sha256 "$WORK/$NAME")" = "$(cut -d' ' -f1 "$WORK/$NAME.sha256")" ] || die "checksum mismatch"
  say "checksum verified"
  ARCHIVE="$WORK/$NAME"
fi

mkdir -p "$WORK/unpacked"

# An update: Dreamer Web that the installed version has and can use is
# checked against the new version, which keeps it unless the new version
# needs another (`dream web install` downloads only then).
if [ -z "$WEB" ] && OLD_DREAM="$(installed_dream)" \
  && "$OLD_DREAM" web status >/dev/null 2>&1; then
  WEB=keep
fi
# Not said, and none installed: added where there is one. An install from
# a file you already have downloads nothing it was not asked for.
if [ -z "$WEB" ]; then
  if [ -n "$FROM" ] || [ "$TRIPLE" = aarch64-unknown-linux-gnu ]; then WEB=0; else WEB=default; fi
fi
# The `dream` of what this run installs.
if [ "$MODE" = pacman ]; then DREAM=/usr/bin/dream; else DREAM="$PREFIX/bin/dream"; fi

# Add Dreamer Web with the version just installed. Asked for and failed,
# the script fails at its end; otherwise a failure is only said, since
# web panes offer to add it.
add_web() {
  case "$WEB" in
    1) say "adding Dreamer Web (Chromium, for web panes)" ;;
    default) say "adding Dreamer Web (Chromium, for web panes; --no-web leaves it out)" ;;
    keep) say "checking Dreamer Web against this version" ;;
    *) return 0 ;;
  esac
  # `dream web install` refuses a data directory others can read, and one
  # made before this installer closed it (or by the server) may be open.
  tighten "$DATA_DIR"
  if [ -n "$WEB_FROM" ]; then
    PATH="$PREFIX/bin:$PATH" "$DREAM" web install "$WEB_FROM" && return 0
  else
    PATH="$PREFIX/bin:$PATH" "$DREAM" web install && return 0
  fi
  if [ "$WEB" = 1 ]; then
    WEB_FAILED=1
    say "Dreamer is installed, but Dreamer Web could not be added (see above)"
  elif [ "$WEB" = keep ]; then
    say "Dreamer Web could not be brought up to date (see above); web panes offer to add it"
  else
    say "Dreamer is installed; Dreamer Web could not be added (see above), and web panes offer to add it"
  fi
  say "to try again: $DREAM web install"
}

# Whether a Dreamer server of this user is running.
server_running() {
  if command -v pgrep >/dev/null 2>&1; then
    pgrep -u "$(id -u)" -x dreamerd >/dev/null 2>&1
  else
    ps -u "$(id -u)" -o comm= 2>/dev/null | grep -q 'dreamerd$'
  fi
}

# Rust's WebAssembly target, which `dream app build` compiles a web app
# written in Rust for: added to the user's default toolchain where rustup
# is installed and the target is not there yet. Rust itself is never
# installed. A failure is only said: Dreamer is installed without it.
add_rust_target() {
  [ "$RUST_TARGET" = 0 ] && return 0
  command -v rustup >/dev/null 2>&1 || return 0
  WASM=wasm32-unknown-unknown
  rustup target list --installed 2>/dev/null | grep -qx "$WASM" && return 0
  if WHY="$(rustup target add "$WASM" 2>&1)"; then
    say "added Rust's $WASM target, for web apps written in Rust (--no-rust-target leaves it out)"
  else
    say "could not add Rust's $WASM target: $(printf '%s\n' "$WHY" | tail -n 1)"
    say "  add it later with: rustup target add $WASM"
  fi
  return 0
}

# Dreamer's skills for the coding agents this user has, from the version
# just installed, so an update brings them up to date: each installed
# skill is compared with the one that version ships, and the ones that
# differ or are missing are written. An agent is here
# when its own directory is; none is made for an agent that is not. Only
# the skills Dreamer ships are written, each in its own directory. A
# failure is only said: Dreamer is installed without them.
add_skills() {
  [ "$SKILLS" = 0 ] && return 0
  SKILL_AGENTS=""
  [ -d "$HOME/.claude" ] && SKILL_AGENTS="$SKILL_AGENTS --claude"
  [ -d "$HOME/.codex" ] && SKILL_AGENTS="$SKILL_AGENTS --codex"
  # As `dream skills install` reads it: a relative XDG_CONFIG_HOME is ignored.
  case "${XDG_CONFIG_HOME:-}" in /*) OPENCODE="$XDG_CONFIG_HOME/opencode" ;; *) OPENCODE="$HOME/.config/opencode" ;; esac
  [ -d "$OPENCODE" ] && SKILL_AGENTS="$SKILL_AGENTS --opencode"
  [ -n "$SKILL_AGENTS" ] || return 0
  # shellcheck disable=SC2086
  if WHY="$("$DREAM" skills install $SKILL_AGENTS 2>&1)"; then
    FOR="$(echo $SKILL_AGENTS | sed -e 's/--//g' -e 's/ /, /g')"
    NEW="$(printf '%s\n' "$WHY" | grep -c '^installed ' || true)"
    CHANGED="$(printf '%s\n' "$WHY" | grep -c '^updated ' || true)"
    if [ "$NEW" = 0 ] && [ "$CHANGED" = 0 ] && printf '%s\n' "$WHY" | grep -q '^up to date '; then
      say "Dreamer's skills for your agents ($FOR) are this version's already"
    elif printf '%s\n' "$WHY" | grep -q -e '^updated ' -e '^up to date '; then
      say "brought Dreamer's skills for your agents ($FOR) up to date: $NEW new, $CHANGED changed (--no-skills leaves them out)"
    else
      # All of them new (or a version of Dreamer from before it said
      # which skills changed).
      say "wrote Dreamer's skills for your agents ($FOR; --no-skills leaves them out)"
    fi
  else
    say "could not write Dreamer's agent skills: $WHY"
    say "  write them later with: $DREAM skills install"
  fi
  return 0
}

# A running Dreamer server from the version this replaced: restart it now,
# so the new version serves. tmux and its sessions keep running, and open
# windows reconnect. DREAMER_NO_RESTART=1 leaves it running.
#
# `dream` is run by its full path, since $PREFIX/bin need not be on PATH,
# and the server it starts gets that directory on its PATH.
restart_server() {
  [ "${DREAMER_NO_RESTART:-0}" = 1 ] && return 0
  if [ "$OS" = Linux ] && command -v systemctl >/dev/null 2>&1 \
    && systemctl --user is-active --quiet dreamerd 2>/dev/null; then
    systemctl --user restart dreamerd && say "restarted Dreamer's server (systemd); your tmux sessions keep running"
    return 0
  fi
  # A server launchd runs (`dream service install`) is started again by
  # launchd, so it stays launchd's.
  if [ "$OS" = Darwin ] && command -v launchctl >/dev/null 2>&1; then
    AGENT="gui/$(id -u)/dev.dreamer.dreamerd"
    if launchctl print "$AGENT" >/dev/null 2>&1 \
      && launchctl kickstart -k "$AGENT" >/dev/null 2>&1; then
      say "restarted Dreamer's server (launchd); your tmux sessions keep running"
      return 0
    fi
  fi
  server_running || return 0
  if WHY="$(PATH="$PREFIX/bin:$PATH" "$DREAM" restart 2>&1)"; then
    say "restarted Dreamer's server; your tmux sessions keep running"
  else
    say "could not restart Dreamer's server: $WHY"
    say "it still runs the version this replaced; restart it with: $DREAM restart"
  fi
}

path_note() {
  case ":$PATH:" in
    *":$PREFIX/bin:"*) ;;
    *) say "add $PREFIX/bin to your PATH, for example: echo 'export PATH=\"$PREFIX/bin:\$PATH\"' >> ~/.profile" ;;
  esac
}

# How to install tmux here.
tmux_install() {
  if [ "$OS" = Darwin ]; then
    if command -v brew >/dev/null 2>&1; then echo "brew install tmux"
    elif command -v port >/dev/null 2>&1; then echo "sudo port install tmux"
    else echo "install Homebrew (https://brew.sh), then: brew install tmux"
    fi
  elif command -v apt-get >/dev/null 2>&1; then echo "sudo apt install tmux"
  elif command -v dnf >/dev/null 2>&1; then echo "sudo dnf install tmux"
  elif command -v pacman >/dev/null 2>&1; then echo "sudo pacman -S tmux"
  elif command -v zypper >/dev/null 2>&1; then echo "sudo zypper install tmux"
  elif command -v apk >/dev/null 2>&1; then echo "sudo apk add tmux"
  else echo "install tmux with your package manager"
  fi
}

# Dreamer requires tmux 3.8 or later and does not bring it. Without tmux
# its window has no session to show, so this is said last, where it is
# read. An older tmux than the required one is said the same way.
TMUX_REQUIRED_MAJOR=3
TMUX_REQUIRED_MINOR=8
TMUX_REQUIRED="$TMUX_REQUIRED_MAJOR.$TMUX_REQUIRED_MINOR"
tmux_note() {
  TMUX_BIN="$(command -v tmux 2>/dev/null || true)"
  if [ -z "$TMUX_BIN" ]; then
    # Where Dreamer's server also looks, whatever this shell's PATH is.
    for d in /opt/homebrew/bin /usr/local/bin; do
      if [ -x "$d/tmux" ]; then TMUX_BIN="$d/tmux"; break; fi
    done
  fi
  if [ -z "$TMUX_BIN" ]; then
    say "IMPORTANT: tmux is not installed. Dreamer requires tmux $TMUX_REQUIRED or later: until it is installed, Dreamer's window has no session to show."
    say "  to install it: $(tmux_install)"
    say "  then check that \`tmux -V\` says $TMUX_REQUIRED or later; if the package is older, build tmux from https://github.com/tmux/tmux/releases"
    return 0
  fi
  # "tmux 3.5a", "tmux next-3.9": the first number pair.
  set -- $("$TMUX_BIN" -V 2>/dev/null | sed -n 's/^tmux[^0-9]*\([0-9][0-9]*\)\.\([0-9][0-9]*\).*/\1 \2/p')
  [ $# -eq 2 ] || return 0
  if [ "$1" -lt "$TMUX_REQUIRED_MAJOR" ] || { [ "$1" -eq "$TMUX_REQUIRED_MAJOR" ] && [ "$2" -lt "$TMUX_REQUIRED_MINOR" ]; }; then
    say "IMPORTANT: $TMUX_BIN is tmux $1.$2. Dreamer requires tmux $TMUX_REQUIRED or later: with an older tmux, panes do not show."
    say "  to update it: $(tmux_install)"
    say "  if that package is still older than $TMUX_REQUIRED, build tmux from https://github.com/tmux/tmux/releases"
  fi
  return 0
}

if [ "$OS" = Darwin ]; then
  ditto -x -k "$ARCHIVE" "$WORK/unpacked" || die "could not unpack $ARCHIVE"
  APP="$WORK/unpacked/Dreamer.app"
  [ -x "$APP/Contents/MacOS/dreamer" ] || die "the archive does not look like a Dreamer release"
  codesign --verify --deep --strict "$APP" 2>/dev/null || die "Dreamer.app's code signature is not valid; not installing it"
  if ! spctl --assess --type execute "$APP" 2>/dev/null; then
    say "warning: macOS does not accept this build as notarized (a local or ad hoc build?)"
  fi
  VER="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$APP/Contents/Info.plist" 2>/dev/null || echo unknown)"

  if [ -z "$APP_DIR" ]; then
    if [ -w /Applications ]; then APP_DIR=/Applications; else APP_DIR="$HOME/Applications"; fi
  fi
  mkdir -p "$APP_DIR"
  RUNNING=0
  pgrep -x dreamer >/dev/null 2>&1 && RUNNING=1
  # Unpack beside the destination, then swap, so a failed copy leaves the
  # installed app as it was.
  rm -rf "$APP_DIR/.Dreamer.app.new"
  ditto "$APP" "$APP_DIR/.Dreamer.app.new" || die "could not write to $APP_DIR"
  rm -rf "$APP_DIR/Dreamer.app"
  mv "$APP_DIR/.Dreamer.app.new" "$APP_DIR/Dreamer.app"

  mkdir -p "$PREFIX/bin"
  for b in $MAC_TOOLS; do
    ln -sfn "$APP_DIR/Dreamer.app/Contents/MacOS/$b" "$PREFIX/bin/$b"
  done

  say "installed $VER as $APP_DIR/Dreamer.app"
  "$PREFIX/bin/dream" --version >/dev/null 2>&1 || say "warning: $PREFIX/bin/dream does not run on this system"
  restart_server
  add_web
  add_skills
  add_rust_target
  path_note
  if [ "$RUNNING" = 1 ]; then
    say "Dreamer is open: quit and reopen it to use $VER (your tmux sessions keep running)"
  else
    say "open Dreamer from Launchpad or Spotlight, or run: open -a Dreamer"
  fi
  tmux_note
  exit "$WEB_FAILED"
fi

# A per-user install this package replaces: its links in PREFIX/bin come
# first on PATH, and its launcher entry and service unit hide the
# package's, so they go. Dreamer Web and the rest of Dreamer's data stay.
remove_user_install() {
  [ -e "$HOME_DIR/current" ] || [ -d "$HOME_DIR/versions" ] || return 0
  for b in dreamer dreamerd dream dreamer-termapp; do
    case "$(readlink "$PREFIX/bin/$b" 2>/dev/null || true)" in
      "$HOME_DIR"/current/*|"$HOME_DIR"/versions/*) rm -f "$PREFIX/bin/$b" ;;
    esac
  done
  rm -rf "$HOME_DIR/current" "$HOME_DIR/versions" "$FONTS"
  rm -f "$DESKTOP"
  find "$ICONS" -name 'dev.dreamer.Dreamer.*' -type f -exec rm -f {} + 2>/dev/null || true
  command -v fc-cache >/dev/null 2>&1 && fc-cache -f "$DATA/fonts" >/dev/null 2>&1 || true
  if [ -f "$UNIT" ]; then
    ENABLED=0
    if command -v systemctl >/dev/null 2>&1 && systemctl --user is-enabled --quiet dreamerd 2>/dev/null; then
      ENABLED=1
      systemctl --user disable dreamerd >/dev/null 2>&1 || true
    fi
    rm -f "$UNIT"
    if command -v systemctl >/dev/null 2>&1; then
      systemctl --user daemon-reload >/dev/null 2>&1 || true
      [ "$ENABLED" = 1 ] && systemctl --user enable dreamerd >/dev/null 2>&1 || true
    fi
  fi
  say "replaced the per-user install in $HOME_DIR with the package (Dreamer Web and your settings stay)"
}

if [ "$MODE" = pacman ]; then
  say "installing the pacman package (sudo may ask for your password)"
  # stdin may be this script, piped to sh: pacman gets none.
  as_root pacman -U --noconfirm "$ARCHIVE" </dev/null \
    || die "pacman could not install the package (if a dependency failed to download, update the system with sudo pacman -Syu and run this again)"
  VER="$(pacman -Q dreamer 2>/dev/null | cut -d' ' -f2)"
  remove_user_install
  tighten "$DATA_DIR"
  if [ "$SERVICE" = 1 ] && command -v systemctl >/dev/null 2>&1; then
    systemctl --user daemon-reload && systemctl --user enable --now dreamerd && say "dreamerd service enabled"
  fi
  say "installed $VER with pacman (pacman -R dreamer removes it)"
  "$DREAM" --version >/dev/null 2>&1 || say "warning: $DREAM does not run on this system"
  restart_server
  add_web
  add_skills
  add_rust_target
  say "run \`dreamer\` (or find Dreamer in your app launcher)"
  exit "$WEB_FAILED"
fi

tar -xzf "$ARCHIVE" -C "$WORK/unpacked"
SRC="$(find "$WORK/unpacked" -mindepth 1 -maxdepth 1 -type d | head -n 1)"
[ -n "$SRC" ] && [ -x "$SRC/bin/dreamer" ] || die "the archive does not look like a Dreamer release"
VER="$(cat "$SRC/VERSION" 2>/dev/null || echo unknown)"

# Unpack the version, then switch the `current` link to it.
mkdir -p "$HOME_DIR/versions"
# By default this is Dreamer's data directory too, which must be 0700.
[ "$HOME_DIR" = "$DATA_DIR" ] && tighten "$HOME_DIR"
PREV="$(basename "$(readlink "$HOME_DIR/current" 2>/dev/null || echo none)")"
rm -rf "$HOME_DIR/versions/$VER"
mv "$SRC" "$HOME_DIR/versions/$VER"
ln -sfn "versions/$VER" "$HOME_DIR/current"
mkdir -p "$PREFIX/bin"
for b in dreamer dreamerd dream dreamer-termapp; do
  ln -sfn "$HOME_DIR/current/bin/$b" "$PREFIX/bin/$b"
done
# Keep the version this one replaced, for going back; drop older ones.
for old in "$HOME_DIR"/versions/*; do
  [ -d "$old" ] || continue
  case "$(basename "$old")" in "$VER"|"$PREV") ;; *) rm -rf "$old" ;; esac
done

# Font for other applications too (Dreamer loads its own copy regardless).
mkdir -p "$FONTS"
cp "$HOME_DIR/current/share/dreamer/fonts/"* "$FONTS/"
command -v fc-cache >/dev/null 2>&1 && fc-cache -f "$DATA/fonts" >/dev/null 2>&1 || true

mkdir -p "$(dirname "$DESKTOP")"
sed "s|^Exec=.*|Exec=$PREFIX/bin/dreamer|" "$HOME_DIR/current/share/applications/dev.dreamer.Dreamer.desktop" > "$DESKTOP"

# The icon, in each size, where the desktop file's Icon= finds it.
if [ -d "$HOME_DIR/current/share/icons/hicolor" ]; then
  mkdir -p "$ICONS"
  cp -R "$HOME_DIR/current/share/icons/hicolor/." "$ICONS/"
  touch "$ICONS"
fi

mkdir -p "$(dirname "$UNIT")"
sed "s|^ExecStart=.*|ExecStart=$PREFIX/bin/dreamerd|" "$HOME_DIR/current/share/systemd/user/dreamerd.service" > "$UNIT"
if [ "$SERVICE" = 1 ] && command -v systemctl >/dev/null 2>&1; then
  systemctl --user daemon-reload && systemctl --user enable --now dreamerd && say "dreamerd service enabled"
fi

say "installed $VER into $HOME_DIR"
"$PREFIX/bin/dream" --version >/dev/null 2>&1 || say "warning: $PREFIX/bin/dream does not run on this system"
restart_server
add_web
add_skills
add_rust_target
path_note
say "run \`dreamer\` (or find Dreamer in your app launcher)"
tmux_note
exit "$WEB_FAILED"
