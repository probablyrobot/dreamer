# Build an environment around your work

A useful environment starts with a task. Bring the running work into view,
add the interfaces that help you understand it, and keep the parts you
want to use again. You can do this by hand or with a harness connected to
Dreamer's tools.

This guide uses existing apps, workspace files, and environment saves.
If this is your first session, start with [Getting started](getting-started.md).

## Begin with the work

Open your project in a shell. Run the tools you already use: an editor,
a test watcher, a development server, a training job. Split panes as
needed. tmux owns these processes, so the desktop can come and go while
they continue.

Open your harness in a pane beside them (the palette's "Open harness
beside this pane"). Give it the task and the boundaries that matter:

> Help me investigate this test failure. Read the test output and build
> a view of the failures I need to follow. Keep the original output
> available, and ask before running commands in my existing panes.

The harness can inspect terminal text, search across panes, and use
[collectors](collectors.md) to turn matching output into rows. A native
app can display those rows. The app makes the result easier to read;
the terminal remains available for the complete context retained by tmux.

For a training project, the useful view may be a plot. For a web project,
it may be the page under development beside its server. For an incident,
it may be a temporary table of events. The workflow is the same; the
interface follows the question.

## Add a first native tool

From your project directory:

```sh
dream app new panes
dream app check panes
dream app preview panes --text
dream app install panes
```

This creates and installs `local.panes`, a small pane browser. Keep the
source in your project if you want to change it later. An installed app
is a copy of a package; editing the source does not change that copy.
Use `dream app install panes --dev` during development.

To open it now in a new tab:

```sh
dream app launch local.panes
```

You can grow this into a tool for the project. [Apps](apps.md) walks
through state, handlers, API calls, and multiple views. A
[window app](termapp.md#window-apps) can own a layout that combines those
views with real terminals, named by role so the app can find them.

## Give the project a repeatable layout

Save this as `workshop.yaml` in the project directory:

```yaml
version: 1
name: workshop
root: .
windows:
  - name: work
    layout:
      split: horizontal
      panes:
        - title: project
        - app: local.panes
          size: 30%
```

Then check it and create the session:

```sh
dream workspace check ./workshop.yaml
dream workspace up ./workshop.yaml
```

The session has a shell rooted at the project and an app beside it.
Select the `workshop` session in the desktop. Open your harness in a
pane there to work with it. `up` refuses an existing session of the same name;
it does not replace running work.

A workspace is a recipe you can edit. Add another window, a command in a
pane, or an installed window app. [Workspaces](workspaces.md) describes
the fields. To capture a layout you made interactively instead:

```sh
dream workspace save workshop --no-commands
```

That writes a recipe under Dreamer's `workspaces/` directory, with the
current layout and directories. It does not capture the programs' memory,
shell variables, or scrollback. Omitting `--no-commands` also records
recoverable foreground commands; inspect those before replaying or sharing.

## Bring in a web interface

With your project's development server running on port 3000:

```sh
dream browser localhost:3000
```

This opens the page; it does not start the server. Once it belongs in the
layout, use `web: http://localhost:3000` on a pane in the workspace file.

An ordinary page is enough for a preview or documentation. To make the
page a tool that reads or acts on Dreamer, package it as a
[web app](apps.md#build-a-web-app). Its own page gets a bridge to the API,
limited by the permissions declared in its manifest. A web app can use
HTML, CSS, JavaScript, or Rust compiled to WebAssembly.

Web content needs Dreamer Web on a supported desktop. Its tmux pane
shows a placeholder when viewed from a plain terminal.

## Put computation on another machine

Connect a host you already reach through SSH:

```sh
dream hosts connect devbox
dream hosts list
```

If setup is needed, the command explains whether to verify SSH or install
the remote server. Follow [Remote hosts](remote.md#connect-to-a-host).
The host also needs tmux.

Select that host's session in Dreamer. Run the project and install its
apps on that host. The remote processes and native app logic run there;
the desktop draws the results here. A page at the remote host's
`localhost:3000` is reached through the SSH connection, while Chromium
renders it on your desktop machine.

A host has its own files, packages, settings, and harness logins. Connecting
does not copy these from your local machine. You can keep local and remote
sessions open in the desktop, but a tmux layout belongs to one host.
See [what runs where](remote.md#what-runs-where) before moving a setup.

## Keep it, reuse it, or let it go

There are several useful lifetimes:

| You want | Use |
| --- | --- |
| A temporary tool for one investigation | A pane app; close its pane when finished |
| Work to continue after you close the desktop | Leave its tmux panes running |
| One app shared across multiple views | An app instance; closing a view does not stop the instance |
| A layout you can recreate | A workspace file |
| Your setup saved and portable | An environment saved with `dream env` |
| A tool you use everywhere | A pinned app or a package you install in other environments |

After saving a workspace, version it with the rest of your configuration:

```sh
dream env init --name my-environment  # once, if not already initialized
dream env status
dream env save -m "Keep the project workbench"
```

Only files in Dreamer's configuration directory are part of this save.
Your source project, including `./panes` and `./workshop.yaml`, stays in
its own repository; the installed app package and the workspace captured
by `workspace save` are in the environment.

Closing a pane or tab ends its terminal processes. An instance can keep
running after its last view closes: inspect `dream app ps` and use
`dream app stop INSTANCE` when finished. Removing an installed package is
a separate choice, `dream app remove NAME`. You can discard today's
workspace while keeping a useful app for tomorrow.

For another machine, use the environment's
[publish and clone workflow](environment.md#publish-to-a-repository-of-your-own).
It carries the setup, not running work or every dependency on the machine.
