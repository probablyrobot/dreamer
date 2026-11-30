//! Pinned apps (`app:` pins in `dreamer.yaml`): the daemon runs one
//! instance of the app for each such pin, and every window's pinned pane
//! is a view pane of it (`docs/settings.md`, "Pinned panes").
//!
//! An app is checked as `dream app launch` checks it (installed, a pane
//! app, `dreamer-termapp --check`), once per change of its manifest; its
//! grant is what the manifest declares. One that cannot run creates no
//! panes, and `dream pin list` says why.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::SystemTime;

/// A pinned app that can run.
#[derive(Debug, Clone, PartialEq)]
pub struct Ready {
    pub app_id: String,
    pub manifest: PathBuf,
    /// `dreamer-termapp`: `--instance` runs the app, `--view` a pane.
    pub termapp: PathBuf,
    pub grant: api::Grant,
}

/// The instance a pin runs: one per pin, named after it.
pub fn instance_name(pin: &str) -> String {
    format!("pin.{pin}")
}

/// Whether instance `name` is a pin's.
pub fn is_pin_instance(name: &str) -> bool {
    name.starts_with("pin.")
}

/// `dreamer-termapp` beside `dreamerd`, else on `PATH`.
fn termapp() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|e| Some(e.parent()?.join("dreamer-termapp")))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("dreamer-termapp"))
}

/// One app's check, with its manifest's modification time when made.
type Checked = (Option<SystemTime>, Result<Ready, String>);

/// Each pinned app's last check, by installed name.
#[derive(Debug, Default)]
pub struct PinnedApps {
    checked: Mutex<BTreeMap<String, Checked>>,
}

impl PinnedApps {
    /// Installed app `name`, checked; again only when its manifest
    /// changed.
    pub async fn ready(&self, name: &str) -> Result<Ready, String> {
        // An installed app, or one that ships with Dreamer. A name
        // nothing has is reported by the check below.
        let dir = match workspace_config::builtin::app_folder(name) {
            Some(d) => d,
            None => workspace_config::config_dir()
                .map(|d| d.join("apps").join(name))
                .ok_or("cannot determine the configuration directory")?,
        };
        let manifest = dir.join("app.toml");
        let stamp = std::fs::metadata(&manifest).and_then(|m| m.modified()).ok();
        if let Ok(c) = self.checked.lock()
            && let Some((s, r)) = c.get(name)
            && stamp.is_some()
            && *s == stamp
        {
            return r.clone();
        }
        let r = check(name, &dir, manifest).await;
        if let Err(why) = &r {
            crate::log::warn(format!("pins: app `{name}` cannot be pinned: {why}"));
        }
        if let Ok(mut c) = self.checked.lock() {
            c.insert(name.to_owned(), (stamp, r.clone()));
        }
        r
    }

    /// Why app `name` cannot be pinned, from its last check.
    pub fn problem(&self, name: &str) -> Option<String> {
        self.checked
            .lock()
            .ok()?
            .get(name)
            .and_then(|(_, r)| r.as_ref().err().cloned())
    }
}

async fn check(name: &str, dir: &std::path::Path, manifest: PathBuf) -> Result<Ready, String> {
    if !manifest.is_file() {
        return Err(format!(
            "app `{name}` is not installed (see `dream app list`)"
        ));
    }
    if dir.join(workspace_config::window_app::FILE).is_file() {
        return Err(format!(
            "`{name}` is a window app: it opens a window of its own, so it cannot be pinned"
        ));
    }
    let termapp = termapp();
    let out = tokio::process::Command::new(&termapp)
        .arg("--check")
        .arg(&manifest)
        .arg("--json")
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .map_err(|e| format!("{}: {e}", termapp.display()))?;
    let v: serde_json::Value = serde_json::from_slice(&out.stdout)
        .map_err(|_| format!("`{name}` could not be checked"))?;
    if v["ok"] != serde_json::Value::Bool(true) {
        return Err(v["error"].as_str().unwrap_or("its check failed").to_owned());
    }
    let n = &v["needs"];
    let strings = |v: &serde_json::Value| -> Vec<String> {
        v.as_array()
            .into_iter()
            .flatten()
            .filter_map(serde_json::Value::as_str)
            .map(str::to_owned)
            .collect()
    };
    Ok(Ready {
        app_id: v["id"].as_str().unwrap_or(name).to_owned(),
        manifest,
        termapp,
        grant: api::Grant {
            methods: strings(&n["methods"]),
            all_panes: n["all_panes"] == serde_json::Value::Bool(true),
            panes: n["panes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(serde_json::Value::as_u64)
                .filter_map(|p| u32::try_from(p).ok())
                .collect(),
            ..api::Grant::default()
        },
    })
}
