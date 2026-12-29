//! The configuration as a whole: what every key of `dreamer.yaml` means
//! ([`SCHEMA`]), and a check of every file Dreamer reads from the
//! configuration directory ([`check`]). Both are what `dream config schema`
//! and `dream config check` print, so a person or an agent can change the
//! configuration with confidence: look the key up, edit, check.

use std::path::{Path, PathBuf};

/// One key of `dreamer.yaml`.
#[derive(Debug, Clone, Copy)]
pub struct Key {
    /// Dotted path: `font.size`.
    pub path: &'static str,
    /// The kind of value and its allowed range or choices.
    pub kind: &'static str,
    /// The value without the key.
    pub default: &'static str,
    /// What it does.
    pub doc: &'static str,
    /// A valid value, as YAML.
    pub example: &'static str,
    /// Whether a change applies to running programs at once (live), or
    /// only to what starts next.
    pub live: bool,
}

/// Every key `dreamer.yaml` accepts. A test checks that all the examples
/// together form a valid file.
pub const SCHEMA: &[Key] = &[
    Key {
        path: "appearance",
        kind: "system | dark | light",
        default: "system",
        doc: "Dark or light for the whole window, terminals and chrome alike. Without terminal.theme it picks dreamer-dark or dreamer-light; system follows the OS.",
        example: "dark",
        live: true,
    },
    Key {
        path: "terminal.theme",
        kind: "theme name (see `dream themes`)",
        default: "dreamer-dark or dreamer-light, by appearance",
        doc: "The color scheme of every terminal; the chrome is drawn from it. A built-in name, or the name of a file in <config dir>/themes/ (alacritty-theme TOML, Ghostty, or kitty format).",
        example: "catppuccin-mocha",
        live: true,
    },
    Key {
        path: "terminal.cursor.style",
        kind: "block | bar | underline",
        default: "block",
        doc: "The cursor a program gets until it sets its own.",
        example: "bar",
        live: true,
    },
    Key {
        path: "terminal.cursor.blink",
        kind: "true | false",
        default: "false",
        doc: "Whether that cursor blinks.",
        example: "false",
        live: true,
    },
    Key {
        path: "font.family",
        kind: "font family name",
        default: "JetBrainsMono Nerd Font Mono",
        doc: "The terminal's font, and the chrome's. A monospace family installed on the system (or bundled).",
        example: "JetBrainsMono Nerd Font Mono",
        live: true,
    },
    Key {
        path: "font.size",
        kind: "number, 6 to 72 (points)",
        default: "13",
        doc: "The terminal's font size.",
        example: "14",
        live: true,
    },
    Key {
        path: "font.line_height",
        kind: "number, 0.8 to 3.0 (times the font size)",
        default: "1.2",
        doc: "The height of a terminal row.",
        example: "1.25",
        live: true,
    },
    Key {
        path: "font.letter_spacing",
        kind: "number, -3 to 10 (pixels)",
        default: "0",
        doc: "Extra space between terminal columns.",
        example: "0",
        live: true,
    },
    Key {
        path: "links.schemes",
        kind: "list of URI schemes",
        default: "[http, https, mailto]",
        doc: "Which hyperlinks a modifier-click may open.",
        example: "[http, https, mailto, file]",
        live: true,
    },
    Key {
        path: "clipboard.write",
        kind: "focused | allow | deny",
        default: "focused",
        doc: "Whether programs may write the system clipboard (OSC 52): only the focused pane's, any pane's, or none.",
        example: "focused",
        live: true,
    },
    Key {
        path: "clipboard.tmux",
        kind: "sync | from_tmux | to_tmux | off",
        default: "sync",
        doc: "How tmux's paste buffers and the system clipboard follow each other: a copy in tmux reaches the clipboard (under clipboard.write), and a copy in Dreamer becomes tmux's newest buffer.",
        example: "sync",
        live: true,
    },
    Key {
        path: "clipboard.copy_on_select",
        kind: "bool",
        default: "false",
        doc: "A finished mouse selection also goes to the system clipboard. It always goes to tmux's newest buffer (with clipboard.tmux sync or to_tmux), as marking text in tmux does.",
        example: "true",
        live: true,
    },
    Key {
        path: "clipboard.middle_click",
        kind: "paste | off",
        default: "paste",
        doc: "The middle button in a terminal pane that does not track the mouse pastes tmux's newest buffer.",
        example: "paste",
        live: true,
    },
    Key {
        path: "fallback.launch",
        kind: "argv list with one \"{command}\" element",
        default: "(none)",
        doc: "The terminal to open the attach command in, for what Dreamer does not draw (tmux modes, floating panes).",
        example: "[kitty, -e, \"{command}\"]",
        live: true,
    },
    Key {
        path: "providers.default",
        kind: "claude | codex | claude-api | openai-api",
        default: "(the first ready CLI: claude, then codex)",
        doc: "The agent provider used when a pane or command names none. An API adapter is used only when configured below.",
        example: "claude",
        live: false,
    },
    Key {
        path: "providers.claude_api",
        kind: "{model, key, base_url, max_tokens}",
        default: "(not configured)",
        doc: "The Claude API adapter (metered). model is required; key is env (ANTHROPIC_API_KEY), env:NAME, or keychain, never the key itself; max_tokens 1 to 200000 (default 4096).",
        example: "{model: claude-opus-5-5, key: env}",
        live: false,
    },
    Key {
        path: "providers.openai_api",
        kind: "{model, key, base_url, max_tokens}",
        default: "(not configured)",
        doc: "The OpenAI API adapter (metered), as providers.claude_api (key env is OPENAI_API_KEY).",
        example: "{model: gpt-5, key: env}",
        live: false,
    },
    Key {
        path: "agents.default",
        kind: "pi | claude | codex | opencode | name of a harness under agents",
        default: "pi",
        doc: "The agent harness a new session uses. A running session keeps the harness it started with.",
        example: "pi",
        live: false,
    },
    Key {
        path: "agents.approvals",
        kind: "ask | never",
        default: "ask",
        doc: "Whether an agent's action on a pane or window it did not create waits for your answer. `never` lets every agent session at the `elsewhere` level type into, rearrange, and close any pane without asking; sessions held to `own` or `observe` stay as they are.",
        example: "never",
        live: true,
    },
    Key {
        path: "agents.pi.version",
        kind: "latest | a release such as 1.5.2",
        default: "latest",
        doc: "The pi release Dreamer installs under its data directory (`dream agents update`). The previous release is kept for `dream agents rollback`.",
        example: "latest",
        live: false,
    },
    Key {
        path: "agents.pi.command",
        kind: "argv list",
        default: "(Dreamer's managed install)",
        doc: "Run this pi instead of the one Dreamer installs, such as your own `[pi]` on PATH.",
        example: "[pi]",
        live: false,
    },
    Key {
        path: "agents.pi.model",
        kind: "model name",
        default: "(the pi profile's provider, openai-codex, and its default model)",
        doc: "The model pi sessions ask for, as pi names it (`provider/model`).",
        example: "openai-codex/gpt-5.5",
        live: false,
    },
    Key {
        path: "agents.pi.agent_dir",
        kind: "absolute path, or ~/...",
        default: "(Dreamer's pi profile in its data directory)",
        doc: "The pi agent directory (PI_CODING_AGENT_DIR) for Dreamer's pi sessions, such as your own ~/.pi/agent.",
        example: "~/.pi/agent",
        live: false,
    },
    Key {
        path: "agents.pi.delegates",
        kind: "list of claude, codex",
        default: "[claude, codex]",
        doc: "The CLIs pi's Dreamer extension may hand tasks to (its claude_code and codex tools), each on its own login. An empty list turns delegation off.",
        example: "[codex]",
        live: false,
    },
    Key {
        path: "agents.claude.command",
        kind: "argv list",
        default: "[claude] (found on PATH)",
        doc: "How Claude Code is started.",
        example: "[claude]",
        live: false,
    },
    Key {
        path: "agents.claude.model",
        kind: "model name",
        default: "(Claude Code's own default)",
        doc: "The model Claude Code sessions ask for.",
        example: "opus",
        live: false,
    },
    Key {
        path: "agents.codex.command",
        kind: "argv list",
        default: "[codex] (found on PATH)",
        doc: "How the Codex CLI is started.",
        example: "[codex]",
        live: false,
    },
    Key {
        path: "agents.codex.model",
        kind: "model name",
        default: "(Codex's own default)",
        doc: "The model Codex sessions ask for.",
        example: "gpt-5.5",
        live: false,
    },
    Key {
        path: "agents.opencode.command",
        kind: "argv list",
        default: "[opencode] (found on PATH)",
        doc: "How opencode is started. Sessions add `acp` to run its ACP server; in a pane it runs as given.",
        example: "[opencode]",
        live: false,
    },
    Key {
        path: "agents.opencode.mode",
        kind: "session mode id",
        default: "(opencode's own default)",
        doc: "The session mode, which for opencode is its primary agent, set with session/set_mode when a session starts. Mode ids are opencode's own.",
        example: "build",
        live: false,
    },
    Key {
        path: "agents.NAME",
        kind: "{protocol: pi | claude | codex | opencode | acp, command, model, mode}",
        default: "(none)",
        doc: "Another harness: an agent that speaks the Agent Client Protocol on its standard streams (protocol: acp, with its command), or another configuration of pi, Claude Code, Codex, or opencode. NAME is letters, digits, - and _; set agents.default to NAME to use it.",
        example: "{protocol: acp, command: [gemini, --experimental-acp]}",
        live: false,
    },
    Key {
        path: "agents.NAME.protocol",
        kind: "pi | claude | codex | opencode | acp",
        default: "(none; a custom harness must say)",
        doc: "How Dreamer talks to the harness NAME: acp for an agent that speaks the Agent Client Protocol on its standard streams, or the built-in harness whose program and protocol it uses.",
        example: "acp",
        live: false,
    },
    Key {
        path: "agents.NAME.command",
        kind: "argv list",
        default: "(the program its protocol names, found on PATH; acp has none and needs one)",
        doc: "How the harness NAME is started: the program first, then its arguments.",
        example: "[gemini, --experimental-acp]",
        live: false,
    },
    Key {
        path: "agents.NAME.model",
        kind: "model name",
        default: "(the harness's own default)",
        doc: "The model NAME's sessions ask for. Not for protocol: opencode, which picks its model from its own configuration.",
        example: "gemini-2.5-pro",
        live: false,
    },
    Key {
        path: "agents.NAME.mode",
        kind: "session mode id",
        default: "(the agent's own default)",
        doc: "For protocol: acp and opencode only: the session mode set with session/set_mode when a session starts. Mode ids are the agent's own.",
        example: "default",
        live: false,
    },
    Key {
        path: "pinned",
        kind: "list of pins",
        default: "[] (no pinned panes)",
        doc: "Panes the daemon adds across a side of every tmux window created from then on. Each pin has exactly one of run, exec, shell, web, and app, and may have side, size, name, windows.except, and existing; the pinned[] entries describe them. `dream pin list` shows the pins.",
        example: "[{run: btop, side: bottom, size: 8}]",
        live: true,
    },
    Key {
        path: "pinned[].run",
        kind: "one-line command",
        default: "(none)",
        doc: "The pane runs your shell with this command typed into it; the shell stays when the command ends.",
        example: "btop",
        live: true,
    },
    Key {
        path: "pinned[].exec",
        kind: "argv list",
        default: "(none)",
        doc: "The pane runs this program as its process: the program first, then its arguments, no shell.",
        example: "[tail, -F, /var/log/system.log]",
        live: true,
    },
    Key {
        path: "pinned[].shell",
        kind: "command",
        default: "(none)",
        doc: "The pane runs this command with /bin/sh -c and closes when it ends.",
        example: "'uptime; sleep 60'",
        live: true,
    },
    Key {
        path: "pinned[].web",
        kind: "URL with its scheme",
        default: "(none)",
        doc: "The pane is a web pane showing this page.",
        example: "http://localhost:6006/",
        live: true,
    },
    Key {
        path: "pinned[].app",
        kind: "installed app's name",
        default: "(none)",
        doc: "The pane is a view pane of one instance of this installed pane app, shared by every window.",
        example: "dreamer.notifications",
        live: true,
    },
    Key {
        path: "pinned[].view",
        kind: "view name",
        default: "main",
        doc: "With app: which of the app's views the pane shows.",
        example: "main",
        live: true,
    },
    Key {
        path: "pinned[].side",
        kind: "left | right | top | bottom",
        default: "right",
        doc: "The side of the window the pane spans: the whole height at left and right, the whole width at top and bottom.",
        example: "bottom",
        live: true,
    },
    Key {
        path: "pinned[].size",
        kind: "percent 5% to 80% | columns or rows 1 to 500",
        default: "25%",
        doc: "How much of the window the pane takes: a share of its width (left, right) or height (top, bottom), which scales with the window, or a fixed number of columns or rows.",
        example: "30%",
        live: true,
    },
    Key {
        path: "pinned[].name",
        kind: "letters, digits, - and _, at most 40",
        default: "(made from the program, the page's host, or the app)",
        doc: "The pin's name, unique among the pins; `dream pin show NAME` and `dream pin hide NAME` use it.",
        example: "syslog",
        live: true,
    },
    Key {
        path: "pinned[].windows.except",
        kind: "list of window names",
        default: "[]",
        doc: "Windows with one of these names get no pin.",
        example: "[scratch]",
        live: true,
    },
    Key {
        path: "pinned[].existing",
        kind: "bool",
        default: "false",
        doc: "Whether the pin is also added to windows that were open when it came into force. By default only new windows get it.",
        example: "true",
        live: true,
    },
    Key {
        path: "tiers.cold_after",
        kind: "a wait (90s, 30m, 2h) | never",
        default: "30m",
        doc: "A pane that nothing follows (no window shows it, no tap or filter reads it) and that has written nothing for this long goes Cold: its mirror is dropped until something asks for it again.",
        example: "1h",
        live: true,
    },
    Key {
        path: "tiers.warm_limit",
        kind: "whole number of panes | none",
        default: "128",
        doc: "At most this many Warm panes that nothing follows; beyond it the quietest go Cold. A Warm pane holds about 1 KiB per line of history.",
        example: "256",
        live: true,
    },
    Key {
        path: "tiers.warm_memory",
        kind: "a size (512MiB, 2GiB) | none",
        default: "1GiB",
        doc: "At most this much memory held by all the host's mirrors together, an estimate from each mirror's screen, history, and journal; beyond it the quietest panes that nothing follows go Cold. Followed panes are never demoted, so they alone can hold more.",
        example: "512MiB",
        live: true,
    },
    Key {
        path: "window.decorations",
        kind: "full | none",
        default: "full",
        doc: "Whether desktop windows have the system's title bar and its close, zoom, and minimize buttons. With none the tab strip still moves the window (double-click zooms it), and the window still resizes from its edges.",
        example: "none",
        live: true,
    },
    Key {
        path: "window.pinned_in_navigation",
        kind: "bool",
        default: "false",
        doc: "Whether the desktop's next-pane command, and its shortcuts for the pane on a side, visit pinned panes. By default they skip them; a click still focuses one.",
        example: "true",
        live: true,
    },
    Key {
        path: "window.pane_gap",
        kind: "pixels | cell",
        default: "2",
        doc: "What the desktop leaves between neighbouring panes: pixels from 0 to 64 (never more than a cell), or cell for the whole cell tmux leaves there, with every pane on the cell grid. Only the desktop's drawing changes; tmux's layout and what plain tmux clients show stay as they are.",
        example: "6",
        live: true,
    },
    Key {
        path: "window.prefix_hint",
        kind: "bool",
        default: "true",
        doc: "Whether the prefix label, half a second after tmux's prefix is pressed, lists what the next key can do: the keys your tmux server has for moving between panes, zoom, a new tab, the splits, closing a pane, renaming, and copy mode. false keeps the label alone.",
        example: "false",
        live: true,
    },
    Key {
        path: "memory.provider",
        kind: "files | sqlite | kosmonaut",
        default: "sqlite",
        doc: "What keeps durable memory (dream memory, the memory.* API): sqlite is one SQLite database for the user on this machine (<data dir>/memory.sqlite), where links are edges and recall also follows them; the first time it reaches a scope it copies in, once, what files kept there; files is one markdown file per memory and a MEMORY.md index, under <config dir>/memory/ for the user and .dreamer/memory/ in a project; kosmonaut keeps memories on a Kosmonaut server (a build with the kosmonaut feature). dream memory import and export copy between files and the others.",
        example: "files",
        live: true,
    },
    Key {
        path: "web.component",
        kind: "ask | auto | never",
        default: "ask",
        doc: "Dreamer Web, the Chromium component web panes need (about 150 MB): ask offers it once at the first start and in each web pane that needs it, and downloads nothing without a yes; auto adds it without asking when something needs it; never offers nothing, and web panes say it is turned off. A copy already on the system is used in place before anything is downloaded.",
        example: "auto",
        live: true,
    },
    Key {
        path: "web.url",
        kind: "address",
        default: "the release",
        doc: "Where to download Dreamer Web from instead of the release: the archive's https, http, or file address, or a directory's that holds it (with its .sha256 beside it). DREAMER_WEB_URL, when set, comes first.",
        example: "https://downloads.example.com/dreamer-web/",
        live: true,
    },
    Key {
        path: "web.downloads.folder",
        kind: "absolute path, or one from ~/",
        default: "~/Downloads (Linux: the XDG download directory)",
        doc: "Where a download in a web pane is saved, once you choose Save in the pane. Without it: ~/Downloads on macOS; on Linux XDG_DOWNLOAD_DIR from user-dirs.dirs, else ~/Downloads. Made if it is not there.",
        example: "~/Downloads/web",
        live: true,
    },
    Key {
        path: "web.color",
        kind: "srgb | display",
        default: "srgb",
        doc: "The color space web panes are drawn in. srgb matches the rest of the window: wide-gamut colors (Display P3 images, video, CSS color(display-p3 ...)) are clamped to sRGB. display draws pages in the display's own color space, so they keep their saturation on a wide-gamut display. Chromium reads it when it starts (the first web pane), so a change applies after Dreamer restarts.",
        example: "display",
        live: false,
    },
    Key {
        path: "web.tmux_prefix",
        kind: "bool",
        default: "true",
        doc: "Whether tmux's prefix is Dreamer's while a web page has the keys. true: the prefix and the key after it do what they do in a terminal pane (prefix z zooms the pane, prefix and an arrow moves to another), and the prefix pressed twice gives the page one prefix key. false: a web pane leaves the prefix to its page, like any other key.",
        example: "false",
        live: true,
    },
    Key {
        path: "env.autosave",
        kind: "bool",
        default: "true",
        doc: "Save the environment (dream env) when Dreamer itself changes it: an app installed, rolled back or removed, a theme picked in the desktop. Only the files that change are saved; your own edits wait for dream env save. Does nothing until dream env init has run.",
        example: "false",
        live: true,
    },
    Key {
        path: "catalog.refresh",
        kind: "bool",
        default: "true",
        doc: "Fetch the app repositories (dream app repo) again once a day, so dream app search knows what they hold now. Each fetch downloads a repository whole and sends nothing about what is installed here. Off: only dream app repo update fetches.",
        example: "false",
        live: true,
    },
    Key {
        path: "remote.outbound",
        kind: "any | loopback | list of names, addresses and ranges",
        default: "any",
        doc: "What this machine's daemon may connect to when another machine's Dreamer shows this machine's web pages through it. `loopback` keeps it to this machine's own ports. A list allows the loopback and what its rules match: a name (`*` stands for any run of characters), an address, or a range such as 10.0.0.0/8, each optionally with :PORT.",
        example: "['*.corp.example', '10.0.0.0/8']",
        live: true,
    },
    Key {
        path: "tmux.server",
        kind: "dreamer | default | socket name",
        default: "dreamer",
        doc: "The tmux server Dreamer drives. dreamer is Dreamer's own (tmux -L dreamer), which Dreamer starts when it is not running; your own tmux sessions stay out of it. default is your default tmux server, the one plain tmux uses: Dreamer then shows its sessions and attaches a client to each. Any other name is tmux -L NAME. The -L and --tmux-socket-path options come first. Applies when the daemon starts.",
        example: "default",
        live: false,
    },
    Key {
        path: "tmux.server_path",
        kind: "absolute path, or one from ~/",
        default: "(none)",
        doc: "The tmux server at this socket path (tmux -S PATH), instead of tmux.server. Applies when the daemon starts.",
        example: "~/.tmux-work.sock",
        live: false,
    },
    Key {
        path: "tmux.config",
        kind: "dreamer | user | none | absolute path, or one from ~/",
        default: "dreamer",
        doc: "What Dreamer's own server reads. dreamer is tmux.conf in Dreamer's configuration directory: Dreamer writes it with settings tuned for Dreamer when it is missing (no wait after Escape, extended keys, focus events, clipboard, true colour, a long history) and never overwrites it, so edit it freely; saving it applies it. user reads your own tmux configuration (~/.tmux.conf or ~/.config/tmux/tmux.conf) instead; none reads none; a path reads that file. Your default tmux server, when Dreamer drives it, is never reconfigured.",
        example: "none",
        live: false,
    },
    Key {
        path: "tmux.key_tables",
        kind: "bool",
        default: "true",
        doc: "Whether a Dreamer window follows the tmux server's key tables as a tmux client does: a key bound without a prefix (bind-key -n) runs its binding instead of reaching the program, a repeating key (bind-key -r) repeats without the prefix for tmux's repeat-time, and a mode entered by a key (switch-client -T) holds until it is left, its name showing where the prefix label does. tmux's own defaults bind no key without a prefix, so this takes keys from programs only when your configuration or a key scheme binds some. false keeps to the prefix and one key after it.",
        example: "false",
        live: true,
    },
    Key {
        path: "render.frames",
        kind: "off | on | always",
        default: "on",
        doc: "Whether desktop windows may show a pane from the daemon's screen frames instead of following every byte the pane writes with their own terminal engine. off follows every byte; on accepts frames for a pane the daemon switches to them; always follows every pane the window shows on frames, for checks: such a pane has no local scrollback, selection, or search. Applies to panes a window starts following after the change. DREAMER_RENDER_FRAMES, when set, comes first.",
        example: "off",
        live: false,
    },
    Key {
        path: "render.frames_above",
        kind: "a rate per second (256KiB, 1MiB)",
        default: "512KiB",
        doc: "The daemon switches a pane that a window follows with render.frames on to screen frames once the pane writes more than this a second, measured over render.frames_dwell. Typing, build logs, and full-screen programs stay well under it; cat of a large file is far over.",
        example: "4MiB",
        live: true,
    },
    Key {
        path: "render.frames_below",
        kind: "a rate per second (256KiB, 1MiB)",
        default: "128KiB",
        doc: "The daemon switches such a pane back to the byte stream once it writes less than this a second, measured over render.frames_dwell. Must be less than render.frames_above, so a pane at the threshold does not flip.",
        example: "64KiB",
        live: true,
    },
    Key {
        path: "render.frames_dwell",
        kind: "a time (500ms, 1s)",
        default: "1s",
        doc: "The least time a pane stays on either feed before the daemon switches it on its own, and the window its output rate is measured over.",
        example: "2s",
        live: true,
    },
    Key {
        path: "render.frames_hold",
        kind: "a time (500ms, 2s)",
        default: "2s",
        doc: "How long a pane stays on the byte stream after you stop selecting, scrolling back, or searching in it, before the daemon may switch it to frames again.",
        example: "5s",
        live: true,
    },
    Key {
        path: "memory.sqlite.path",
        kind: "absolute path or ~/path",
        default: "<data dir>/memory.sqlite",
        doc: "The sqlite provider's database file: one per user, every project's memories in it, each tagged with its project. Made on the first memory call.",
        example: "~/.local/share/dreamer/memory.sqlite",
        live: true,
    },
    Key {
        path: "memory.kosmonaut.url",
        kind: "grpc://host:port | unix:/path",
        default: "none (required with provider: kosmonaut)",
        doc: "The Kosmonaut server: grpc://host:port over the network, or unix:/path for a socket on this machine. When the server cannot be reached, memory calls fail with memory unavailable and agent sessions go on without memory. Kosmonaut runs only as a server; for a database on this machine use provider: sqlite.",
        example: "grpc://memory.example:7687",
        live: true,
    },
    Key {
        path: "memory.kosmonaut.tls",
        kind: "boolean",
        default: "true (false for unix:)",
        doc: "TLS to the server, checked against the Mozilla root certificates. false is allowed only to this machine (localhost, 127.0.0.1, [::1]).",
        example: "true",
        live: true,
    },
    Key {
        path: "memory.kosmonaut.token_env",
        kind: "environment variable name",
        default: "none (no token)",
        doc: "The environment variable in dreamerd's environment that holds the server's bearer token, read at each call. The token itself is never in the settings. Without it, no token is sent (a server with authentication off).",
        example: "KOSMONAUT_TOKEN",
        live: true,
    },
    Key {
        path: "memory.embedder",
        kind: "{kind: static, path} | {kind: local, command, dimension, timeout} | {kind: openai, model, key_env, url, dimension, timeout}",
        default: "none (no vectors)",
        doc: "Optional, for sqlite and kosmonaut: what turns memories into vectors, so recall also finds memories near the query in meaning. static reads word vectors from a file (word2vec text format); local runs a program that reads a JSON array of texts and prints a JSON array of vectors; openai sends the texts to OpenAI's embeddings API with the key in the environment variable key_env (url, default https://api.openai.com/v1, must be https unless it is this machine; timeout per request, default 30s). Without it, recall is by words and links. It was memory.kosmonaut.embedder, which is still read for now, with a note.",
        example: "{kind: openai, model: text-embedding-3-small, key_env: OPENAI_API_KEY}",
        live: true,
    },
];

/// What the live configuration files look like now: `dreamer.yaml` and
/// every file in `themes/`, each with its length and modification time.
/// Programs that apply the configuration live compare stamps to see a
/// change (a few `stat` calls; cheap enough to take every second).
pub fn stamp(dir: &Path) -> Vec<(PathBuf, u64, Option<std::time::SystemTime>)> {
    let one = |p: PathBuf| {
        let m = std::fs::metadata(&p).ok();
        let len = m.as_ref().map_or(0, std::fs::Metadata::len);
        let modified = m.and_then(|m| m.modified().ok());
        (p, len, modified)
    };
    let mut out = vec![one(dir.join("dreamer.yaml"))];
    if let Ok(entries) = std::fs::read_dir(dir.join("themes")) {
        let mut themes: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        themes.sort();
        out.extend(themes.into_iter().map(one));
    }
    out
}

/// One file's verdict.
#[derive(Debug)]
pub struct Checked {
    pub file: PathBuf,
    /// `None` when the file is fine (or absent, which means defaults).
    pub problem: Option<String>,
    /// The file exists.
    pub exists: bool,
    /// What should change though the file works: a setting that moved.
    pub notes: Vec<String>,
}

/// Check every file Dreamer reads from configuration directory `dir`:
/// `dreamer.yaml` (including the theme it names), every theme file in
/// `themes/`, `env.toml`, `startup.yaml` and the scripts, collectors and
/// filters it declares,
/// `extensions.yaml` with this machine's `local/extensions.yaml`, and
/// `hosts.yaml`. Each is checked with the
/// same parser the programs use.
pub fn check(dir: &Path) -> Vec<Checked> {
    check_with(dir, &crate::startup::Checks::BASIC)
}

/// [`check`], with `checks` saying whether a script declared in
/// `startup.yaml` compiles and whether a declared definition is one:
/// those need the script runtime and the API's types, which the caller
/// has.
pub fn check_with(dir: &Path, checks: &crate::startup::Checks<'_>) -> Vec<Checked> {
    let mut out = Vec::new();
    let settings = dir.join("dreamer.yaml");
    out.push(match std::fs::read_to_string(&settings) {
        Ok(text) => {
            let parsed = crate::settings::parse_settings(&text, Some(&settings));
            Checked {
                notes: parsed
                    .as_ref()
                    .map(|s| [s.notes.clone(), s.memory.notes.clone()].concat())
                    .unwrap_or_default(),
                problem: parsed.err().map(|e| e.to_string()),
                file: settings,
                exists: true,
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Checked {
            file: settings,
            problem: None,
            exists: false,
            notes: Vec::new(),
        },
        Err(e) => Checked {
            problem: Some(e.to_string()),
            file: settings,
            exists: true,
            notes: Vec::new(),
        },
    });
    let themes = dir.join("themes");
    let (listed, problems) = crate::themes::all(Some(&themes));
    for l in listed.into_iter().filter_map(|l| l.file) {
        out.push(Checked {
            file: l,
            problem: None,
            exists: true,
            notes: Vec::new(),
        });
    }
    for p in problems {
        // "<file>: <why>"
        let (file, why) = p.split_once(": ").unwrap_or((&p, ""));
        out.push(Checked {
            file: PathBuf::from(file),
            problem: Some(why.to_owned()),
            exists: true,
            notes: Vec::new(),
        });
    }
    let env = crate::env::env_path(dir);
    if env.exists() {
        out.push(Checked {
            problem: crate::env::check(dir, env!("CARGO_PKG_VERSION")).err(),
            file: env,
            exists: true,
            notes: Vec::new(),
        });
    }
    for (file, problem) in crate::window_app::check_user_layouts(dir) {
        out.push(Checked {
            notes: problem
                .is_some()
                .then(|| "the app's own window.yaml opens instead until this is fixed".to_owned())
                .into_iter()
                .collect(),
            file,
            problem,
            exists: true,
        });
    }
    if let Some((file, problem, notes)) = crate::startup::check(dir, checks) {
        out.push(Checked {
            file,
            problem,
            exists: true,
            notes,
        });
    }
    for (file, problem, notes) in crate::extensions::check(dir) {
        out.push(Checked {
            file,
            problem,
            exists: true,
            notes,
        });
    }
    let hosts = dir.join("hosts.yaml");
    if hosts.exists() {
        out.push(Checked {
            problem: std::fs::read_to_string(&hosts)
                .map_err(|e| e.to_string())
                .and_then(|t| {
                    crate::hosts::parse_hosts(&t, Some(&hosts))
                        .map(drop)
                        .map_err(|e| e.to_string())
                })
                .err(),
            file: hosts,
            exists: true,
            notes: Vec::new(),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every documented key, at its example value, makes a valid file:
    /// the schema describes keys the parser accepts.
    #[test]
    fn every_documented_key_is_accepted_at_its_example() {
        let mut yaml = String::new();
        for k in SCHEMA {
            let parts: Vec<&str> = k.path.split('.').collect();
            let (last, parents) = parts.split_last().expect("path");
            // Keys that apply only beside another.
            let beside = match k.path {
                "memory.kosmonaut.tls" | "memory.kosmonaut.token_env" => {
                    "url: grpc://memory.example:7687, "
                }
                "agents.NAME.model" | "agents.NAME.mode" => "protocol: acp, command: [agent], ",
                "agents.NAME.command" => "protocol: acp, ",
                "agents.NAME.protocol" => "command: [agent], ",
                _ => "",
            };
            // A pin says what it runs.
            let pin = match k.path {
                "pinned[].view" => "app: dreamer.notifications, ",
                "pinned[].side"
                | "pinned[].size"
                | "pinned[].name"
                | "pinned[].windows.except"
                | "pinned[].existing" => "run: btop, ",
                _ => "",
            };
            let mut line = format!("{beside}{last}: {}", k.example);
            for p in parents.iter().rev() {
                // `pinned[]`: a key of each item of the list `pinned`.
                line = match p.strip_suffix("[]") {
                    Some(list) => format!("{list}: [{{{pin}{line}}}]"),
                    None => format!("{p}: {{{line}}}"),
                };
            }
            yaml.push_str(&line);
            yaml.push('\n');
            crate::settings::parse_settings(&line, None)
                .unwrap_or_else(|e| panic!("{}: {e}", k.path));
        }
        assert!(
            SCHEMA
                .iter()
                .all(|k| !k.doc.is_empty() && !k.kind.is_empty())
        );
    }

    /// The keys inside a `pinned:` item and inside a harness of the user's
    /// own are listed one by one, as every other nested key is.
    #[test]
    fn a_pin_s_keys_and_a_custom_harness_s_fields_are_listed() {
        for path in [
            "pinned",
            "pinned[].run",
            "pinned[].exec",
            "pinned[].shell",
            "pinned[].web",
            "pinned[].app",
            "pinned[].view",
            "pinned[].side",
            "pinned[].size",
            "pinned[].name",
            "pinned[].windows.except",
            "pinned[].existing",
            "agents.NAME.protocol",
            "agents.NAME.command",
            "agents.NAME.model",
            "agents.NAME.mode",
        ] {
            assert!(SCHEMA.iter().any(|k| k.path == path), "{path}");
        }
    }

    #[test]
    fn env_toml_is_checked_when_present_and_a_newer_requirement_is_a_problem() {
        let d = std::env::temp_dir().join(format!("drm-check-env-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("dir");
        let env_of = |r: &[Checked]| {
            r.iter()
                .find(|c| c.file.ends_with("env.toml"))
                .map(|c| c.problem.clone())
        };
        assert_eq!(env_of(&check(&d)), None, "absent: not an environment");
        std::fs::write(
            d.join("env.toml"),
            crate::env::starter("me", env!("CARGO_PKG_VERSION")),
        )
        .expect("write");
        assert_eq!(env_of(&check(&d)), Some(None), "the starter file is fine");
        std::fs::write(
            d.join("env.toml"),
            "schema_version = 1\nname = \"me\"\ndreamer = \">=999\"\n",
        )
        .expect("write");
        let problem = env_of(&check(&d)).flatten().expect("too new");
        assert!(problem.contains(">=999"), "{problem}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_broken_settings_file_and_a_broken_theme_are_each_reported() {
        let d = std::env::temp_dir().join(format!("drm-check-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("themes")).expect("dir");
        std::fs::write(d.join("dreamer.yaml"), "font:\n  size: 99\n").expect("write");
        std::fs::write(d.join("themes/half.toml"), "[colors.primary]\n").expect("write");
        let r = check(&d);
        let bad: Vec<&Checked> = r.iter().filter(|c| c.problem.is_some()).collect();
        assert_eq!(bad.len(), 2, "{r:?}");
        assert!(
            bad[0]
                .problem
                .as_deref()
                .unwrap_or("")
                .contains("font.size"),
            "{r:?}"
        );
        std::fs::write(d.join("dreamer.yaml"), "appearance: light\n").expect("write");
        std::fs::remove_file(d.join("themes/half.toml")).expect("rm");
        assert!(check(&d).iter().all(|c| c.problem.is_none()));
        // A moved key still works, with a note.
        std::fs::write(
            d.join("dreamer.yaml"),
            "memory:\n  kosmonaut:\n    embedder: {kind: static, path: /v/words.vec}\n",
        )
        .expect("write");
        let r = check(&d);
        assert!(r.iter().all(|c| c.problem.is_none()), "{r:?}");
        assert!(
            r[0].notes.iter().any(|n| n.contains("memory.embedder")),
            "{r:?}"
        );
        // A key that is no longer used is accepted, with a note.
        std::fs::write(d.join("dreamer.yaml"), "drawer:\n  side: right\n").expect("write");
        let r = check(&d);
        assert!(r.iter().all(|c| c.problem.is_none()), "{r:?}");
        assert!(r[0].notes.iter().any(|n| n.contains("`drawer:`")), "{r:?}");
        assert!(SCHEMA.iter().all(|k| !k.path.starts_with("drawer")));
        let _ = std::fs::remove_dir_all(&d);
    }
}
