# Host usage

`system.usage` reports how busy the machine is: CPU, memory, load, and
uptime. It is what a usage meter in a pinned pane reads, and what
`dream usage` prints.

```sh
dream usage                  # this machine
dream usage --host build     # a connected remote host
dream usage --json
```

```text
cpu     12% of 14 cores
memory  27.5 GiB of 36.0 GiB (76%)
load    3.24 2.25 2.16
uptime  15d 5h
```

## What a sample holds

| Field | Means |
| --- | --- |
| `cpu` | The share of CPU time in use over all cores, 0 to 1, since the sample before. |
| `cores` | The same for each core. |
| `memory_used`, `memory_total` | Bytes. On Linux, used is the total less what is available. On macOS it is what Activity Monitor calls memory used: app, wired, and compressed memory. |
| `load1`, `load5`, `load15` | The load averages over 1, 5, and 15 minutes. |
| `uptime_s` | Seconds since the machine started. |
| `time_unix_ms` | When the sample was taken. |

The daemon reads these from the system itself (`/proc` on Linux, the
kernel's own calls on macOS). It never starts a program to take a
sample.

## The method

`system.usage` takes:

| Parameter | Means |
| --- | --- |
| `history` | Also return this many of the newest samples, oldest first: what a chart draws. At most 600, which is ten minutes. |
| `once` | Read now, without keeping the sampler going. `dream usage` uses this. |

It answers with `latest` (the newest sample), `samples` (when you asked
for history), `step_ms` (how often the sampler reads, 1000), and
`sampling` (whether the sampler is running).

**One sampler for everybody.** A call without `once` counts as
listening. While calls keep coming, one sampler reads the host once a
second and keeps the last ten minutes, whoever is asking and however
many they are. Five seconds after the last listening call it stops, and
nothing is read until somebody asks again. So a meter that refreshes
every second costs one reading a second, and a closed meter costs
nothing.

## In an app

An app needs `system.usage` in its `capabilities`; without it the call
is refused. In a manifest app, a data source that refreshes is all it
takes:

```toml
capabilities = ["system.usage"]

[data.now]
method = "system.usage"
path = "latest"
refresh_ms = 1000

[data.history]
method = "system.usage"
params = { history = 300 }
path = "samples"
refresh_ms = 1000

[nodes.cpu]
type = "gauge"
source = "now"
field = "cpu"

[nodes.trend]
type = "chart"
source = "history"
x = "time_unix_ms"
y = "cpu"
axis = "time"
y_min = 0
y_max = 1
```

In a script app, call `dreamer.system.usage({ history: 300 })` in `load`
and set `refresh: 1000`.

## A remote host

Each daemon reports its own machine. `dream usage --host NAME` asks a
connected host's daemon (`hosts.call` with `system.usage`), so the
numbers are that host's, not yours.

## Grants

`system.usage` needs only the method in the grant: it touches no pane.
An agent or app whose grant does not list it is refused
([grants.md](grants.md)).
