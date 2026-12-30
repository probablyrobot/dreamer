# Build a workbench around a running experiment

Suppose a training script prints a line like this five times a second.

```text
step 120 loss 0.8421
```

You can tell how the run is going *now*. What you want to know is whether
it's doing better than the last one at the same step. You could save
the log and plot it later. Here you'll build a place to see the answer
as the numbers come in.

You'll use a real Dreamer window app, a shell, and a little simulated
training output. The example needs [Dreamer and tmux](install.md) and a
[checkout of this repository](https://github.com/probablyrobot/dreamer).
It needs no model, dataset, GPU for training, or paid account. A
[connected harness](getting-started.md) can help you adapt it.

## Start with the question

Here's a brief you can give your agent from the repository root.

> Read `examples/apps/train-monitor`. Show me how I can compare the
> last four runs at the same step without changing my training script.
> Keep the training shell usable. Check the app and preview the run
> list with its fixtures before you install anything. Tell me which
> panes it can read and whether it can type into them.

There's a useful design decision in that last sentence. The monitor
needs to read measurements from *one* terminal. You can keep the
decision to stop a run or start another in your own hands.

## Try the application without running an experiment

Run these commands from the repository root. You can follow the entire
guide yourself or use these to check the work your agent does.

```sh
dream app check examples/apps/train-monitor
dream app preview examples/apps/train-monitor --text
dream app test examples/apps/train-monitor
```

Look for two things. The [manifest](../examples/apps/train-monitor/app.toml)
asks for `collect.create` and `collect.query`. At this point the check
can say `on no panes`. The shell doesn't exist yet. When the window
opens, the app gets access to the terminal its layout declares.

The preview shows a table with two runs, the newest first. Those measurements come from saved
sample data called *fixtures*. The test replays events against the
fixtures and compares the results with the expected screens.

Now install the package and open the window.

```sh
dream app install examples/apps/train-monitor
dream app launch dreamer.train-monitor
```

The live window starts with a run list, a chart, a shell titled
`train`, and a log. The sample runs are gone. The app is waiting for
measurements from that shell.

## Draw the first curve

In **the train shell**, change to the repository root if needed and run
the following commands, one after the other.

```sh
sh examples/apps/train-monitor/fixtures/fake-train.sh 40
sh examples/apps/train-monitor/fixtures/fake-train.sh 60
```

The first line of output starts at step zero. Watch the same measurement
appear as a point on the curve, a line in the log, and a value in the
table. When the second command starts at zero again, a new run appears.
Both runs begin at zero, so the table shows **39** and **59** as their
last steps. The curves overlap for the first 40 points because the
simulator prints the same values each time. The second continues for
another 20. If a column is cut off, widen the pane or zoom it with
Cmd-Shift-Enter on macOS or Ctrl-Shift-Enter on Linux.

If the chart stays empty, make sure you ran the commands in the shell
the app opened. `dream collect list` shows the collector named
`train-monitor-` followed by that pane's number. A second shell in the
same window is still a different source.

## Follow one measurement through the window

1. [`window.yaml`](../examples/apps/train-monitor/window.yaml) gives the
   shell a role, `train`. The app looks up `app.panes().train`, so it
   can find its own shell every time you open the window.
2. [`app.ts`](../examples/apps/train-monitor/app.ts) creates a
   [collector](collectors.md) for that pane. It picks `step` and `loss`
   out of matching lines. Your program keeps writing to its terminal
   exactly as it did before.
3. Once a second, the app queries the rows. A step less than or equal
   to the previous one starts a new run. Three views of one
   [app instance](termapp.md#app-instances) use those results. The
   chart compares up to four runs, the log shows up to 200 readings,
   and the table summarizes each run in the retained data.

The collector keeps at most 5,000 rows for up to a day. If a result
matters tomorrow, have your training program save it. The monitor is
a way to see a run while you can still do something about it.

## Make a change you can judge

Put your harness beside the work with **Open harness beside this pane**
in the command palette. Try a request that changes just one view.

> In a copy of the monitor with a new app ID, add a column showing how
> far the latest loss is above the best loss for that run. Make the
> difference easy to read at a glance. Add a fixture where the last
> step gets worse. Show me the preview and test it before installing.

A falling curve is a poor test of that change. Try feeding the new app
two points in its own training shell.

```sh
printf 'step 0 loss 0.4\nstep 1 loss 0.7\n'
```

You should see a difference of **0.3**. This small example gives you a
way to decide whether the agent understood the question. Keep it as a
[test case](termapp.md#testing-an-app) if you keep the change.

## Bring in an independent tool

With a development server already running on port 3000, open its page
on a [desktop with Dreamer Web](web-panes.md).

```sh
dream browser localhost:3000
```

The page can sit beside the experiment without knowing anything about
it. To give a page access to Dreamer, package a [web app](apps.md#build-a-web-app)
and declare the methods it needs. To coordinate independent programs,
use [messages](messages.md). For views that always change together,
the monitor's shared instance is usually simpler.

## Give the workbench a name

To make a reusable starting point, save this as `workshop.yaml` in the
repository root. The first window is a project shell where you can open
your harness. The second uses the installed app's own layout.

```yaml
version: 1
name: workshop
root: .
windows:
  - name: project
    layout:
      split: horizontal
      panes:
        - title: code
        - title: review
          size: 35%
  - app: dreamer.train-monitor
    name: experiments
```

```sh
dream workspace check ./workshop.yaml
dream workspace up ./workshop.yaml
```

Choose the `workshop` session in the desktop. The new training window
has its own shell. Your earlier experiment stays where it was. If a
session named `workshop` already exists, `up` leaves it alone and reports
the conflict.

To keep a layout you arranged by hand, capture that session in
Dreamer's configuration directory. Review the preview before saving.

```sh
dream workspace save workshop --no-commands --print
dream workspace save workshop --no-commands
```

Omitting `--no-commands` also records recoverable foreground commands.
Read them before replaying or sharing. A [workspace](workspaces.md) is a
recipe. tmux is what keeps today's experiment alive.

## Run on a machine you can spare

Say you have an SSH alias called `devbox` for a machine with a GPU.
Run these commands **on your laptop**.

```sh
dream hosts connect devbox
dream hosts list
```

Follow the [first connection instructions](remote.md#connect-to-a-host)
if you need to verify SSH or install the server. Open the host's session
and put the project there. **In a shell on devbox**, install the example
app and run `dream workspace check ./workshop.yaml` again. This time the
report describes the machine that will do the work.

The training shell, collector, and app logic live on devbox. Terminal
state and native views stream back over SSH. You can close the desktop
and return while the host and its tmux server keep running. For a
[temporary instance or container](remote.md#temporary-instances-and-containers),
copy out the results you need before you retire it.

## Decide what to keep

If the experiment answered your question, you can finish here. Close
the monitor's last view and its instance stops. Its terminals stay open.
Before closing a terminal, check what's running in it.

For a workbench you'll use again, save the installed package and the
captured workspace with the rest of your [environment](environment.md).

```sh
dream env init --name my-environment  # once, if you haven't initialized one
dream env status
dream env save -m "Keep the training workbench"
```

These saves are local. Keep the project, app source, and `./workshop.yaml`
in your project repository. For a tool other people will rely on, follow
[the path to a production app](apps.md#from-an-experiment-to-production).
