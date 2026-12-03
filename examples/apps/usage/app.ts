import { app, ui, dreamer } from "dreamer";

interface Sample {
  time_unix_ms: number;
  cpu: number;
  cores: number[];
  memory_used: number;
  memory_total: number;
  load1: number;
  load5: number;
  load15: number;
}
interface Usage { latest: Sample; samples: Sample[] }

const GIB = 1024 * 1024 * 1024;
const percent = (v: number) => Math.round(v * 100) + "%";

app({
  state: {},
  // Asking keeps the daemon's one sampler going; when the app closes,
  // nobody asks and the sampler stops.
  refresh: 1000,
  load: async () => (await dreamer.system.usage({ history: 120 })) as Usage,
  view(_s, u: Usage) {
    const now = u.latest;
    const memory = now.memory_total > 0 ? now.memory_used / now.memory_total : 0;
    return ui.column({ key: "main", children: [
      ui.gauge({ key: "cpu", ratio: now.cpu, label: "cpu " + percent(now.cpu) + " of " + now.cores.length + " cores" }),
      ui.gauge({
        key: "memory",
        ratio: memory,
        label: "memory " + (now.memory_used / GIB).toFixed(1) + " of " + (now.memory_total / GIB).toFixed(1) + " GiB",
      }),
      ui.text({ key: "load", text: "load " + [now.load1, now.load5, now.load15].map((l) => l.toFixed(2)).join(" ") }),
      ui.chart({
        key: "trend",
        title: "CPU",
        series: [{ name: "cpu", points: u.samples.map((s) => [s.time_unix_ms, s.cpu * 100]) }],
        x: "time",
        yMin: 0,
        yMax: 100,
        yLabel: "%",
        legend: false,
      }),
    ]});
  },
});
