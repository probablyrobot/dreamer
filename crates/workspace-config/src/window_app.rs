//! A window app's layout (`window.yaml` in its package): the workspace
//! file's layout grammar for one window, where a pane is one of the app's
//! views (`view: NAME`) or a terminal that may be named by its function
//! (`role: NAME`). See `docs/termapp.md`, "Window apps".

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;

use crate::ConfigError;
use crate::plan::{self, PaneRef, WindowPlan};
use crate::schema::{NodeSpec, WindowSpec};

/// The file's name in a package.
pub const FILE: &str = "window.yaml";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct WindowAppFile {
    /// The window's name; the app's id when absent.
    name: Option<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
    layout: Option<NodeSpec>,
    panes: Option<Vec<NodeSpec>>,
    arrange: Option<String>,
    /// Launching again selects the window already open.
    #[serde(default)]
    single: bool,
    /// Pinned panes are added to it, as to any window.
    #[serde(default = "yes")]
    pinned: bool,
}

fn yes() -> bool {
    true
}

/// A window app's window, planned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowApp {
    /// The panes, in creation order; a view pane's start is the shell
    /// until the daemon gives it the view's program.
    pub plan: WindowPlan,
    pub single: bool,
    pub pinned: bool,
}

impl WindowApp {
    /// The views shown, by pane, in the order declared.
    pub fn views(&self) -> impl Iterator<Item = (PaneRef, &str)> {
        self.plan.views.iter().map(|(p, v)| (*p, v.as_str()))
    }

    /// The terminals named by function.
    pub fn roles(&self) -> impl Iterator<Item = (PaneRef, &str)> {
        self.plan.roles.iter().map(|(p, r)| (*p, r.as_str()))
    }
}

/// The line `key: value` is on, for an error about it.
fn line_of(text: &str, key: &str, value: &str) -> Option<usize> {
    text.lines()
        .position(|l| {
            let l = l.trim_start().trim_start_matches("- ").trim();
            l.strip_prefix(key)
                .and_then(|r| r.strip_prefix(':'))
                .is_some_and(|r| r.trim().trim_matches(['"', '\'']) == value)
        })
        .map(|i| i + 1)
}

/// Parse and plan `window.yaml`. `views` are the app's view names (with
/// `main`), when known: a `view:` naming another is an error, with its
/// line. Panes start in `base`.
pub fn parse(
    text: &str,
    origin: Option<&Path>,
    base: &Path,
    views: Option<&[String]>,
) -> Result<WindowApp, Vec<ConfigError>> {
    let at_file = |mut e: ConfigError| {
        e.file = origin.map(Path::to_path_buf);
        e.at = e.at.trim_start_matches('.').to_owned();
        e
    };
    let file: WindowAppFile = serde_norway::from_str(text).map_err(|e| {
        let loc = e.location();
        vec![at_file(ConfigError {
            file: None,
            line: loc.as_ref().map(serde_norway::Location::line),
            column: loc.as_ref().map(serde_norway::Location::column),
            at: String::new(),
            message: e.to_string(),
        })]
    })?;
    let spec = WindowSpec {
        name: file.name,
        root: None,
        env: file.env,
        focus: false,
        layout: file.layout,
        panes: file.panes,
        arrange: file.arrange,
    };
    let mut errors = Vec::new();
    let planned = plan::window_app(&spec, base);
    let w = match planned {
        Ok(w) => w,
        Err(es) => {
            errors = es;
            WindowPlan::default()
        }
    };
    if let Some(known) = views {
        for v in w.views.values() {
            if !known.iter().any(|k| k == v) {
                errors.push(ConfigError {
                    file: None,
                    line: line_of(text, "view", v),
                    column: None,
                    at: String::new(),
                    message: format!("the app has no view `{v}` (it has {})", known.join(", ")),
                });
            }
        }
    }
    if !errors.is_empty() {
        return Err(errors.into_iter().map(at_file).collect());
    }
    Ok(WindowApp {
        plan: w,
        single: file.single,
        pinned: file.pinned,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: &str = "name: tuning\nlayout:\n  split: horizontal\n  panes:\n    - view: runs\n      size: 25%\n    - split: vertical\n      panes:\n        - view: charts\n        - role: train\n          run: \"\"\n";

    fn views() -> Vec<String> {
        vec!["main".into(), "runs".into(), "charts".into()]
    }

    #[test]
    fn views_and_roles_are_found_by_slot() {
        let w = parse(WINDOW, None, Path::new("/tmp"), Some(&views())).expect("valid");
        let views: Vec<&str> = w.views().map(|(_, v)| v).collect();
        assert_eq!(views, ["runs", "charts"]);
        let roles: Vec<&str> = w.roles().map(|(_, r)| r).collect();
        assert_eq!(roles, ["train"]);
        assert!(!w.single && w.pinned);
        assert_eq!(w.plan.name.as_deref(), Some("tuning"));
        // Three panes: two views and the terminal, each at its own slot.
        assert_eq!(w.plan.panes.len(), 3);
        let (view_slots, role_slot): (Vec<PaneRef>, PaneRef) = (
            w.views().map(|(s, _)| s).collect(),
            w.roles().next().map(|(s, _)| s).expect("role"),
        );
        assert!(!view_slots.contains(&role_slot));
    }

    #[test]
    fn a_window_that_cannot_open_is_refused_with_where() {
        let bad = |text: &str| {
            parse(text, None, Path::new("/tmp"), Some(&views()))
                .expect_err(text)
                .iter()
                .map(|e| e.to_string())
                .collect::<Vec<_>>()
                .join("\n")
        };
        let e = parse(
            "panes:\n  - view: runs\n  - view: nope\n",
            None,
            Path::new("/"),
            Some(&views()),
        )
        .expect_err("missing view");
        assert_eq!(e[0].line, Some(3));
        assert!(e[0].message.contains("no view `nope`"), "{}", e[0].message);
        let e = parse(
            "panes:\n  - view: runs\n  - roll: x\n",
            None,
            Path::new("/"),
            None,
        )
        .expect_err("unknown key");
        assert_eq!(e[0].line, Some(3));
        assert!(
            bad("panes:\n  - view: runs\n  - role: a\n  - role: a\n")
                .contains("two terminals have the role `a`")
        );
        assert!(bad("panes:\n  - role: a\n").contains("at least one of its views"));
        assert!(
            bad("panes:\n  - {view: runs, run: top}\n  - role: a\n").contains("no terminal fields")
        );
        assert!(bad("panes:\n  - view: 'two words'\n  - role: a\n").contains("not a view name"));
    }

    #[test]
    fn a_workspace_file_takes_no_views_or_roles() {
        let ws = crate::parse(
            "version: 1\nwindows:\n  - panes:\n      - view: x\n      - run: top\n",
            None,
        )
        .expect("parses");
        let e =
            crate::plan::build(&ws, "w", Path::new("/tmp")).expect_err("views are for window apps");
        assert!(e.iter().any(|e| e.message.contains("window app")), "{e:?}");
    }
}
