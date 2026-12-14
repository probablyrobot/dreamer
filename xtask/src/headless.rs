//! `cargo xtask headless [--cargo-args|--check]`: the packages that make up
//! the headless build (server, CLI, pane-app runtime, and their libraries).
//!
//! These must build without GPUI, a display server, a GPU API, or font
//! libraries. The list is the single source for CI, the gate, and the
//! boundary check; `--check` fails if any of them can pull in a GUI crate on
//! any target platform, or if a workspace crate is in neither list.

use std::collections::BTreeSet;
use std::process::Command;

use crate::util::repo_root;

/// Packages built and tested for every headless target, including ARM64
/// Linux. Add each new UI-free crate here.
pub const PACKAGES: &[&str] = &[
    "dreamer-api",
    "dreamer-app-model",
    "dreamer-app-protocol",
    "app-script",
    "bench",
    "dreamer-client",
    "dreamer-server",
    "dreamer-cli",
    "dreamer-sdk",
    "dreamer-termapp",
    "dreamer-domain",
    "dreamer-environment",
    "dreamer-app-package",
    "dreamer-app-registry",
    "dreamer-matcher",
    "dreamer-memory",
    "dreamer-procreg",
    "dreamer-providers",
    "dreamer-mirror",
    "dreamer-perf",
    "dreamer-platform",
    "replica",
    "dreamer-ghostty-sys",
    "dreamer-script-runtime",
    "dreamer-terminal-core",
    "dreamer-terminal-ghostty",
    "dreamer-tmux-backend",
    "dreamer-tmux-protocol",
    "dreamer-view-tree",
    "dreamer-web-component",
    "dreamer-wire",
    "dreamer-workspace-config",
    "dreamer-workspace-host",
];

/// Headless packages whose integration tests drive a real tmux. Where no
/// tmux baseline binary exists for the target (the emulated ARM64 job),
/// only their unit tests run.
pub const NEEDS_TMUX: &[&str] = &[
    "dreamer-cli",
    "dreamer-termapp",
    "dreamer-sdk",
    "dreamer-server",
    "dreamer-mirror",
    "dreamer-tmux-backend",
    "dreamer-workspace-host",
];

/// Workspace packages that are allowed to depend on GUI crates, or are
/// build tooling outside the shipped graph.
const NOT_HEADLESS: &[&str] = &[
    "api-gen",
    "cef-sys",
    "dreamer-app",
    "ghostty-bindgen",
    "terminal-render",
    "web-engine",
    "xtask",
];

/// Crate name prefixes that must never appear in a headless dependency
/// graph: the UI framework, windowing, GPU, and font stacks, and the web
/// engine (Chromium through CEF, and the crates that wrap it).
const FORBIDDEN: &[&str] = &[
    "cef",
    "web-engine",
    "gpui",
    "wgpu",
    "naga",
    "blade-",
    "metal",
    "ash",
    "glow",
    "khronos-egl",
    "font-kit",
    "cosmic-text",
    "freetype",
    "fontconfig",
    "yeslogic-fontconfig",
    "core-text",
    "core-graphics",
    "objc",
    "cocoa",
    "wayland-",
    "x11",
    "xcb",
    "xkbcommon",
    "xkeysym",
    "winit",
    "calloop-wayland",
];

pub fn run(args: &[String]) -> Result<(), String> {
    match args {
        [] => {
            for p in PACKAGES {
                println!("{p}");
            }
            Ok(())
        }
        [flag] if flag == "--cargo-args" => {
            let parts: Vec<String> = PACKAGES.iter().map(|p| format!("-p {p}")).collect();
            println!("{}", parts.join(" "));
            Ok(())
        }
        [flag] if flag == "--cargo-args-without-tmux" => {
            let parts: Vec<String> = PACKAGES
                .iter()
                .filter(|p| !NEEDS_TMUX.contains(p))
                .map(|p| format!("-p {p}"))
                .collect();
            println!("{}", parts.join(" "));
            Ok(())
        }
        [flag] if flag == "--needs-tmux" => {
            let parts: Vec<String> = NEEDS_TMUX.iter().map(|p| format!("-p {p}")).collect();
            println!("{}", parts.join(" "));
            Ok(())
        }
        [flag] if flag == "--check" => check(),
        _ => Err(
            "usage: cargo xtask headless [--cargo-args|--cargo-args-without-tmux|--needs-tmux|--check]"
                .into(),
        ),
    }
}

fn check() -> Result<(), String> {
    let mut problems = Vec::new();

    // Every workspace package must be classified.
    for name in workspace_packages()? {
        if !PACKAGES.contains(&name.as_str()) && !NOT_HEADLESS.contains(&name.as_str()) {
            problems.push(format!(
                "workspace package `{name}` is not classified; add it to PACKAGES or NOT_HEADLESS in xtask/src/headless.rs"
            ));
        }
    }

    for package in PACKAGES {
        for dep in dependency_names(package)? {
            if is_forbidden(&dep) {
                problems.push(format!("`{package}` depends on `{dep}`"));
            }
        }
    }

    problems.extend(unpublished_dependencies()?);

    if problems.is_empty() {
        println!(
            "headless: ok ({} packages, no GUI, windowing, GPU, or font crates on any target)",
            PACKAGES.len()
        );
        Ok(())
    } else {
        for p in &problems {
            eprintln!("headless: {p}");
        }
        Err(format!("{} headless boundary violation(s)", problems.len()))
    }
}

fn is_forbidden(name: &str) -> bool {
    FORBIDDEN
        .iter()
        .any(|f| name == f.trim_end_matches('-') || name.starts_with(f))
}

fn cargo() -> Command {
    let mut cmd = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    cmd.current_dir(repo_root());
    cmd
}

/// Normal and build dependencies of `package` for every target platform.
fn dependency_names(package: &str) -> Result<BTreeSet<String>, String> {
    let out = cargo()
        .args([
            "tree",
            "--locked",
            "--package",
            package,
            "--edges",
            "normal,build",
            "--target",
            "all",
            "--prefix",
            "none",
            "--format",
            "{p}",
        ])
        .output()
        .map_err(|e| format!("could not run cargo tree: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "cargo tree -p {package} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .map(str::to_owned)
        .collect())
}

/// A crate published to crates.io can only depend on published crates, by
/// version: `cargo publish` refuses anything else, and that is found out
/// after the release is out. Dev-dependencies are dropped on publishing
/// and may be anything.
fn unpublished_dependencies() -> Result<Vec<String>, String> {
    let out = cargo()
        .args(["metadata", "--locked", "--no-deps", "--format-version", "1"])
        .output()
        .map_err(|e| format!("could not run cargo metadata: {e}"))?;
    if !out.status.success() {
        return Err("cargo metadata failed".into());
    }
    let meta: serde_json::Value =
        serde_json::from_slice(&out.stdout).map_err(|e| format!("cargo metadata: {e}"))?;
    Ok(unpublished(&meta))
}

fn unpublished(meta: &serde_json::Value) -> Vec<String> {
    let packages = meta["packages"].as_array().cloned().unwrap_or_default();
    // `publish` is null when the crate goes to any registry, `[]` for
    // `publish = false`.
    let published = |p: &serde_json::Value| p["publish"].is_null();
    let name = |p: &serde_json::Value| p["name"].as_str().unwrap_or_default().to_owned();
    let private: BTreeSet<String> = packages
        .iter()
        .filter(|p| !published(p))
        .map(name)
        .collect();
    let mut problems = Vec::new();
    for p in packages.iter().filter(|p| published(p)) {
        for d in p["dependencies"].as_array().into_iter().flatten() {
            if d["kind"].as_str() == Some("dev") || d["path"].is_null() {
                continue;
            }
            let dep = d["name"].as_str().unwrap_or_default();
            if private.contains(dep) {
                problems.push(format!(
                    "`{}` is published to crates.io and depends on `{dep}`, which is not (`publish = false`)",
                    name(p)
                ));
            } else if d["req"].as_str() == Some("*") {
                problems.push(format!(
                    "`{}` is published to crates.io and depends on `{dep}` by path only; declare it in [workspace.dependencies] with its version",
                    name(p)
                ));
            }
        }
    }
    problems
}

fn workspace_packages() -> Result<Vec<String>, String> {
    let out = cargo()
        .args(["metadata", "--locked", "--no-deps", "--format-version", "1"])
        .output()
        .map_err(|e| format!("could not run cargo metadata: {e}"))?;
    if !out.status.success() {
        return Err("cargo metadata failed".into());
    }
    // Avoid a JSON dependency: package names appear as `"name":"..."` entries
    // directly inside each package object, before its `"version"`.
    let text = String::from_utf8_lossy(&out.stdout);
    let mut names = Vec::new();
    for chunk in text.split("{\"name\":\"").skip(1) {
        if let Some(end) = chunk.find('"')
            && chunk[end..].starts_with("\",\"version\"")
        {
            names.push(chunk[..end].to_owned());
        }
    }
    if names.is_empty() {
        return Err("no workspace packages found in cargo metadata".into());
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::{is_forbidden, unpublished};

    #[test]
    fn a_published_crate_may_not_depend_on_an_unpublished_or_unversioned_one() {
        let dep = |name: &str, kind: Option<&str>, req: &str| serde_json::json!({"name": name, "kind": kind, "req": req, "path": "/x"});
        let meta = serde_json::json!({"packages": [
            {"name": "private", "publish": [], "dependencies": []},
            {"name": "lib", "publish": null, "dependencies": []},
            {"name": "fine", "publish": null, "dependencies": [
                dep("lib", None, "=1.0.0"),
                dep("private", Some("dev"), "*"),
                {"name": "serde", "kind": null, "req": "^1", "path": null},
            ]},
            {"name": "bad", "publish": null, "dependencies": [
                dep("private", None, "*"),
                dep("lib", Some("build"), "*"),
            ]},
            {"name": "tool", "publish": [], "dependencies": [dep("private", None, "*")]},
        ]});
        let found = unpublished(&meta);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].contains("`bad`") && found[0].contains("`private`"));
        assert!(found[1].contains("`bad`") && found[1].contains("`lib` by path only"));
    }

    #[test]
    fn forbidden_names_match_whole_families() {
        for name in [
            "gpui",
            "gpui_platform",
            "wgpu-core",
            "x11rb",
            "xcb",
            "wayland-client",
            "font-kit",
            "objc2",
            "cef",
            "cef-dll-sys",
            "cef-sys",
            "web-engine",
        ] {
            assert!(is_forbidden(name), "{name}");
        }
        for name in [
            "tokio",
            "mlua",
            "ghostty-sys",
            "metadata",
            "xtask",
            "proptest",
        ] {
            assert!(!is_forbidden(name), "{name}");
        }
    }
}
