//! `dream app new`: a working package to start from, one of a few
//! templates kept in this program. Each is a script app (`app.ts`) with
//! the fixtures to preview and test it, the declarations for an editor,
//! and the expected screens of its test recorded.

use std::path::{Path, PathBuf};

pub const USAGE: &str = "usage: dream app new NAME [--template table|form|monitor|browse|chat|window|web-rust] [--dir DIR]";

/// A template: its capabilities and its files beside `app.toml`.
struct Template {
    name: &'static str,
    capabilities: &'static [&'static str],
    all_panes: bool,
    files: &'static [(&'static str, &'static str)],
}

const EVENTS_HEADER: &str = "\
# One event per line, as the app protocol sends them: key, text, select,
# scroll, or component. `dream app test` replays them and compares the
# screen after each with fixtures/expect/NNN.txt (000.txt is the first
# view); `dream app test DIR --update` records them again.
";

const TABLE_TS: &str = r#"import { app, ui, dreamer } from "dreamer";

// What load() returns. fixtures/load.json holds the same shape, so that
// `dream app preview` and `dream app test` draw without a daemon.
interface Data {
  panes: Dreamer.Pane[];
}

interface State {
  status: string;
}

app({
  state: { status: "Enter selects the pane" } as State,
  async load(): Promise<Data> {
    const t = await dreamer.tmux.topology();
    return { panes: t.panes };
  },
  view(s: State, data: Data) {
    return ui.screen(
      ui.table({
        key: "panes",
        title: "Panes",
        columns: ["id", "current_command", "width", "height"],
        rows: data.panes,
        onEnter: async (p: Dreamer.Pane) => {
          await dreamer.actions.submit({ action: { kind: { select_pane: { pane: p.id } } } });
          return { status: `selected %${p.id}` };
        },
      }),
      { status: s.status },
    );
  },
});
"#;

const TABLE_LOAD: &str = r#"{
  "panes": [
    { "id": 1, "window": 1, "current_command": "zsh", "width": 120, "height": 40, "title": "shell" },
    { "id": 2, "window": 1, "current_command": "cargo", "width": 80, "height": 40, "title": "build" },
    { "id": 3, "window": 2, "current_command": "vim", "width": 200, "height": 50, "title": "edit" }
  ]
}
"#;

const TABLE_EVENTS: &str = r#"{"kind":"key","key":"Down"}
{"kind":"key","key":"Enter"}
"#;

const ACTION_DONE: &str = r#"{
  "actions.submit": {
    "id": "fixture-1",
    "state": "completed",
    "endpoint": "local",
    "created_unix_ms": 0,
    "updated_unix_ms": 0
  }
}
"#;

const FORM_TS: &str = r#"import { app, ui, dreamer } from "dreamer";

// What load() returns. fixtures/load.json holds the same shape, so that
// `dream app preview` and `dream app test` draw without a daemon.
interface Data {
  windows: Dreamer.Window[];
}

interface State {
  window: number;
  name: string;
  status: string;
}

app({
  state: { window: 0, name: "", status: "Tab moves between the fields" } as State,
  async load(): Promise<Data> {
    const t = await dreamer.tmux.topology();
    return { windows: t.windows };
  },
  view(s: State, data: Data) {
    const rename = async () => {
      const w = data.windows[s.window];
      if (w === undefined) return { status: "no window to rename" };
      if (s.name.trim() === "") return { status: "a name is needed" };
      await dreamer.actions.submit({ action: { kind: { rename_window: { window: w.id, name: s.name } } } });
      return { status: `renamed @${w.id} to ${s.name}`, name: "" };
    };
    return ui.screen(
      ui.column({
        key: "form",
        title: "Rename a Window",
        children: [
          ui.select({
            key: "window",
            label: "Window",
            options: data.windows.map((w) => `@${w.id} ${w.name}`),
            selected: s.window,
            onChange: (_option: string, index: number) => ({ window: index }),
          }),
          ui.input({
            key: "name",
            label: "New name",
            value: s.name,
            placeholder: "a name",
            onChange: (v: string) => ({ name: v }),
            onSubmit: rename,
          }),
          ui.button({ key: "rename", label: "Rename", onPress: rename }),
        ],
      }),
      { status: s.status },
    );
  },
});
"#;

const FORM_LOAD: &str = r#"{
  "windows": [
    { "id": 1, "name": "shell", "index": 0, "panes": [1, 2] },
    { "id": 2, "name": "editor", "index": 1, "panes": [3] }
  ]
}
"#;

const FORM_EVENTS: &str = r#"{"kind":"key","key":"Down"}
{"kind":"key","key":"Tab"}
{"kind":"text","text":"logs"}
{"kind":"key","key":"Enter"}
"#;

const CHAT_TS: &str = r#"import { app, ui, dreamer } from "dreamer";

// What load() returns. fixtures/load.json holds the same shape, so that
// `dream app preview` and `dream app test` draw without a daemon.
interface Data {
  daemon: string;
}

interface Line {
  from: string;
  text: string;
}

interface State {
  lines: Line[];
  draft: string;
}

// The answer to a message. Replace it with the app's own logic: a call
// through `dreamer`, or a message to another app (`dreamer.messages.*`).
function answer(text: string): string {
  return `you said ${text.length} characters`;
}

app({
  state: { lines: [{ from: "app", text: "Type a message; Enter sends it." }], draft: "" } as State,
  async load(): Promise<Data> {
    const v = await dreamer.daemon.version();
    return { daemon: v.daemon_version };
  },
  view(s: State, data: Data) {
    return ui.screen(
      ui.column({
        key: "chat",
        children: [
          ui.log({ key: "transcript", title: "Chat", lines: s.lines.map((l) => `${l.from}: ${l.text}`) }),
          ui.input({
            key: "composer",
            label: "Message",
            value: s.draft,
            placeholder: "type, then Enter",
            onChange: (v: string) => ({ draft: v }),
            onSubmit: (text: string) =>
              text.trim() === ""
                ? null
                : {
                    lines: [...s.lines, { from: "you", text }, { from: "app", text: answer(text) }],
                    draft: "",
                  },
          }),
        ],
      }),
      { status: `dreamerd ${data.daemon}` },
    );
  },
});
"#;

const CHAT_LOAD: &str = r#"{ "daemon": "0.0.0-fixture" }
"#;

const CHAT_EVENTS: &str = r#"{"kind":"text","text":"hello"}
{"kind":"key","key":"Enter"}
"#;

const WINDOW_TS: &str = r#"import { app, ui } from "dreamer";

// A window app: `window.yaml` lays out one tmux window. Some of its panes
// show this app's views (`main` and `pad` below), and one is a real
// terminal, which the app finds by the role the layout gave it.
//
// In a preview or a test there is no window, so there is no terminal:
// `app.panes()` is empty then.
const panes = app.panes();

interface State {
  count: number;
}

app({
  state: { count: 0 } as State,
  // The main view: the count, above the window's `work` terminal.
  view(s: State) {
    return ui.column({
      key: "main",
      children: [
        ui.text({ key: "said", text: `count ${s.count}` }),
        panes.work === undefined
          ? ui.text({ key: "none", text: "(the work terminal shows here in the app's window)" })
          : ui.terminal({ key: "work", pane: panes.work }),
      ],
    });
  },
  // Named views share the state: pressing the button here changes what
  // the main view says, in whichever pane shows it.
  views: {
    pad: (s: State) =>
      ui.column({
        key: "pad",
        children: [
          ui.button({ key: "add", label: "Add one", onPress: (ctx) => ({ count: ctx.state.count + 1 }) }),
          ui.button({ key: "reset", label: `Reset (${s.count})`, onPress: () => ({ count: 0 }) }),
        ],
      }),
  },
});
"#;

const WINDOW_YAML: &str = r#"# The window `dream app launch` opens for this app, in the layout grammar
# of a workspace file. A pane is one of the app's views (`view:`) or a
# terminal, which may have a `role:` the app finds it by.
layout:
  split: horizontal
  panes:
    - view: pad
      size: 30%
    - split: vertical
      panes:
        - view: main
        - role: work
          title: work
          run: ""          # your shell
"#;

const WINDOW_LOAD: &str = "{}
";

const WINDOW_EVENTS: &str = r#"{"kind":"key","key":"Enter"}
"#;

const MONITOR_TS: &str = r#"import { app, ui, dreamer } from "dreamer";

// A monitor: the state in words at the top, the levels against their
// limits, then the trend. It draws its frame before any data, says so
// when it has none, and keeps the last good reading when one fails.
// docs/app-design.md has the rules it follows.

// What load() returns. fixtures/load.json holds the same shape, so that
// `dream app preview` and `dream app test` draw without a daemon.
interface Data {
  latest?: Dreamer.UsageSample;
  samples: Dreamer.UsageSample[];
  error?: string;
}

const GIB = 1024 * 1024 * 1024;
const percent = (ratio: number) => `${Math.round(ratio * 100)}%`;

// The last reading that worked, shown while a later one fails.
let last: Data = { samples: [] };

app({
  state: {},
  refresh: 2000,
  async load(): Promise<Data> {
    try {
      const u = await dreamer.system.usage({ history: 120 });
      last = { latest: u.latest, samples: u.samples };
      return last;
    } catch (e) {
      return { ...last, error: e instanceof Error ? e.message : String(e) };
    }
  },
  view(_s, data: Data) {
    const now = data.latest;
    // One word for the state, with a tone to support it; the rest plain.
    const state: Dreamer.StatusItem[] = data.error
      ? [{ text: "not updating", tone: "warning" }, { text: data.error }]
      : now
        ? [{ text: "live", tone: "success" }, { text: `load ${now.load1.toFixed(2)}` }]
        : [{ text: "reading usage" }];
    if (!now) {
      return ui.screen(
        ui.column({
          key: "main",
          children: [
            ui.status({ key: "state", items: state }),
            ui.text({
              key: "empty",
              text: data.error
                ? "No usage has been read yet. Check that the daemon is running: dream status"
                : "Reading CPU and memory from the daemon…",
            }),
          ],
        }),
        { status: "q quit" },
      );
    }
    const memory = now.memory_total > 0 ? now.memory_used / now.memory_total : 0;
    return ui.screen(
      ui.column({
        key: "main",
        children: [
          ui.status({ key: "state", items: state }),
          ui.gauge({ key: "cpu", ratio: now.cpu, label: `CPU ${percent(now.cpu)} of ${now.cores.length} cores` }),
          ui.gauge({
            key: "memory",
            ratio: memory,
            label: `Memory ${(now.memory_used / GIB).toFixed(1)} of ${(now.memory_total / GIB).toFixed(1)} GiB`,
          }),
          ui.chart({
            key: "trend",
            title: "CPU",
            series: [{ name: "cpu", points: data.samples.map((s) => [s.time_unix_ms, s.cpu * 100]) }],
            x: "time",
            yLabel: "%",
            yMin: 0, // the bounds mean something, so they are fixed
            yMax: 100,
            legend: false,
          }),
        ],
      }),
      { status: "q quit" },
    );
  },
});
"#;

const MONITOR_LOAD: &str = r#"{
  "latest": { "time_unix_ms": 1796000008000, "cpu": 0.37, "cores": [0.5, 0.3, 0.4, 0.28], "memory_used": 19542310912, "memory_total": 25769803776, "load1": 3.21, "load5": 2.4, "load15": 2.1, "uptime_s": 90008 },
  "samples": [
    { "time_unix_ms": 1796000000000, "cpu": 0.22, "cores": [0.2, 0.2, 0.3, 0.18], "memory_used": 19327352832, "memory_total": 25769803776, "load1": 2.9, "load5": 2.4, "load15": 2.1, "uptime_s": 90000 },
    { "time_unix_ms": 1796000002000, "cpu": 0.31, "cores": [0.4, 0.3, 0.3, 0.24], "memory_used": 19327352832, "memory_total": 25769803776, "load1": 3.0, "load5": 2.4, "load15": 2.1, "uptime_s": 90002 },
    { "time_unix_ms": 1796000004000, "cpu": 0.58, "cores": [0.7, 0.6, 0.5, 0.52], "memory_used": 19434831872, "memory_total": 25769803776, "load1": 3.1, "load5": 2.4, "load15": 2.1, "uptime_s": 90004 },
    { "time_unix_ms": 1796000006000, "cpu": 0.44, "cores": [0.5, 0.4, 0.5, 0.36], "memory_used": 19542310912, "memory_total": 25769803776, "load1": 3.2, "load5": 2.4, "load15": 2.1, "uptime_s": 90006 },
    { "time_unix_ms": 1796000008000, "cpu": 0.37, "cores": [0.5, 0.3, 0.4, 0.28], "memory_used": 19542310912, "memory_total": 25769803776, "load1": 3.21, "load5": 2.4, "load15": 2.1, "uptime_s": 90008 }
  ]
}
"#;

const MONITOR_EVENTS: &str = r#"{"kind":"key","key":"Tab"}
"#;

const BROWSE_TS: &str = r#"import { app, ui, dreamer } from "dreamer";

// A browser: a filter, the matches as a list, and the selected one's
// detail beside it. Nothing matching is said in words, with the way
// out. docs/app-design.md has the rules it follows.

// What load() returns. fixtures/load.json holds the same shape, so that
// `dream app preview` and `dream app test` draw without a daemon.
interface Data {
  panes: Dreamer.Pane[];
}

interface State {
  filter: string;
  selected?: number;
  status: string;
}

app({
  state: { filter: "", status: "Type to filter · Tab to the list · Enter selects the pane · q quit" } as State,
  async load(): Promise<Data> {
    const t = await dreamer.tmux.topology();
    return { panes: t.panes };
  },
  view(s: State, data: Data) {
    const wanted = s.filter.trim().toLowerCase();
    const shown = data.panes.filter((p) => `${p.current_command} ${p.title}`.toLowerCase().includes(wanted));
    // The selection stays with its pane across a refresh and a filter.
    const picked = shown.find((p) => p.id === s.selected) ?? shown[0];
    const detail = picked
      ? ui.markdown({
          key: "detail",
          title: `Pane %${picked.id}`,
          text: [
            `- **Command:** ${picked.current_command}`,
            `- **Title:** ${picked.title}`,
            `- **Size:** ${picked.width} by ${picked.height} cells`,
            `- **Window:** @${picked.window}`,
          ].join("\n"),
        })
      : ui.text({
          key: "detail",
          title: "Pane",
          text:
            data.panes.length === 0
              ? "No panes yet. Open a terminal and it appears here."
              : `No pane matches "${s.filter}". Clear the filter to see all ${data.panes.length}.`,
        });
    return ui.screen(
      ui.column({
        key: "main",
        children: [
          ui.input({
            key: "filter",
            label: "Filter",
            value: s.filter,
            placeholder: "command or title",
            onChange: (v: string) => ({ filter: v }),
          }),
          ui.split({
            key: "browse",
            sizes: [40, 60],
            children: [
              ui.list({
                key: "panes",
                title: `Panes (${shown.length})`,
                rows: shown.map((p) => ({ id: p.id, name: `%${p.id} ${p.current_command}` })),
                field: "name",
                rowKey: "id",
                selected: picked?.id,
                onSelect: (row: { id: number }) => ({ selected: row.id }),
                onEnter: async (row: { id: number }) => {
                  await dreamer.actions.submit({ action: { kind: { select_pane: { pane: row.id } } } });
                  return { status: `Selected pane %${row.id}` };
                },
              }),
              detail,
            ],
          }),
        ],
      }),
      { status: s.status },
    );
  },
});
"#;

const BROWSE_EVENTS: &str = r#"{"kind":"text","text":"vim"}
{"kind":"text","text":"x"}
{"kind":"key","key":"Tab"}
"#;

const TEMPLATES: &[Template] = &[
    Template {
        name: "table",
        capabilities: &["tmux.topology", "actions.submit"],
        all_panes: true,
        files: &[
            ("app.ts", TABLE_TS),
            ("fixtures/load.json", TABLE_LOAD),
            ("fixtures/calls.json", ACTION_DONE),
            ("fixtures/events.jsonl", TABLE_EVENTS),
        ],
    },
    Template {
        name: "form",
        capabilities: &["tmux.topology", "actions.submit"],
        all_panes: true,
        files: &[
            ("app.ts", FORM_TS),
            ("fixtures/load.json", FORM_LOAD),
            ("fixtures/calls.json", ACTION_DONE),
            ("fixtures/events.jsonl", FORM_EVENTS),
        ],
    },
    Template {
        name: "monitor",
        capabilities: &["system.usage"],
        all_panes: false,
        files: &[
            ("app.ts", MONITOR_TS),
            ("fixtures/load.json", MONITOR_LOAD),
            ("fixtures/events.jsonl", MONITOR_EVENTS),
        ],
    },
    Template {
        name: "browse",
        capabilities: &["tmux.topology", "actions.submit"],
        all_panes: true,
        files: &[
            ("app.ts", BROWSE_TS),
            ("fixtures/load.json", TABLE_LOAD),
            ("fixtures/calls.json", ACTION_DONE),
            ("fixtures/events.jsonl", BROWSE_EVENTS),
        ],
    },
    Template {
        name: "window",
        capabilities: &["terminal.read"],
        all_panes: false,
        files: &[
            ("app.ts", WINDOW_TS),
            ("window.yaml", WINDOW_YAML),
            ("fixtures/load.json", WINDOW_LOAD),
            ("fixtures/events.jsonl", WINDOW_EVENTS),
        ],
    },
    Template {
        name: "chat",
        capabilities: &["daemon.version"],
        all_panes: false,
        files: &[
            ("app.ts", CHAT_TS),
            ("fixtures/load.json", CHAT_LOAD),
            ("fixtures/events.jsonl", CHAT_EVENTS),
        ],
    },
];

/// The `web-rust` template: a web app whose page's program is a Rust
/// crate compiled to WebAssembly (`dream app build`). `NAME` is the
/// crate's name, `ID` the app's id and `TITLE` its title.
const WEB_RUST: &str = "web-rust";

const WEB_RUST_TOML: &str = r#"# A web app: its view is web/index.html, whose program is the Rust crate
# in wasm/, compiled to WebAssembly. Build it with `dream app build`
# after each change to the crate.
schema_version = 2
id = "ID"
version = "0.1.0"
title = "TITLE"
capabilities = ["tmux.topology"]

[web]
# isolated = true       # shared memory, for threads; see "Pages in Rust" in docs/termapp.md

[build]
builder = "rust-wasm"   # the crate in wasm/, built into web/pkg/
"#;

const WEB_RUST_CARGO: &str = r#"[package]
name = "NAME"
version = "0.1.0"
edition = "2021"
publish = false

[lib]
crate-type = ["cdylib"]

[dependencies]
wasm-bindgen = "0.2"
# What the bridge's module (src/dreamer.rs) needs.
wasm-bindgen-futures = "0.4"
js-sys = "0.3"
serde = { version = "1", features = ["derive"] }
serde_json = "1"

[profile.release]
opt-level = 3
lto = true
codegen-units = 1
panic = "abort"

# A crate of its own, not a member of a workspace above it.
[workspace]
"#;

const WEB_RUST_LIB: &str = r#"//! The page's program. The page's script (web/index.html) makes a
//! `Picture`, asks it for each frame's pixels, and puts them on a canvas.
//! `panes` calls the API through the page's bridge.

// The bridge: the API's records and one async function per method
// (`dream app types` writes it again for a newer Dreamer).
mod dreamer;

use wasm_bindgen::prelude::*;

/// The number of panes, asked of the daemon as the app, under its grant
/// (`capabilities` in app.toml).
#[wasm_bindgen]
pub async fn panes() -> Result<u32, JsValue> {
    let topology = dreamer::tmux::topology(&dreamer::TopologyParams::default()).await?;
    Ok(topology.panes.len() as u32)
}

#[wasm_bindgen]
pub struct Picture {
    width: u32,
    height: u32,
    /// Red, green, blue, alpha for each pixel, row by row.
    pixels: Vec<u8>,
}

#[wasm_bindgen]
impl Picture {
    #[wasm_bindgen(constructor)]
    pub fn new(width: u32, height: u32) -> Picture {
        Picture {
            width,
            height,
            pixels: vec![255; (width * height * 4) as usize],
        }
    }

    /// Draw the frame at `seconds`, and return its pixels.
    pub fn frame(&mut self, seconds: f32) -> Vec<u8> {
        let (w, h) = (self.width as f32, self.height as f32);
        for (i, pixel) in self.pixels.chunks_exact_mut(4).enumerate() {
            let x = (i as u32 % self.width) as f32 / w;
            let y = (i as u32 / self.width) as f32 / h;
            let wave = ((x * 9.0 + seconds).sin() + (y * 7.0 - seconds * 0.7).cos()) * 0.25 + 0.5;
            pixel[0] = (wave * 90.0) as u8;
            pixel[1] = (wave * 160.0) as u8;
            pixel[2] = (80.0 + wave * 175.0) as u8;
        }
        self.pixels.clone()
    }
}
"#;

const WEB_RUST_HTML: &str = r#"<!doctype html>
<html lang="en">
<meta charset="utf-8">
<title>TITLE</title>
<style>
  html, body { margin: 0; height: 100%; background: #101018; overflow: hidden; }
  canvas { display: block; width: 100%; height: 100%; image-rendering: pixelated; }
  #status {
    position: fixed; left: 12px; bottom: 10px; margin: 0;
    font: 12px/1.4 ui-monospace, Menlo, monospace; color: #d8d8e0;
  }
</style>
<canvas id="picture" width="320" height="200"></canvas>
<p id="status">loading</p>
<script type="module">
  import init, { Picture, panes } from "./pkg/NAME.js";

  const canvas = document.getElementById("picture");
  const status = document.getElementById("status");
  const context = canvas.getContext("2d");

  await init();
  const picture = new Picture(canvas.width, canvas.height);

  // The bridge, called from Rust (wasm/src/lib.rs): API methods under the
  // app's grant (capabilities in app.toml).
  panes()
    .then((n) => { status.textContent = `${n} panes`; })
    .catch((e) => { status.textContent = e.message; });

  function frame(now) {
    const pixels = new Uint8ClampedArray(picture.frame(now / 1000));
    context.putImageData(new ImageData(pixels, canvas.width, canvas.height), 0, 0);
    requestAnimationFrame(frame);
  }
  requestAnimationFrame(frame);
</script>
</html>
"#;

const WEB_RUST_IGNORE: &str = "target/\n";

/// Write the `web-rust` template into `dir`. Nothing is built: that
/// needs Rust's wasm target and `wasm-bindgen`, which `dream app build`
/// names when they are missing.
fn new_web_rust(name: &str, dir: &Path) -> Result<(), String> {
    let id = format!("local.{name}");
    let fill = |text: &str| {
        text.replace("NAME", &name.replace('-', "_"))
            .replace("ID", &id)
            .replace("TITLE", &title(name))
    };
    let files = [
        ("app.toml", fill(WEB_RUST_TOML)),
        // The crate keeps the app's name; its library is that with `_`.
        ("wasm/Cargo.toml", WEB_RUST_CARGO.replace("NAME", name)),
        ("wasm/src/lib.rs", WEB_RUST_LIB.to_owned()),
        ("wasm/src/dreamer.rs", api::RUST_PAGE_BINDINGS.to_owned()),
        ("wasm/.gitignore", WEB_RUST_IGNORE.to_owned()),
        ("web/index.html", fill(WEB_RUST_HTML)),
    ];
    let fail = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    for (path, text) in &files {
        let file = dir.join(path);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent).map_err(|e| fail(parent, e))?;
        }
        std::fs::write(&file, text).map_err(|e| fail(&file, e))?;
    }
    let shown = dir.display();
    println!(
        "created {id} from the {WEB_RUST} template in {shown}\n\
         next: edit wasm/src/lib.rs and web/index.html, then\n  \
         dream app build {shown}\n  \
         dream app check {shown}\n  \
         dream app install {shown}"
    );
    Ok(())
}

/// The templates' names, for messages and tests.
pub fn names() -> Vec<&'static str> {
    TEMPLATES.iter().map(|t| t.name).chain([WEB_RUST]).collect()
}

fn manifest(id: &str, title: &str, t: &Template) -> String {
    let caps: Vec<String> = t.capabilities.iter().map(|c| format!("\"{c}\"")).collect();
    let all_panes = if t.all_panes {
        "all_panes = true      # the panes are other panes, not the app's own\n"
    } else {
        ""
    };
    format!(
        "schema_version = 2\n\
         id = \"{id}\"\n\
         version = \"0.1.0\"\n\
         title = \"{title}\"\n\
         capabilities = [{}]\n\
         {all_panes}\n\
         [script]\n\
         source = \"app.ts\"\n",
        caps.join(", ")
    )
}

/// A package name: lowercase letters, digits, and `-`, starting with a
/// letter; the app's id is `local.NAME`.
fn valid(name: &str) -> Result<(), String> {
    let ok = name.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if ok {
        Ok(())
    } else {
        Err(format!(
            "`{name}` is not an app name (lowercase letters, digits, and -, starting with a letter)"
        ))
    }
}

/// `my-app` as `My App`: titles are in title case.
fn title(name: &str) -> String {
    name.split('-')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// `dream app new NAME [--template T] [--dir DIR]`.
pub fn new(args: &[String]) -> Result<(), String> {
    let [name, rest @ ..] = args else {
        return Err(USAGE.into());
    };
    if name.starts_with('-') {
        return Err(USAGE.into());
    }
    let mut template = "table".to_owned();
    let mut dir: Option<PathBuf> = None;
    let mut it = rest.iter();
    while let Some(flag) = it.next() {
        let value = it.next().ok_or_else(|| format!("{flag} needs a value"))?;
        match flag.as_str() {
            "--template" => template = value.clone(),
            "--dir" => dir = Some(PathBuf::from(value)),
            other => return Err(format!("unknown option {other}\n{USAGE}")),
        }
    }
    valid(name)?;
    if template == "web" {
        return Err(
            "there is no plain web template in this version; start from web-rust (a page whose \
             program is Rust), or from table, form, or chat and add a page with ui.web, or \
             write a web app (\"Web pages and web apps\" in docs/termapp.md)"
                .into(),
        );
    }
    let dir = dir.unwrap_or_else(|| PathBuf::from(name));
    let fail = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    if dir.exists()
        && std::fs::read_dir(&dir)
            .map_err(|e| fail(&dir, e))?
            .next()
            .is_some()
    {
        return Err(format!("{} exists and is not empty", dir.display()));
    }
    if template == WEB_RUST {
        return new_web_rust(name, &dir);
    }
    let t = TEMPLATES
        .iter()
        .find(|t| t.name == template)
        .ok_or_else(|| format!("`{template}` is not a template ({})", names().join(", ")))?;
    let id = format!("local.{name}");
    let mut files: Vec<(&str, String)> = vec![("app.toml", manifest(&id, &title(name), t))];
    files.extend(t.files.iter().map(|(p, text)| {
        let text = if p.ends_with(".jsonl") {
            format!("{EVENTS_HEADER}{text}")
        } else {
            (*text).to_owned()
        };
        (*p, text)
    }));
    for (path, text) in &files {
        let file = dir.join(path);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent).map_err(|e| fail(parent, e))?;
        }
        std::fs::write(&file, text).map_err(|e| fail(&file, e))?;
    }
    let shown = dir.display().to_string();
    crate::build::types(std::slice::from_ref(&shown))?;
    // Build it, and record what its test expects now.
    let m = dir.join("app.toml");
    crate::strip::build(&m)?;
    match crate::build::record(&m, None) {
        Ok(n) => println!("recorded {n} expected screens in {shown}/fixtures/expect"),
        Err(e) => eprintln!("the expected screens were not recorded: {e}"),
    }
    println!(
        "created {id} from the {template} template in {shown}\n\
         next: edit app.ts, then\n  \
         dream app check {shown}\n  \
         dream app preview {shown} --text\n  \
         dream app test {shown}\n  \
         dream app install {shown}"
    );
    Ok(())
}
