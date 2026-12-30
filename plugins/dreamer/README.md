# Dreamer plugin for Claude Code and Codex

Give your agent a working view of [Dreamer](https://github.com/probablyrobot/dreamer),
an agentic workbench built on tmux. It can find the build that just
failed, open a shell to investigate, and make an app that shows you
the next failure as it happens.

The plugin connects Claude Code or Codex to `dream mcp --level elsewhere`.
By default, acting in your existing panes asks for approval. The grant
covers Dreamer's tools. Your harness manages its own file and shell
permissions.

Three skills guide the agent through common tasks.

- `dreamer-apps` builds, previews, tests, and installs native and web
  apps, from a single pane to a window with several views.
- `dreamer-config` changes themes, settings, hosts, and workspace layouts.
- `dreamer-manage` installs, updates, and checks Dreamer and its connections.

[Install Dreamer](https://github.com/probablyrobot/dreamer/blob/main/docs/install.md)
first. The plugin runs the `dream` on your `PATH`.

Claude Code:

```sh
claude plugin marketplace add probablyrobot/dreamer
claude plugin install dreamer@dreamer
```

Codex:

```sh
codex plugin marketplace add probablyrobot/dreamer
```

Then install `dreamer` from `/plugins`.

To change what the agent may do, edit the `--level` in `.mcp.json`
(Claude Code) or `mcp.json` (Codex): `observe`, `own`, or `elsewhere`. See
[the MCP page](https://github.com/probablyrobot/dreamer/blob/main/docs/mcp.md).

The skills here are copies of the ones `dream skills install` writes.
`cargo xtask plugin` refreshes them from the source.
