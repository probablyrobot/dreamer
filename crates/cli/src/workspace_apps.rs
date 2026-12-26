//! `app:` in a workspace file: a pane that runs an installed pane app,
//! and a window that is an installed window app's. They are checked
//! before anything is created (installed, with the grant each needs) and
//! launched once the session exists, with exactly that grant.

use std::path::Path;

use tmux_backend::workspace::AppliedWorkspace;
use workspace_config::{PaneRef, Plan};

/// A pane app: window index, pane slot, installed name, and its launch.
struct PaneApp {
    window: usize,
    slot: PaneRef,
    name: String,
    launch: api::LaunchApp,
}

/// A window app: window index, installed name, and how it opens.
struct WindowApp {
    window: usize,
    name: String,
    open: api::OpenWindowApp,
}

/// A web pane: window index, pane slot, and the page's address.
struct WebPane {
    window: usize,
    slot: PaneRef,
    url: String,
}

/// The apps a workspace runs, found and checked, and the pages it shows.
#[derive(Default)]
pub struct Apps {
    panes: Vec<PaneApp>,
    windows: Vec<WindowApp>,
    webs: Vec<WebPane>,
    /// The apps that cannot be opened, each with the file and the line.
    pub problems: Vec<String>,
}

/// What a grant lets an app do, in one line.
fn grant_line(g: Option<&api::Grant>) -> String {
    let Some(g) = g else {
        return "nothing".to_owned();
    };
    let mut parts: Vec<String> = Vec::new();
    if !g.methods.is_empty() {
        parts.push(g.methods.join(", "));
    }
    if g.all_panes {
        parts.push("on every pane".to_owned());
    } else if !g.panes.is_empty() {
        let panes: Vec<String> = g.panes.iter().map(|p| format!("%{p}")).collect();
        parts.push(format!("on {}", panes.join(" ")));
    }
    if parts.is_empty() {
        "its own pane only".to_owned()
    } else {
        parts.join("; ")
    }
}

/// Find the apps `plan` (read from `file`) names: each must be installed,
/// a pane's as a pane app and a window's as a window app. One that cannot
/// be opened is a line of [`Apps::problems`], naming the file and the
/// line, and stops `up` before anything is created.
pub fn survey(plan: &Plan, file: &Path) -> Result<Apps, String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let at = |name: &str| match workspace_config::window_app::line_of(&text, "app", name) {
        Some(line) => format!("{}:{line}", file.display()),
        None => file.display().to_string(),
    };
    let apps_dir = crate::build::apps()?;
    let mut apps = Apps::default();
    let mut errors = Vec::new();
    let cwd = Some(plan.root.display().to_string());
    for (i, w) in plan.windows.iter().enumerate() {
        for (slot, url) in &w.webs {
            apps.webs.push(WebPane {
                window: i,
                slot: *slot,
                url: url.clone(),
            });
        }
        if let Some(name) = &w.app {
            let dir = apps_dir.join(name);
            if !dir.join("app.toml").is_file() {
                errors.push(format!(
                    "{}: app `{name}` is not installed (see `dream app list`)",
                    at(name)
                ));
            } else if !dir.join(workspace_config::window_app::FILE).is_file() {
                errors.push(format!(
                    "{}: `{name}` is a pane app; put it on a pane (`app:` under `panes`)",
                    at(name)
                ));
            } else {
                match crate::build::window_request(name, cwd.clone(), None) {
                    Ok(mut open) => {
                        open.name = w.name.clone();
                        apps.windows.push(WindowApp {
                            window: i,
                            name: name.clone(),
                            open,
                        });
                    }
                    Err(e) => errors.push(format!("{}: {name}: {e}", at(name))),
                }
            }
        }
        for (slot, name) in &w.apps {
            // An installed app, or one that ships with Dreamer.
            let dir =
                workspace_config::builtin::app_folder(name).unwrap_or_else(|| apps_dir.join(name));
            if !dir.join("app.toml").is_file() {
                errors.push(format!(
                    "{}: app `{name}` is not installed (see `dream app list`)",
                    at(name)
                ));
            } else if dir.join(workspace_config::window_app::FILE).is_file() {
                errors.push(format!(
                    "{}: `{name}` is a window app; give it a window (`app:` on the window)",
                    at(name)
                ));
            } else {
                match crate::build::launch_request(name) {
                    Ok(mut launch) => {
                        launch.cwd = cwd.clone();
                        apps.panes.push(PaneApp {
                            window: i,
                            slot: *slot,
                            name: name.clone(),
                            launch,
                        });
                    }
                    Err(e) => errors.push(format!("{}: {name}: {e}", at(name))),
                }
            }
        }
    }
    apps.problems = errors;
    Ok(apps)
}

impl Apps {
    pub fn is_empty(&self) -> bool {
        self.panes.is_empty() && self.windows.is_empty() && self.webs.is_empty()
    }

    /// What `dream workspace check` says for window `i` when it is a
    /// window app's.
    pub fn window_line(&self, i: usize) -> Option<String> {
        self.windows.iter().find(|w| w.window == i).map(|w| {
            format!(
                "window app {} ({}); grant: {} on the window's terminals",
                w.name,
                w.open.app_id,
                grant_line(w.open.grant.as_ref())
            )
        })
    }

    /// What `dream workspace check` says for pane `slot` of window `i`
    /// when it runs a pane app.
    pub fn pane_line(&self, i: usize, slot: PaneRef) -> Option<String> {
        if let Some(w) = self.webs.iter().find(|w| w.window == i && w.slot == slot) {
            return Some(format!("web page {}", w.url));
        }
        self.panes
            .iter()
            .find(|p| p.window == i && p.slot == slot)
            .map(|p| {
                format!(
                    "app {} ({}); grant: {}",
                    p.name,
                    p.launch.app_id,
                    grant_line(p.launch.grant.as_ref())
                )
            })
    }

    /// Launch the apps in the workspace `plan` made as `done`: each pane
    /// app in its pane, each window app's window in its window's place.
    pub async fn launch(
        &self,
        c: &client::Client,
        plan: &Plan,
        done: &AppliedWorkspace,
    ) -> Result<(), String> {
        for p in &self.panes {
            let w = &plan.windows[p.window];
            let Some(pane) = w
                .declared
                .iter()
                .position(|r| *r == p.slot)
                .and_then(|k| done.windows.get(p.window)?.1.get(k))
            else {
                return Err(format!("the pane for {} was not created", p.name));
            };
            let r = api::LaunchApp {
                session: done.session.0,
                into: Some(pane.0),
                ..p.launch.clone()
            };
            c.call(api::Request::AppsLaunch(r))
                .await
                .map_err(|e| format!("{}: {}", p.name, crate::daemon::explain(e)))?;
            println!("launched {} in pane %{}", p.name, pane.0);
        }
        for web in &self.webs {
            let w = &plan.windows[web.window];
            let Some(pane) = w
                .declared
                .iter()
                .position(|r| *r == web.slot)
                .and_then(|k| done.windows.get(web.window)?.1.get(k))
            else {
                return Err(format!("the pane for {} was not created", web.url));
            };
            let r = api::WebOpen {
                url: web.url.clone(),
                into: Some(pane.0),
                // The page shows once a desktop can draw it; `up` does
                // not wait for one.
                wait_ms: Some(0),
                ..api::WebOpen::default()
            };
            c.call(api::Request::WebOpen(r))
                .await
                .map_err(|e| format!("{}: {}", web.url, crate::daemon::explain(e)))?;
            println!("opened {} in pane %{}", web.url, pane.0);
        }
        for w in &self.windows {
            let Some((placeholder, _)) = done.windows.get(w.window) else {
                return Err(format!("the window for {} was not created", w.name));
            };
            let r = api::OpenWindowApp {
                session: Some(done.session.0),
                replace: Some(placeholder.0),
                // Each window a workspace declares is its own, whatever
                // else shows the app.
                another: true,
                ..w.open.clone()
            };
            let api::Response::AppsOpenWindow(opened) = c
                .call(api::Request::AppsOpenWindow(r))
                .await
                .map_err(|e| format!("{}: {}", w.name, crate::daemon::explain(e)))?
            else {
                return Err("unexpected reply".into());
            };
            println!(
                "opened {} in window @{} as instance {}",
                w.name, opened.window, opened.instance
            );
        }
        Ok(())
    }
}
