//! Pinned panes (`pinned:` in `dreamer.yaml`): panes the daemon adds at a
//! side of every new tmux window (`docs/settings.md`, "Pinned panes").

use serde::Deserialize;

/// The share of the window a pin takes when it names no size.
pub const DEFAULT_PIN_PERCENT: u32 = 25;

/// A pinned pane, as configured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pin {
    /// Unique among the pins: letters, digits, `-` and `_`. Given, or made
    /// from what the pin runs.
    pub name: String,
    pub what: PinWhat,
    pub side: PinSide,
    pub size: PinSize,
    /// Window names left out.
    pub except: Vec<String>,
    /// Also add it to windows that were open when the pin came into force.
    pub existing: bool,
}

/// What a pinned pane shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinWhat {
    /// This program as the pane's process (`exec:`), no shell involved.
    Exec(Vec<String>),
    /// This command with `/bin/sh -c` (`shell:`).
    Shell(String),
    /// The user's shell, with this command typed into it (`run:`).
    Run(String),
    /// A web pane showing this page (`web:`).
    Web(String),
    /// A view pane of installed app `app` (`app:`), showing its view
    /// `view` (`main` unless `view:` says). The daemon runs one instance
    /// of the app for the pin.
    App { app: String, view: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PinSide {
    Left,
    Right,
    Top,
    Bottom,
}

impl PinSide {
    /// Left and right pins span the window's height; their size is in
    /// columns.
    pub fn vertical(self) -> bool {
        matches!(self, PinSide::Left | PinSide::Right)
    }
}

/// How much of the window a pin takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinSize {
    /// A share of the window's width (left, right) or height (top,
    /// bottom), which scales with the window.
    Percent(u32),
    /// Columns or rows, kept when the window is resized.
    Cells(u32),
}

impl PinSize {
    /// Columns or rows out of a window of `total`.
    pub fn cells(self, total: u32) -> u32 {
        match self {
            PinSize::Percent(p) => (total * p / 100).max(1),
            PinSize::Cells(c) => c,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PinFile {
    name: Option<String>,
    exec: Option<Vec<String>>,
    shell: Option<String>,
    run: Option<String>,
    web: Option<String>,
    app: Option<String>,
    view: Option<String>,
    side: Option<PinSide>,
    size: Option<serde_norway::Value>,
    windows: Option<WindowsFile>,
    #[serde(default)]
    existing: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct WindowsFile {
    #[serde(default)]
    except: Vec<String>,
}

fn valid_name(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 40
        && n.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// A name made from what the pin runs: the program's file name, or the
/// page's host, with anything else turned into `-`.
fn derived_name(what: &PinWhat) -> String {
    let base = match what {
        PinWhat::Exec(argv) => argv.first().map(String::as_str).unwrap_or("pin"),
        PinWhat::Shell(c) | PinWhat::Run(c) => c.split_whitespace().next().unwrap_or("pin"),
        PinWhat::Web(url) => url
            .split("://")
            .nth(1)
            .and_then(|r| r.split(['/', ':', '?', '#']).next())
            .unwrap_or("web"),
        PinWhat::App { app, .. } => app.as_str(),
    };
    let base = base.rsplit('/').next().unwrap_or(base);
    let name: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .take(40)
        .collect();
    let name = name.trim_matches('-').to_owned();
    if name.is_empty() { "pin".into() } else { name }
}

fn parse_size(v: &serde_norway::Value, side: PinSide) -> Result<PinSize, String> {
    let (text, percent) = match v {
        serde_norway::Value::String(t) => {
            let t = t.trim();
            match t.strip_suffix('%') {
                Some(n) => (n.trim().to_owned(), true),
                None => (t.to_owned(), false),
            }
        }
        serde_norway::Value::Number(n) => (n.to_string(), false),
        _ => (String::new(), false),
    };
    let unit = if side.vertical() { "columns" } else { "rows" };
    match text.parse::<u32>() {
        Ok(n) if percent && (5..=80).contains(&n) => Ok(PinSize::Percent(n)),
        Ok(n) if !percent && (1..=500).contains(&n) => Ok(PinSize::Cells(n)),
        _ => Err(format!(
            "{v:?} is not a percent from 5% to 80% or a number of {unit} from 1 to 500",
            v = text
        )),
    }
}

/// `pinned:`: a list of pins. Errors carry the key they are about.
pub fn parse(v: &serde_norway::Value) -> Result<Vec<Pin>, (String, String)> {
    let files: Vec<PinFile> =
        serde_norway::from_value(v.clone()).map_err(|e| ("pinned".to_owned(), e.to_string()))?;
    let mut pins: Vec<Pin> = Vec::with_capacity(files.len());
    for (i, f) in files.into_iter().enumerate() {
        let at = |key: &str| format!("pinned[{i}].{key}");
        let mut whats = Vec::new();
        if let Some(argv) = f.exec {
            if argv.first().is_none_or(|p| p.trim().is_empty()) {
                return Err((at("exec"), "must name a program".into()));
            }
            whats.push(PinWhat::Exec(argv));
        }
        if let Some(c) = f.shell {
            if c.trim().is_empty() {
                return Err((at("shell"), "must not be empty".into()));
            }
            whats.push(PinWhat::Shell(c));
        }
        if let Some(c) = f.run {
            if c.contains(['\n', '\r']) {
                return Err((at("run"), "must be one line".into()));
            }
            whats.push(PinWhat::Run(c));
        }
        if let Some(url) = f.web {
            if !crate::browser::web_url_allowed(&url) {
                return Err((
                    at("web"),
                    format!("`{url}` is not a URL a web pane may show"),
                ));
            }
            whats.push(PinWhat::Web(url));
        }
        match (f.app, f.view) {
            (Some(app), view) => {
                let ok = |n: &str| {
                    !n.is_empty()
                        && !n.starts_with('.')
                        && n.chars()
                            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
                };
                if !ok(&app) {
                    return Err((at("app"), format!("`{app}` is not an installed app's name")));
                }
                let view = view.unwrap_or_else(|| "main".to_owned());
                if !valid_name(&view) {
                    return Err((at("view"), format!("`{view}` is not a view name")));
                }
                whats.push(PinWhat::App { app, view });
            }
            (None, Some(_)) => {
                return Err((at("view"), "`view` goes with `app`".into()));
            }
            (None, None) => {}
        }
        let what = match whats.len() {
            1 => whats.remove(0),
            0 => {
                return Err((
                    format!("pinned[{i}]"),
                    "give one of `exec`, `shell`, `run`, `web`, or `app`".into(),
                ));
            }
            _ => {
                return Err((
                    format!("pinned[{i}]"),
                    "give only one of `exec`, `shell`, `run`, `web`, and `app`".into(),
                ));
            }
        };
        let side = f.side.unwrap_or(PinSide::Right);
        let size = match &f.size {
            Some(v) => parse_size(v, side).map_err(|m| (at("size"), m))?,
            None => PinSize::Percent(DEFAULT_PIN_PERCENT),
        };
        let name = match f.name {
            Some(n) if valid_name(&n) => n,
            Some(n) => {
                return Err((
                    at("name"),
                    format!("`{n}` is not letters, digits, `-` and `_`, at most 40"),
                ));
            }
            None => {
                // Made unique by a number when two pins run the same.
                let base = derived_name(&what);
                let mut name = base.clone();
                let mut n = 2;
                while pins.iter().any(|p| p.name == name) {
                    name = format!("{base}-{n}");
                    n += 1;
                }
                name
            }
        };
        if pins.iter().any(|p| p.name == name) {
            return Err((at("name"), format!("another pin is named `{name}`")));
        }
        pins.push(Pin {
            name,
            what,
            side,
            size,
            except: f.windows.map(|w| w.except).unwrap_or_default(),
            existing: f.existing,
        });
    }
    Ok(pins)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pins(yaml: &str) -> Result<Vec<Pin>, (String, String)> {
        parse(&serde_norway::from_str(yaml).expect("yaml"))
    }

    #[test]
    fn an_app_pin_shows_its_main_view_unless_it_names_one() {
        let p = pins("- app: notes\n- app: notes\n  view: list\n").expect("valid");
        assert_eq!(
            p[0].what,
            PinWhat::App {
                app: "notes".into(),
                view: "main".into()
            }
        );
        assert_eq!(p[0].name, "notes");
        assert_eq!(p[1].name, "notes-2");
        assert!(matches!(&p[1].what, PinWhat::App { view, .. } if view == "list"));
        assert_eq!(
            pins("- run: top\n  view: x\n").expect_err("view alone").0,
            "pinned[0].view"
        );
        assert_eq!(
            pins("- app: .x\n").expect_err("bad name").0,
            "pinned[0].app"
        );
        assert!(
            pins("- app: a\n  run: top\n")
                .expect_err("two")
                .1
                .contains("only one")
        );
    }

    #[test]
    fn a_pin_takes_a_quarter_at_the_right_unless_configured() {
        let p = pins("- run: btop\n").expect("valid");
        assert_eq!(
            p,
            vec![Pin {
                name: "btop".into(),
                what: PinWhat::Run("btop".into()),
                side: PinSide::Right,
                size: PinSize::Percent(25),
                except: vec![],
                existing: false,
            }]
        );
        let p = pins(
            "- {exec: [/usr/bin/top, -s, '2'], side: bottom, size: 8, windows: {except: [scratch]}, existing: true}\n- {web: 'http://localhost:6006/x', side: left, size: 30%, name: board}\n",
        )
        .expect("valid");
        assert_eq!(p[0].name, "top");
        assert_eq!((p[0].side, p[0].size), (PinSide::Bottom, PinSize::Cells(8)));
        assert_eq!(p[0].except, vec!["scratch".to_owned()]);
        assert!(p[0].existing);
        assert_eq!(p[1].what, PinWhat::Web("http://localhost:6006/x".into()));
        assert_eq!(
            (p[1].name.as_str(), p[1].size),
            ("board", PinSize::Percent(30))
        );
    }

    #[test]
    fn names_are_made_unique_and_a_given_name_must_be_unique() {
        let p = pins("- run: btop\n- run: btop -p 1\n").expect("valid");
        assert_eq!((p[0].name.as_str(), p[1].name.as_str()), ("btop", "btop-2"));
        let p = pins("- web: https://grafana.example:3000/d/1\n").expect("valid");
        assert_eq!(p[0].name, "grafana-example");
        let (at, _) = pins("- {run: a, name: x}\n- {run: b, name: x}\n").expect_err("dup");
        assert_eq!(at, "pinned[1].name");
    }

    #[test]
    fn a_pin_that_cannot_mean_one_thing_is_refused_with_its_key() {
        for (yaml, at) in [
            ("- {side: left}", "pinned[0]"),
            ("- {run: a, shell: b}", "pinned[0]"),
            ("- {run: a, size: 90%}", "pinned[0].size"),
            ("- {run: a, size: 0}", "pinned[0].size"),
            ("- {run: a, size: half}", "pinned[0].size"),
            ("- {run: a, side: middle}", "pinned"),
            ("- {run: a, width: 3}", "pinned"),
            ("- {run: a, name: 'two words'}", "pinned[0].name"),
            ("- {exec: []}", "pinned[0].exec"),
            ("- {web: 'javascript:alert(1)'}", "pinned[0].web"),
            ("- {run: \"a\\nb\"}", "pinned[0].run"),
        ] {
            let (got, _) = pins(yaml).expect_err(yaml);
            assert_eq!(got, at, "{yaml}");
        }
    }

    #[test]
    fn a_share_scales_with_the_window_and_cells_do_not() {
        assert_eq!(PinSize::Percent(25).cells(200), 50);
        assert_eq!(PinSize::Percent(25).cells(120), 30);
        assert_eq!(PinSize::Cells(34).cells(120), 34);
    }
}
