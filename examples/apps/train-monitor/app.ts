import { app, ui, dreamer } from "dreamer";

// The window's training shell, by the role window.yaml gave it. In a
// preview or a test there is no window, and the data comes from fixtures.
const shell = app.panes().train;
const pane = shell === undefined ? undefined : Number(String(shell).replace("%", ""));
// One collector per shell: it records every line that has a step and a
// loss, and keeps them when the daemon restarts.
const collector = "train-monitor-" + pane;
const LINE = "step[ =:]+(?P<step>\\d+).*?loss[ =:]+(?P<loss>[0-9]*\\.?[0-9]+(?:e[-+]?\\d+)?)";

interface Point { step: number; loss: number }
interface Data { points: Point[] }
interface Run { name: string; points: Point[] }

let collecting = false;
async function collect(): Promise<void> {
  if (collecting || pane === undefined) return;
  try {
    await dreamer.collect.create({
      name: collector,
      from: { panes: [pane] },
      when: { line: LINE, ignore_case: true },
      capture: { fields: [{ name: "step", value: "${step}" }, { name: "loss", value: "${loss}" }] },
      keep: { rows: 5000, max_age_s: 86400 },
      per_second: 100,
    });
  } catch (e) {
    // It is there already, from before a restart: carry on reading it.
  }
  collecting = true;
}

// A new run starts each time the step goes back.
function runs(points: Point[]): Run[] {
  const out: Run[] = [];
  for (const p of points) {
    const last = out[out.length - 1];
    if (!last || p.step <= last.points[last.points.length - 1].step) {
      out.push({ name: "run " + (out.length + 1), points: [p] });
    } else {
      last.points.push(p);
    }
  }
  return out;
}

const loss = (v: number) => v.toFixed(4);

app({
  state: {},
  refresh: 1000,
  async load(): Promise<Data> {
    if (pane === undefined) return { points: [] };
    await collect();
    const r = await dreamer.collect.query({ name: collector, panes: [pane], limit: 5000 });
    const field = (row: { fields: { name: string; value: string }[] }, name: string) =>
      Number((row.fields.find((f) => f.name === name) || { value: "NaN" }).value);
    return {
      points: r.rows
        .map((row) => ({ step: field(row, "step"), loss: field(row, "loss") }))
        .filter((p) => Number.isFinite(p.step) && Number.isFinite(p.loss)),
    };
  },
  // The main view: the runs, newest first.
  view(_s, d: Data) {
    const all = runs(d.points);
    return ui.table({
      key: "runs",
      title: "Runs",
      columns: ["run", "steps", "loss", "best"],
      rowKey: "run",
      rows: all
        .map((r) => ({
          run: r.name,
          steps: r.points[r.points.length - 1].step,
          loss: loss(r.points[r.points.length - 1].loss),
          best: loss(Math.min(...r.points.map((p) => p.loss))),
        }))
        .reverse(),
    });
  },
  views: {
    // The loss of the last four runs, by step.
    charts: (_s, d: Data) =>
      ui.chart({
        key: "loss",
        title: "Loss",
        series: runs(d.points)
          .slice(-4)
          .map((r) => ({ name: r.name, points: r.points.map((p) => [p.step, p.loss]) })),
        xLabel: "step",
        yLabel: "loss",
        yMin: 0,
      }),
    // What was read, newest last.
    log: (_s, d: Data) =>
      ui.log({
        key: "log",
        title: "Log",
        lines: d.points.slice(-200).map((p) => "step " + p.step + "  loss " + loss(p.loss)),
      }),
  },
});
