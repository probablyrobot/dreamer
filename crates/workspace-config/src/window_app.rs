//! A window app's layout (`window.yaml` in its package): the workspace
//! file's layout grammar for one window, where a pane is one of the app's
//! views (`view: NAME`) or a terminal that may be named by its function
//! (`role: NAME`). See `docs/termapp.md`, "Window apps".

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::ConfigError;
use crate::plan::{self, PaneRef, WindowPlan};
use crate::schema::{NodeSpec, WindowSpec};

/// The file's name in a package.
pub const FILE: &str = "window.yaml";

/// The folder, in the configuration directory, of the layouts the user
/// changed: `windows/<app id>.yaml` overrides that app's `window.yaml`.
pub const DIR: &str = "windows";

/// Where the user's layout for app `app_id` is, in configuration
/// directory `config`.
pub fn user_path(config: &Path, app_id: &str) -> PathBuf {
    config.join(DIR).join(format!("{app_id}.yaml"))
}

/// The layout a window app opens with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InForce {
    /// The layout's text, as the daemon is sent it.
    pub text: String,
    /// The file it comes from.
    pub file: PathBuf,
    /// It is the user's (`windows/<app id>.yaml`), not the package's.
    pub user: bool,
    /// The user's file, when there is one that does not validate: why,
    /// with its file and line. The package's layout is in force then.
    pub refused: Option<String>,
}

/// The layout in force for app `app_id`, whose package's `window.yaml` is
/// `package`: the user's file in configuration directory `config` when
/// there is one and it validates, the package's otherwise. `views` are
/// the app's views when known, as for [`parse`].
pub fn in_force(
    config: Option<&Path>,
    app_id: &str,
    package: &Path,
    views: Option<&[String]>,
) -> Result<InForce, String> {
    let mut refused = None;
    if let Some(user) = config.map(|c| user_path(c, app_id)) {
        match std::fs::read_to_string(&user) {
            Ok(text) => match parse(&text, Some(&user), Path::new("/"), views) {
                Ok(_) => {
                    return Ok(InForce {
                        text,
                        file: user,
                        user: true,
                        refused: None,
                    });
                }
                Err(errors) => {
                    refused = Some(
                        errors
                            .iter()
                            .map(ToString::to_string)
                            .collect::<Vec<_>>()
                            .join("\n"),
                    );
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => refused = Some(format!("{}: {e}", user.display())),
        }
    }
    let text =
        std::fs::read_to_string(package).map_err(|e| format!("{}: {e}", package.display()))?;
    Ok(InForce {
        text,
        file: package.to_path_buf(),
        user: false,
        refused,
    })
}

/// Check every layout in `<config>/windows/`: each file with why it does
/// not validate (with its line), or `None`. Views are not known here;
/// `dream app check` and the launch check those.
pub fn check_user_layouts(config: &Path) -> Vec<(PathBuf, Option<String>)> {
    let Ok(entries) = std::fs::read_dir(config.join(DIR)) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "yaml"))
        .collect();
    files.sort();
    files
        .into_iter()
        .map(|f| {
            let problem = match std::fs::read_to_string(&f) {
                Ok(text) => parse(&text, Some(&f), Path::new("/"), None)
                    .err()
                    .map(|errors| {
                        errors
                            .iter()
                            .map(|e| {
                                // The file is already named on the line above.
                                let mut e = e.clone();
                                e.file = None;
                                match e.line {
                                    Some(l) => format!("line {l}: {e}"),
                                    None => e.to_string(),
                                }
                            })
                            .collect::<Vec<_>>()
                            .join("\n  ")
                    }),
                Err(e) => Some(e.to_string()),
            };
            (f, problem)
        })
        .collect()
}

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
pub fn line_of(text: &str, key: &str, value: &str) -> Option<usize> {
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
        app: None,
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
    fn the_users_layout_wins_when_it_validates() {
        let dir = std::env::temp_dir().join(format!("wc-window-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(DIR)).expect("dir");
        let package = dir.join("window.yaml");
        std::fs::write(&package, WINDOW).expect("package");
        let theirs = in_force(Some(&dir), "a.b", &package, Some(&views())).expect("in force");
        assert!(!theirs.user && theirs.refused.is_none());
        let mine = "panes:\n  - role: train\n  - view: runs\n";
        std::fs::write(user_path(&dir, "a.b"), mine).expect("mine");
        let used = in_force(Some(&dir), "a.b", &package, Some(&views())).expect("in force");
        assert!(used.user && used.text == mine);
        std::fs::write(
            user_path(&dir, "a.b"),
            "panes:\n  - role: train\n  - viw: runs\n",
        )
        .expect("bad");
        let used = in_force(Some(&dir), "a.b", &package, Some(&views())).expect("in force");
        assert!(!used.user && used.text == WINDOW);
        let why = used.refused.expect("refused");
        assert!(why.contains("a.b.yaml:3"), "{why}");
        let checked = check_user_layouts(&dir);
        assert_eq!(checked.len(), 1);
        assert!(
            checked[0]
                .1
                .as_deref()
                .is_some_and(|p| p.starts_with("line 3")),
            "{checked:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn app_panes_and_app_windows_are_checked_where_they_are() {
        let plan = |text: &str| {
            let ws = crate::parse(text, None).expect("parses");
            crate::plan::build(&ws, "w", Path::new("/tmp"))
        };
        let ok = plan("version: 1\nwindows:\n  - panes:\n      - run: top\n      - app: pad\n  - app: tune\n    name: t\n")
            .expect("valid");
        assert_eq!(ok.windows[0].apps.values().collect::<Vec<_>>(), ["pad"]);
        assert_eq!(ok.windows[1].app.as_deref(), Some("tune"));
        let why = |text: &str| {
            plan(text)
                .expect_err(text)
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n")
        };
        assert!(
            why("version: 1\nwindows:\n  - panes:\n      - {app: pad, run: top}\n")
                .contains("no `exec`, `shell`, `run`")
        );
        assert!(
            why("version: 1\nwindows:\n  - app: tune\n    panes:\n      - run: top\n")
                .contains("only `name` and `focus`")
        );
        assert!(
            why("version: 1\nwindows:\n  - panes:\n      - app: .hidden\n")
                .contains("not an app name")
        );
        let e = parse(
            "panes:\n  - view: runs\n  - app: pad\n",
            None,
            Path::new("/"),
            None,
        )
        .expect_err("app in window.yaml");
        assert!(
            e.iter().any(|e| e.message.contains("for a workspace file")),
            "{e:?}"
        );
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
