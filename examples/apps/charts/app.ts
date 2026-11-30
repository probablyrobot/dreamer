import { app, ui } from "dreamer";

// Two runs of a made-up training: the loss falls, with a little noise
// that depends only on the step, so every draw is the same.
const STEPS = 500;
const wobble = (i: number) => Math.sin(i * 0.37) * 0.04 + Math.sin(i * 0.11) * 0.03;
const train = Array.from({ length: STEPS }, (_, i) => [i, 2.2 * Math.exp(-i / 160) + 0.25 + wobble(i)]);
const evaluated = Array.from({ length: STEPS }, (_, i) => [i, 2.4 * Math.exp(-i / 190) + 0.4 + wobble(i + 40)]);

app({
  state: {},
  view: () =>
    ui.column({ key: "main", children: [
      ui.chart({
        key: "loss",
        title: "Loss",
        series: [
          { name: "train", points: train },
          { name: "eval", points: evaluated },
        ],
        xLabel: "step",
        yLabel: "loss",
        yMin: 0,
      }),
      ui.text({ key: "note", text: "The last 60 steps of train, as a sparkline:" }),
      ui.chart({ key: "recent", values: train.slice(-60).map((p) => p[1] * 20) }),
    ]}),
});
