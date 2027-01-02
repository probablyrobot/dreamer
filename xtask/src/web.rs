//! Dreamer Web, the component that holds Chromium apart from the app, and
//! the desktop with web panes for development.
//!
//! - `cargo xtask web bundle [--release] [--install]` writes, in
//!   `<target>/web-bundle`, `Dreamer.app` (the app built with its `web`
//!   feature, no Chromium inside) and `dreamer-web/`, the component built
//!   beside it ([`build_component`]): CEF's framework and the five helper
//!   apps CEF starts its renderer, GPU, and utility processes from, each
//!   signed, with the manifest naming this Dreamer and CEF release.
//!   `--install` then installs that component with the bundle's own `dream
//!   web install`, into `web/` of your Dreamer data directory.
//! - `cargo xtask web smoke` builds both and runs the gate's web pane
//!   check ([`smoke`]) alone, with the component added from a web pane
//!   into a private data directory. On Linux it runs the same check
//!   ([`smoke_on`]) on the session's Wayland display, or with `--x11` on
//!   its X server, as `cargo xtask gate linux-desktop` does.
//!
//! `cargo xtask package` makes the same two things for a release, as two
//! artifacts: the base zip and [`zip_component`]'s. The pinned CEF
//! distribution, cmake, and Ninja come from `cargo xtask deps web`.
//!
//! On Linux (x86-64) `cargo xtask web bundle [--release] [--install]`
//! builds `dreamer` with web panes (which links no Chromium: it loads
//! `libcef.so` from the component at run time) and the other executables,
//! and the component beside them in `<target>/web-bundle/dreamer-web`
//! ([`build_linux_component`]): `libcef.so` (stripped) and Chromium's
//! resources from the CEF distribution, the helper, and the manifest. It is
//! checked ([`verify_linux_component`]): the helper loads the library, and
//! a page is drawn offscreen with no display. `cargo xtask package
//! --platform web` makes the release's archive of it
//! ([`linux_component_archive`]).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use web_component::{FRAMEWORK, HELPER_EXE, HELPERS, MANIFEST, State, TOP};

use crate::deps::WebDeps;
use crate::package::Profile;
use crate::util::{cargo_target, repo_root};

/// The platform the component is built for on macOS.
const TARGET: &str = "aarch64-apple-darwin";

/// The platform the component is built for on Linux.
pub const LINUX_TARGET: &str = "x86_64-unknown-linux-gnu";

pub fn run(args: &[String]) -> Result<(), String> {
    const USAGE: &str =
        "usage: cargo xtask web bundle [--release] [--install] | web smoke [--packaged] [--x11]";
    let mut profile = Profile::Debug;
    let mut install = false;
    let smoke_too = match args {
        [cmd, rest @ ..] if cmd == "bundle" => {
            for a in rest {
                match a.as_str() {
                    "--release" => profile = Profile::Release,
                    "--install" => install = true,
                    other => return Err(format!("unknown web bundle argument `{other}`\n{USAGE}")),
                }
            }
            false
        }
        [cmd] if cmd == "smoke" => true,
        [cmd, flag] if cmd == "smoke" && flag == "--x11" && cfg!(target_os = "linux") => true,
        [cmd, flag] if cmd == "smoke" && flag == "--packaged" => {
            return smoke_packaged(false);
        }
        _ => return Err(USAGE.into()),
    };
    if cfg!(target_os = "linux") {
        let (bin, component) = linux_bundle(&repo_root(), profile)?;
        println!("web: {}", bin.join("dreamer").display());
        println!("web: {}", component.display());
        if smoke_too {
            // The gate's web checks by themselves, on the session's
            // Wayland display or (`--x11`) its X server; the captures in
            // `<target>/web-smoke`.
            let remove: &[&str] = if args.len() > 1 {
                &["WAYLAND_DISPLAY"]
            } else {
                &[]
            };
            let out = cargo_target(&repo_root()).join("web-smoke");
            return match smoke_on(&bin, &component, &out, remove)? {
                Smoke::Passed(lines) => {
                    println!("{}\nweb: smoke passed", lines.join("\n"));
                    Ok(())
                }
                Smoke::NotRun(lines) => {
                    println!("{lines}\nweb: smoke not run: nothing was drawn");
                    Ok(())
                }
            };
        }
        if install {
            print!(
                "{}",
                dream_at(
                    &bin.join("dream"),
                    &["web", "install"],
                    Some(&component),
                    &[]
                )?
            );
        }
        return Ok(());
    }
    let web = provisioned()?
        .ok_or("the web engine's dependencies are not provisioned: run `cargo xtask deps web`")?;
    let root = repo_root();
    let (app, component) = bundle(&root, profile, &web)?;
    println!("web: {}", app.display());
    println!("web: {}", component.display());
    if install {
        print!(
            "{}",
            dream(&app, &["web", "install"], Some(&component), &[])?
        );
    }
    if smoke_too {
        // The gate's web pane check by itself, its captures in
        // `<target>/web-smoke`.
        match smoke(&app, &component, &cargo_target(&root).join("web-smoke"))? {
            Smoke::Passed(lines) => println!("{}\nweb: smoke passed", lines.join("\n")),
            Smoke::NotRun(lines) => println!("{lines}\nweb: smoke not run: nothing was drawn"),
        }
    }
    Ok(())
}

/// The web smoke on the release's own app and component, as `package`
/// left them in `target/package` (Developer ID signed ones included), its
/// captures beside them. With `require`, a smoke that could not see the
/// window is an error rather than not run.
pub fn smoke_packaged(require: bool) -> Result<(), String> {
    let out = repo_root().join("target").join("package");
    let (app, component) = (out.join("Dreamer.app"), out.join(TOP));
    if !app.is_dir() || !component.is_dir() {
        return Err(
            "no packages in target/package: run `cargo xtask package --platform macos` first"
                .into(),
        );
    }
    let (kind, _, _) = crate::package::signing_state(&app);
    println!("web: {} ({kind})", app.display());
    // With a guest for the gate's on-screen stages, the packages are drawn
    // there too: this needs no screen of the host's.
    if let Some(mut guest) = crate::guest::Guest::configured(&repo_root())? {
        return match guest.show_packaged(&app, &component, &out.join("web-smoke"))? {
            true => {
                println!("web: smoke passed");
                Ok(())
            }
            false if require => Err("web: smoke not run: nothing was drawn in the guest".into()),
            false => {
                println!("web: smoke not run: nothing was drawn");
                Ok(())
            }
        };
    }
    match smoke(&app, &component, &out.join("web-smoke"))? {
        Smoke::Passed(lines) => {
            println!("{}\nweb: smoke passed", lines.join("\n"));
            Ok(())
        }
        Smoke::NotRun(lines) if require => Err(format!(
            "{lines}\nweb: smoke not run: nothing was drawn (unlock the screen and keep the window in front)"
        )),
        Smoke::NotRun(lines) => {
            println!("{lines}\nweb: smoke not run: nothing was drawn");
            Ok(())
        }
    }
}

/// The web engine's dependencies, if `cargo xtask deps web` provisioned
/// them; `None` on a host without web panes.
pub fn provisioned() -> Result<Option<WebDeps>, String> {
    if !cfg!(target_os = "macos") {
        return Ok(None);
    }
    crate::deps::web_deps(&crate::manifest::Manifest::load()?)
}

/// Linux: build `dreamer` with web panes, the helper, the other
/// executables, and the offscreen check; then the component, from the
/// pinned CEF distribution (`cargo xtask deps web`, which the build itself
/// does not need), in `<target>/web-bundle/dreamer-web`, and verify it.
/// The directory of the executables, and the component's.
pub fn linux_bundle(root: &Path, profile: Profile) -> Result<(PathBuf, PathBuf), String> {
    let web = crate::deps::web_deps(&crate::manifest::Manifest::load()?)?
        .ok_or("the web engine's dependencies are not provisioned: run `cargo xtask deps web`")?;
    build_linux(
        root,
        profile,
        false,
        &[
            "dreamer-app",
            "web-engine",
            "dreamer-server",
            "dreamer-cli",
            "dreamer-termapp",
        ],
        &[],
    )?;
    let bin = crate::package::bin_dir(root, profile);
    let component = build_linux_component(
        &cargo_target(root).join("web-bundle"),
        &bin,
        &web,
        &crate::package::version(root)?,
    )?;
    verify_linux_component(&component, &bin.join("examples/offscreen"))?;
    Ok((bin, component))
}

/// Where `cargo xtask web bundle` leaves the Linux component.
pub fn linux_component_dir(root: &Path) -> PathBuf {
    cargo_target(root).join("web-bundle").join(TOP)
}

/// Linux: `cargo build` of `packages` with web panes, and the offscreen
/// check, with `rustflags` added; with `ship`, without debug info
/// ([`crate::package::strip_debuginfo`]).
pub fn build_linux(
    root: &Path,
    profile: Profile,
    ship: bool,
    packages: &[&str],
    rustflags: &[String],
) -> Result<(), String> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let mut builds = vec![
        vec!["--bins".to_owned()],
        vec![
            "--package".to_owned(),
            "web-engine".to_owned(),
            "--example".to_owned(),
            "offscreen".to_owned(),
        ],
    ];
    for p in packages {
        builds[0].extend(["--package".to_owned(), (*p).to_owned()]);
    }
    for args in builds {
        let features = if args.iter().any(|a| a == "dreamer-app") {
            "dreamer-app/web,web-engine/engine"
        } else {
            "web-engine/engine"
        };
        let mut cmd = Command::new(&cargo);
        cmd.args(["build", "--locked"]);
        if profile == Profile::Release {
            cmd.arg("--release");
        }
        cmd.args(&args)
            .args(["--features", features])
            .current_dir(root);
        if !rustflags.is_empty() {
            let mut flags = std::env::var("RUSTFLAGS").unwrap_or_default();
            for f in rustflags {
                flags.push(' ');
                flags.push_str(f);
            }
            cmd.env("RUSTFLAGS", flags.trim());
        }
        if ship {
            crate::package::strip_debuginfo(&mut cmd);
        }
        let status = cmd.status().map_err(|e| format!("cargo build: {e}"))?;
        if !status.success() {
            return Err("building with web panes failed".into());
        }
    }
    Ok(())
}

/// Linux: build the component as `out/dreamer-web`: `libcef.so`, stripped
/// of its debugging and local symbols (1.5 GB to 0.28 GB), and Chromium's resources from the CEF
/// distribution, `dreamer-web-helper` from `bin_dir`, CEF's license and
/// Chromium's notices, and the manifest naming Dreamer `version` and the
/// CEF release.
pub fn build_linux_component(
    out: &Path,
    bin_dir: &Path,
    web: &WebDeps,
    version: &str,
) -> Result<PathBuf, String> {
    check_pinned_cef()?;
    let dir = out.join(TOP);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
    }
    std::fs::create_dir_all(dir.join("locales")).map_err(|e| e.to_string())?;
    let copy = |from: &Path, to: &Path| -> Result<(), String> {
        std::fs::copy(from, to)
            .map(drop)
            .map_err(|e| format!("copy {}: {e}", from.display()))
    };
    for f in web_component::LINUX_FILES {
        match f {
            "libcef.so" => {
                run_checked(
                    Command::new("strip")
                        .arg("--strip-unneeded")
                        .arg("-o")
                        .arg(dir.join(f))
                        .arg(web.cef_dir.join(f)),
                    "strip libcef.so",
                )?;
            }
            HELPER_EXE => copy(&bin_dir.join(f), &dir.join(f))?,
            // Every locale, not only the one the check looks for.
            f if f.starts_with("locales/") => {}
            f => copy(&web.cef_dir.join(f), &dir.join(f))?,
        }
    }
    let locales = web.cef_dir.join("locales");
    for entry in std::fs::read_dir(&locales)
        .map_err(|e| format!("{}: {e}", locales.display()))?
        .flatten()
    {
        copy(&entry.path(), &dir.join("locales").join(entry.file_name()))?;
    }
    for notice in ["LICENSE.txt", "CREDITS.html"] {
        copy(&web.cef_dir.join(notice), &dir.join(notice))?;
    }
    let manifest = web_component::Manifest {
        version: version.to_owned(),
        revision: web_component::REVISION.to_owned(),
        cef: web_component::CEF_VERSION.to_owned(),
        target: LINUX_TARGET.to_owned(),
    };
    std::fs::write(dir.join(MANIFEST), manifest.to_json()).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// The release the component claims is the one the build used.
fn check_pinned_cef() -> Result<(), String> {
    let baseline = crate::manifest::Manifest::load()?;
    let pinned = baseline.get("cef", "version")?;
    if web_component::CEF_VERSION.starts_with(&format!("{pinned}+")) {
        Ok(())
    } else {
        Err(format!(
            "web_component::CEF_VERSION is {}, but deps/baseline.toml pins CEF {pinned}",
            web_component::CEF_VERSION
        ))
    }
}

/// Linux: the component is this build's and complete, the helper loads
/// `libcef.so` from beside itself, and `offscreen` (the web engine's
/// example, built with it) draws a page from it with no display. Neither
/// executable links `libcef.so`.
pub fn verify_linux_component(dir: &Path, offscreen: &Path) -> Result<(), String> {
    match web_component::check(dir) {
        State::Ready(_) => {}
        other => {
            return Err(format!(
                "{}: {}",
                dir.display(),
                other.problem(dir).unwrap_or_default()
            ));
        }
    }
    let helper = web_component::helper(dir);
    for exe in [&helper, &offscreen.to_path_buf()] {
        let dynamic = run_checked(Command::new("readelf").arg("-d").arg(exe), "readelf -d")?;
        if dynamic.contains("[libcef.so]") {
            return Err(format!("{} links libcef.so", exe.display()));
        }
    }
    let out = Command::new(&helper)
        .output()
        .map_err(|e| format!("{}: {e}", helper.display()))?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    if out.status.code() != Some(255) || stderr.contains("dreamer-web-helper:") {
        return Err(format!(
            "the helper did not load libcef.so ({}): {}",
            out.status,
            stderr.trim()
        ));
    }
    // No display: Chromium draws for none, offscreen.
    let out = Command::new(offscreen)
        .arg(dir)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .output()
        .map_err(|e| format!("{}: {e}", offscreen.display()))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() {
        return Err(format!(
            "the component drew no page offscreen: {}{}",
            stdout.trim(),
            tail(&String::from_utf8_lossy(&out.stderr), 20)
        ));
    }
    println!("web: {}", stdout.trim());
    println!(
        "web: {}: libcef.so (loaded at run time, linked by nothing) and the helper; {}",
        dir.display(),
        du(dir)
    );
    Ok(())
}

/// The last `n` lines of `text`, after a newline, for errors.
fn tail(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(n);
    lines[start..]
        .iter()
        .fold(String::new(), |acc, l| acc + "\n" + l)
}

/// Linux: pack the component as the release's
/// `dreamer-web-<version>-x86_64-unknown-linux-gnu.tar.gz` in `out`, with
/// its `.sha256` and its record (`.json`).
pub fn linux_component_archive(dir: &Path, out: &Path, version: &str) -> Result<PathBuf, String> {
    let name = web_component::archive_name(version, LINUX_TARGET);
    let archive = out.join(&name);
    let _ = std::fs::remove_file(&archive);
    let parent = dir
        .parent()
        .ok_or("the component has no parent directory")?;
    let top = dir.file_name().ok_or("the component has no name")?;
    run_checked(
        Command::new("tar")
            .arg("-C")
            .arg(parent)
            .args(["--owner=0", "--group=0", "--numeric-owner", "-czf"])
            .arg(&archive)
            .arg(top),
        "tar",
    )?;
    let sha = crate::util::sha256_file(&archive)?;
    std::fs::write(
        out.join(format!("{name}.sha256")),
        format!("{sha}  {name}\n"),
    )
    .map_err(|e| e.to_string())?;
    let mut contents: Vec<String> = web_component::LINUX_FILES
        .iter()
        .filter(|f| !f.starts_with("locales/"))
        .map(|f| (*f).to_owned())
        .collect();
    contents.push("locales/".into());
    let record = serde_json::json!({
        "artifact": name,
        "bytes": std::fs::metadata(&archive).map_or(0, |m| m.len()),
        "sha256": sha,
        "target": LINUX_TARGET,
        "version": version,
        "commit": crate::package::commit(&repo_root()),
        "component": TOP,
        "cef": web_component::CEF_VERSION,
        "revision": web_component::REVISION,
        "contents": contents,
    });
    std::fs::write(
        out.join(format!("{name}.json")),
        serde_json::to_string_pretty(&record).map_err(|e| e.to_string())? + "\n",
    )
    .map_err(|e| e.to_string())?;
    Ok(archive)
}

/// Build and verify the development bundle, and the component beside it,
/// in `root`'s target directory.
pub fn bundle(root: &Path, profile: Profile, web: &WebDeps) -> Result<(PathBuf, PathBuf), String> {
    let out = cargo_target(root).join("web-bundle");
    let app = crate::package::build_bundle_with(root, profile, &out, Some(web))?;
    crate::package::verify_bundle(&app)?;
    let component = build_component(
        &out,
        &crate::package::bin_dir(root, profile),
        web,
        &crate::package::version(root)?,
    )?;
    verify_component(&component)?;
    Ok((app, component))
}

/// Where the built WebAssembly example is kept beside the bundle `app`.
fn kept_wasm_example(app: &Path) -> PathBuf {
    app.parent().unwrap_or(app).join("particles")
}

/// Build the WebAssembly example and keep what runs of it (its manifest
/// and its `web` directory) beside the bundle `app`, for a smoke run on a
/// machine that builds nothing. A build that fails leaves none: the
/// smoke's WebAssembly checks are then not run there, as here.
pub fn keep_wasm_example(app: &Path) -> Result<(), String> {
    let kept = kept_wasm_example(app);
    let _ = std::fs::remove_dir_all(&kept);
    let Ok(built) = wasm_example(app) else {
        return Ok(());
    };
    std::fs::create_dir_all(&kept).map_err(|e| format!("{}: {e}", kept.display()))?;
    std::fs::copy(built.join("app.toml"), kept.join("app.toml"))
        .map_err(|e| format!("copy the example's manifest: {e}"))?;
    run_checked(
        Command::new("ditto")
            .arg(built.join("web"))
            .arg(kept.join("web")),
        "ditto",
    )
    .map(drop)
}

/// The app and the component in a folder that holds both.
pub fn packaged_in(dir: &Path) -> (PathBuf, PathBuf) {
    (dir.join("Dreamer.app"), dir.join(TOP))
}

/// The web smoke on the app and the component in the shared folder `dir`
/// (and the example kept beside them), copied to this machine first; the
/// captures go to `dir/web-smoke`. `false` when nothing was drawn.
pub fn smoke_shared(dir: &Path) -> Result<bool, String> {
    let (app, component) = local_copy(dir)?;
    let smoke = smoke(&app, &component, &dir.join("web-smoke"));
    let _ = std::fs::remove_dir_all(app.parent().unwrap_or(&app));
    match smoke? {
        Smoke::Passed(lines) => {
            println!("{}", lines.join("\n"));
            Ok(true)
        }
        Smoke::NotRun(lines) => {
            println!("{lines}");
            Ok(false)
        }
    }
}

/// The bundle and the component [`bundle`] left in `root`'s target
/// directory, copied to this machine's temporary folder, with the kept
/// example, so that Chromium runs from a disk of this machine's, as an
/// installed app does, and not from a folder another machine shares.
pub fn bundled_copy(root: &Path) -> Result<(PathBuf, PathBuf), String> {
    local_copy(&cargo_target(root).join("web-bundle"))
}

/// A copy of the folder `from`, which holds an app and its component, in
/// this machine's temporary folder.
fn local_copy(from: &Path) -> Result<(PathBuf, PathBuf), String> {
    let to = std::env::temp_dir().join("dreamer-gate-web-bundle");
    let _ = std::fs::remove_dir_all(&to);
    run_checked(Command::new("ditto").arg(from).arg(&to), "ditto")?;
    Ok(packaged_in(&to))
}

fn run_checked(cmd: &mut Command, what: &str) -> Result<String, String> {
    let out = cmd.output().map_err(|e| format!("{what}: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(format!(
            "{what} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

fn sign(path: &Path) -> Result<(), String> {
    run_checked(
        Command::new("codesign")
            .args(["--force", "--sign", "-", "--timestamp=none"])
            .arg(path),
        "codesign",
    )
    .map(drop)
}

/// Build the component as `out/dreamer-web`: the framework from the CEF
/// distribution, the helper apps around the helper executable in
/// `bin_dir`, each signed ad hoc, CEF's license and Chromium's notices,
/// and the manifest naming Dreamer `version` and the CEF release.
pub fn build_component(
    out: &Path,
    bin_dir: &Path,
    web: &WebDeps,
    version: &str,
) -> Result<PathBuf, String> {
    check_pinned_cef()?;
    let dir = out.join(TOP);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let framework = dir.join(FRAMEWORK);
    // ditto keeps the framework's links and permissions.
    run_checked(
        Command::new("ditto").arg(web.framework()).arg(&framework),
        "ditto",
    )?;
    sign(&framework)?;
    let helper = bin_dir.join(HELPER_EXE);
    for (suffix, id) in HELPERS {
        let name = web_component::helper_name(suffix);
        let app = dir.join(web_component::helper_app(suffix));
        let contents = app.join("Contents");
        let macos = contents.join("MacOS");
        std::fs::create_dir_all(&macos).map_err(|e| e.to_string())?;
        std::fs::copy(&helper, macos.join(&name)).map_err(|e| format!("copy {HELPER_EXE}: {e}"))?;
        let plist = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleExecutable</key><string>{name}</string>
  <key>CFBundleIdentifier</key><string>dev.dreamer.Dreamer.{id}</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>{name}</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>{version}</string>
  <key>CFBundleVersion</key><string>{version}</string>
  <key>LSMinimumSystemVersion</key><string>15.0</string>
  <key>LSUIElement</key><string>1</string>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
</dict>
</plist>
"#
        );
        std::fs::write(contents.join("Info.plist"), plist).map_err(|e| e.to_string())?;
        sign(&macos.join(&name))?;
        sign(&app)?;
    }
    for notice in ["LICENSE.txt", "CREDITS.html"] {
        std::fs::copy(web.cef_dir.join(notice), dir.join(notice))
            .map_err(|e| format!("copy {notice}: {e}"))?;
    }
    let manifest = web_component::Manifest {
        version: version.to_owned(),
        revision: web_component::REVISION.to_owned(),
        cef: web_component::CEF_VERSION.to_owned(),
        target: TARGET.to_owned(),
    };
    std::fs::write(dir.join(MANIFEST), manifest.to_json()).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// The hardened-runtime entitlements of the helper app with `suffix`, as
/// Chromium gives its own helpers: V8 compiles code in renderers and in the
/// GPU process (`allow-jit`), and plugins load libraries signed by others.
/// The base helper needs `allow-jit` too, unlike Chrome's: CEF is given it
/// as `browser_subprocess_path` and starts every child process from it,
/// and without the entitlement V8 cannot reserve its code range. The
/// alerts helper gets none.
pub fn helper_entitlements(suffix: &str) -> &'static [&'static str] {
    match suffix {
        "" | " (Renderer)" | " (GPU)" => &["com.apple.security.cs.allow-jit"],
        " (Plugin)" => &[
            "com.apple.security.cs.allow-unsigned-executable-memory",
            "com.apple.security.cs.disable-library-validation",
        ],
        _ => &[],
    }
}

/// The helper apps of component `dir`.
pub fn helper_apps(dir: &Path) -> Vec<PathBuf> {
    HELPERS
        .iter()
        .map(|(suffix, _)| dir.join(web_component::helper_app(suffix)))
        .collect()
}

/// Re-sign the component with Developer ID `identity` under the hardened
/// runtime, inside out: the framework's libraries, the framework, then
/// each helper app with its entitlements (written to `scratch`).
pub fn developer_id_sign_component(
    dir: &Path,
    identity: &str,
    scratch: &Path,
) -> Result<(), String> {
    use crate::package::developer_id_sign;
    let framework = dir.join(FRAMEWORK);
    let libraries = framework.join("Libraries");
    let mut dylibs: Vec<PathBuf> = std::fs::read_dir(&libraries)
        .map_err(|e| format!("{}: {e}", libraries.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "dylib"))
        .collect();
    dylibs.sort();
    for lib in &dylibs {
        developer_id_sign(lib, identity, None)?;
    }
    developer_id_sign(&framework, identity, None)?;
    for (suffix, id) in HELPERS {
        let keys = helper_entitlements(suffix);
        let plist = if keys.is_empty() {
            None
        } else {
            let path = scratch.join(format!("{id}.entitlements"));
            let body: String = keys
                .iter()
                .map(|k| format!("  <key>{k}</key><true/>\n"))
                .collect();
            std::fs::write(
                &path,
                format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n{body}</dict>\n</plist>\n"
                ),
            )
            .map_err(|e| e.to_string())?;
            Some(path)
        };
        let app = dir.join(web_component::helper_app(suffix));
        developer_id_sign(
            &web_component::helper_executable(dir, suffix),
            identity,
            plist.as_deref(),
        )?;
        developer_id_sign(&app, identity, plist.as_deref())?;
        if let Some(p) = plist {
            let _ = std::fs::remove_file(p);
        }
    }
    println!(
        "web: {}: framework, {} libraries, and {} helper apps signed by {identity}, hardened runtime",
        dir.display(),
        dylibs.len(),
        HELPERS.len()
    );
    Ok(())
}

/// The component is this build's and complete, the framework and every
/// helper app pass a strict signature check, and a helper loads the
/// framework from where it sits. Opens no window.
pub fn verify_component(dir: &Path) -> Result<(), String> {
    match web_component::check(dir) {
        State::Ready(_) => {}
        other => {
            return Err(format!(
                "{}: {}",
                dir.display(),
                other.problem(dir).unwrap_or_default()
            ));
        }
    }
    let mut signed = vec![dir.join(FRAMEWORK)];
    signed.extend(
        HELPERS
            .iter()
            .map(|(suffix, _)| dir.join(web_component::helper_app(suffix))),
    );
    for path in &signed {
        run_checked(
            Command::new("codesign")
                .args(["--verify", "--strict", "--deep", "--verbose=1"])
                .arg(path),
            "codesign --verify",
        )?;
    }
    // Without a process type CEF's entry point returns at once (-1): this
    // checks only that the helper finds and loads the framework.
    let exe = web_component::helper_executable(dir, "");
    let out = Command::new(&exe)
        .output()
        .map_err(|e| format!("{}: {e}", exe.display()))?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    if out.status.code() != Some(255) || stderr.contains("dreamer-web-helper:") {
        return Err(format!(
            "the helper did not load the framework ({}): {}",
            out.status,
            stderr.trim()
        ));
    }
    println!(
        "web: {}: CEF framework and {} helper apps, each signed; a helper loads the framework; {}",
        dir.display(),
        HELPERS.len(),
        du(dir)
    );
    Ok(())
}

/// `du -sh`'s size of `path`.
pub fn du(path: &Path) -> String {
    Command::new("du")
        .args(["-sh"])
        .arg(path)
        .output()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_owned()
        })
        .unwrap_or_default()
}

/// Zip the component as the release's
/// `dreamer-web-<version>-aarch64-apple-darwin.zip` in `out`, with its
/// `.sha256` and its record (`.json`, as the base zip has).
pub fn zip_component(dir: &Path, out: &Path, version: &str) -> Result<PathBuf, String> {
    let name = web_component::archive_name(version, TARGET);
    let zip = out.join(&name);
    let _ = std::fs::remove_file(&zip);
    run_checked(
        Command::new("ditto")
            .args(["-c", "-k", "--sequesterRsrc", "--keepParent"])
            .arg(dir)
            .arg(&zip),
        "ditto",
    )?;
    let sha = crate::util::sha256_file(&zip)?;
    std::fs::write(
        out.join(format!("{name}.sha256")),
        format!("{sha}  {name}\n"),
    )
    .map_err(|e| e.to_string())?;
    // The helper app, not its executable: tickets are stapled to apps.
    let (kind, team, stapled) =
        crate::package::signing_state(&dir.join(web_component::helper_app("")));
    let mut contents = vec![FRAMEWORK.to_owned()];
    contents.extend(HELPERS.iter().map(|(s, _)| web_component::helper_app(s)));
    let record = serde_json::json!({
        "artifact": name,
        "bytes": std::fs::metadata(&zip).map_or(0, |m| m.len()),
        "sha256": sha,
        "target": TARGET,
        "version": version,
        "commit": crate::package::commit(&repo_root()),
        "component": TOP,
        "cef": web_component::CEF_VERSION,
        "revision": web_component::REVISION,
        "contents": contents,
        "signing": { "kind": kind, "team": team, "notarized": stapled },
    });
    std::fs::write(
        out.join(format!("{name}.json")),
        serde_json::to_string_pretty(&record).map_err(|e| e.to_string())? + "\n",
    )
    .map_err(|e| e.to_string())?;
    Ok(zip)
}

/// Run the bundle's `dream` with `args` (then `extra`, a path) and `env`;
/// its output, or why it failed.
pub fn dream(
    app: &Path,
    args: &[&str],
    extra: Option<&Path>,
    env: &[(&str, OsString)],
) -> Result<String, String> {
    dream_at(&app.join("Contents/MacOS/dream"), args, extra, env)
}

/// Run the `dream` executable at `exe`, as [`dream`] does.
pub fn dream_at(
    exe: &Path,
    args: &[&str],
    extra: Option<&Path>,
    env: &[(&str, OsString)],
) -> Result<String, String> {
    let mut cmd = Command::new(exe);
    cmd.args(args);
    if let Some(p) = extra {
        cmd.arg(p);
    }
    for (k, v) in env {
        cmd.env(k, v);
    }
    let out = cmd.output().map_err(|e| format!("dream: {e}"))?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if out.status.success() {
        Ok(text)
    } else {
        Err(format!("dream {} failed: {}", args.join(" "), text.trim()))
    }
}

/// Adding the component from `from` (an archive or a directory) with the
/// bundle's `dream`, into the empty data directory `data`: before it, `dream
/// web status` says it is missing and how to add it; `dream web install`
/// checks and installs it; then `dream web status` says it is ready.
/// Opens no window. The lines it printed.
pub fn check_install(app: &Path, from: &Path, data: &Path) -> Result<Vec<String>, String> {
    // Not there at all: `dream` makes it (private), as on a new machine.
    let _ = std::fs::remove_dir_all(data);
    let env = [("DREAMER_DATA_DIR", data.as_os_str().to_owned())];
    let mut lines = Vec::new();
    match dream(app, &["web", "status"], None, &env) {
        Ok(text) => {
            return Err(format!(
                "with no component, `dream web status` said: {text}"
            ));
        }
        Err(e) if e.contains("dream web install") => {
            lines.push(format!("without it: {}", e.trim()));
        }
        Err(e) => return Err(format!("with no component: {e}")),
    }
    for line in dream(app, &["web", "install"], Some(from), &env)?.lines() {
        lines.push(line.to_owned());
    }
    lines.push(
        dream(app, &["web", "status"], None, &env)?
            .trim()
            .to_owned(),
    );
    Ok(lines)
}

/// The directory of the executables in `app`: a macOS bundle's
/// `Contents/MacOS`; on Linux, where the executables are built into one
/// directory, `app` is that directory.
fn programs(app: &Path) -> PathBuf {
    let inside = app.join("Contents/MacOS");
    if inside.is_dir() {
        inside
    } else {
        app.to_path_buf()
    }
}

/// What the web smoke saw, or why it could not judge.
pub enum Smoke {
    Passed(Vec<String>),
    /// The window or the page was not being drawn.
    NotRun(String),
}

/// The captures the web smoke makes, each checked at least once: the page
/// loaded, scrolled, its pane resized, zoomed, on a hidden tab, shown
/// again, under the palette, and after the palette.
const CAPTURES: [&str; 8] = [
    "before.png",
    "after.png",
    "resized.png",
    "zoomed.png",
    "tab.png",
    "back.png",
    "palette.png",
    "closed.png",
];

/// The input checks the web smoke reports passing (`smoke: web input:`):
/// a click focuses the page, typing and an input method composition reach
/// a field, Cmd+D splits the page's pane from inside the page and the
/// page has the keys again once the new pane is closed,
/// Cmd+A is Chromium's select all, and another tab takes the keys from
/// the page it hides. Copy, cut, and paste are not checked: they would
/// use the system clipboard, which the gate never touches.
const INPUT_CHECKS: usize = 6;

/// The checks of tmux's prefix the web smoke reports passing (`smoke: web
/// prefix:`), pressed while a page has the keys: the prefix alone and a
/// pause make its label list what the next key can do, the prefix and `z` zoom
/// and unzoom the page's pane, the page sees none of those keys, the
/// prefix twice gives the page one prefix key, the prefix and `z` work
/// with the page's own focus in a frame's field, on a canvas, and in an
/// editable element, a binding that asks is asked by the window, and the
/// prefix and an arrow focus the pane beside it.
const PREFIX_CHECKS: usize = 7;

/// The web app checks the web smoke reports passing (`smoke: web app:`):
/// the example app's page lists the panes through its bridge, a call
/// through it lists them, a call outside its grant is refused, so is
/// `web.read` without `web.inspect`, `apps.capture` of its pane is its
/// page's image, another origin has no bridge, a navigation outside its
/// allow-list is refused, and so is a download (it lacks `web.download`).
const APP_CHECKS: usize = 8;

/// The agent checks the web smoke reports passing (`smoke: web inspect:`):
/// `web.read` refused without `web.inspect`; with it, `web.read` finds the
/// form's field, `web.type` fills and submits it, `web.click` follows a
/// link, and `web.screenshot` writes the page.
const INSPECT_CHECKS: usize = 5;

/// The install checks the web smoke reports passing (`smoke: web
/// install:`), in its first four runs, each starting with no Dreamer Web
/// (`--smoke-web-install HOW`):
///
/// - `offer` (5): the tab strip offers it, a web pane shows "Add Dreamer
///   Web", the offer's "Add" adds it from `DREAMER_WEB_URL`, the offer is
///   then gone, and the waiting page loads and draws with no restart;
/// - `later` (5): the offer again, its "Later" hides it, adds nothing, and
///   is kept; a web pane shows its button, which adds it; the page loads;
/// - `remembered` (2), a start with the desktop state `later` left: no
///   offer, and a web pane still shows its button;
/// - `system` (2), with the copy `later` added named as one on the system
///   and a download address that holds nothing: the first start links it
///   in place with no offer and no download, and a page loads with it.
/// - `stale` (2), with another version's component in the data directory
///   and the desktop state where "Later" was answered: the start replaces
///   it with this version's without offering, and a page loads with it.
const INSTALL_CHECKS: usize = 16;

/// The checks of pages through a host the web smoke reports (`smoke: web
/// host:`), in a window of a stand-in host whose profile says `pages:
/// host`: a page loads through the host's proxy in the host's own browser
/// profile; and the host, set to allow only its loopback, refuses an
/// address beyond it, which the page shows.
const HOST_CHECKS: usize = 2;

/// The name the smoke's agent sends the form.
const SENT_NAME: &str = "Ada Lovelace";

/// The browser checks the web smoke reports passing (`smoke: web
/// browser:`): `web.navigate` loads a page in the pane; Cmd+L, a typed
/// address, and Enter load it; a link is followed; back and forward by
/// key, and by the mouse's side buttons; reload; find in the page; zoom; a
/// download asks first; Save writes it to the downloads folder; Cancel at
/// the prompt writes nothing; Cancel while saving leaves no partial file;
/// a new window's link in the same pane; and, in the second run, the
/// login's session cookie after a restart.
const BROWSER_CHECKS: usize = 14;

/// The WebAssembly checks the web smoke reports passing (`smoke: web
/// wasm:`), when the example could be built: its Rust module draws, its
/// page is cross-origin isolated, its bridge answers, and its workers
/// move the particles in shared memory while its Rust code calls the
/// bridge. What it measures (`smoke: web wasm limits:`) is not counted.
const WASM_CHECKS: usize = 4;

/// The example whose page is Rust compiled to WebAssembly
/// (`examples/apps/particles`), built with the bundle's `dream app
/// build`. An error says why it could not be built here (no wasm target,
/// no `wasm-bindgen`, its crates not downloaded): the smoke's WebAssembly
/// stage is then not run. `wasm-bindgen` is the pinned one `cargo xtask
/// deps web` fetched, unless `DREAMER_WASM_BINDGEN` names another; without
/// either, the one on `PATH`.
fn wasm_example(app: &Path) -> Result<PathBuf, String> {
    // Shown from another machine's build: the example it kept beside the
    // bundle ([`keep_wasm_example`]), since nothing is built here.
    if crate::gate::prebuilt() {
        let kept = kept_wasm_example(app);
        return if kept.join("app.toml").is_file() {
            Ok(kept)
        } else {
            Err("the example was not built where the bundle was".into())
        };
    }
    let dir = crate::util::repo_root().join("examples/apps/particles");
    let mut build = Command::new(programs(app).join("dream"));
    build.args(["app", "build"]).arg(&dir);
    if std::env::var_os("DREAMER_WASM_BINDGEN").is_none()
        && let Some(tool) = crate::manifest::Manifest::load()
            .ok()
            .and_then(|m| crate::deps::wasm_bindgen(&m))
    {
        build.env("DREAMER_WASM_BINDGEN", tool);
    }
    let out = build
        .output()
        .map_err(|e| format!("dream app build: {e}"))?;
    if out.status.success() {
        return Ok(dir);
    }
    let said = String::from_utf8_lossy(&out.stderr);
    Err(format!(
        "the example was not built: {}",
        said.lines()
            .last()
            .unwrap_or("dream app build failed")
            .trim()
    ))
}

/// The color checks the web smoke reports (`smoke: web color:`), in its
/// two `--smoke-web-color` runs, three in each: the page's sRGB red is
/// the window's (color matched), the snapshot matches the live page, and
/// Display P3's red is clamped (`srgb`) or beyond sRGB (`display`). That
/// last one needs a wide-gamut display: without one it is a `smoke: web
/// color not run:` line instead.
const COLOR_CHECKS: usize = 6;

/// Set `web.color` to `mode` in the smoke's `dreamer.yaml` (its `web:`
/// section is the file's last).
fn with_color(config: &Path, mode: &str) -> Result<(), String> {
    let text = std::fs::read_to_string(config).map_err(|e| format!("{}: {e}", config.display()))?;
    let kept: String = text
        .lines()
        .filter(|l| !l.starts_with("  color:"))
        .map(|l| format!("{l}\n"))
        .collect();
    std::fs::write(config, format!("{kept}  color: {mode}\n"))
        .map_err(|e| format!("{}: {e}", config.display()))
}

/// Run the bundle's `dreamer --smoke-web` against an isolated tmux server
/// with private daemon, desktop, and configuration directories, then check
/// its captures as its `checks.txt` lists: the page's color fills the web
/// pane's rectangle after each move, and is absent beside it, from it on
/// another tab, and from the palette over it. The smoke's input checks
/// (typing, an input method, Cmd+J, select all in the page) pass or
/// fail in the app itself; each one passed is a line of its output. Last,
/// the agent's checks: the site got the form with the name it typed, and
/// its screenshot of the form, and the web app's image, are those pages.
/// Then `web.color`, in two more runs (`--smoke-web-color`, after
/// `web.color: srgb` and then `display` are written to the configuration):
/// see [`COLOR_CHECKS`].
///
/// Chromium comes from `component`, added first as a user adds Dreamer
/// Web: the smoke's private data directory starts empty, and its first run
/// (`--smoke-web-install offer`) presses the first-start offer's "Add",
/// which downloads the zip made here from `component` (`DREAMER_WEB_URL`,
/// a `file://` directory). Three more runs, each with an empty data
/// directory of its own, add it after "Later" from a web pane's button,
/// check that "Later" is kept at the next start, and find the copy the
/// second one added as a copy on the system ([`INSTALL_CHECKS`]); copies
/// really on the Mac are never looked at. The other runs use what the
/// first one installed.
pub fn smoke(app: &Path, component: &Path, out: &Path) -> Result<Smoke, String> {
    smoke_on(app, component, out, &[])
}

/// [`smoke`] with `env_remove` taken out of the desktop's environment:
/// on Linux, `WAYLAND_DISPLAY` for a run on X11. There `app` is the
/// directory of the executables, the component is packed as the release's
/// tarball ([`linux_component_archive`]), and the desktop captures its
/// window with this program's `capture-window` (the compositor's own
/// tools; see [`crate::scenes::capture_window_now`]).
pub fn smoke_on(
    app: &Path,
    component: &Path,
    out: &Path,
    env_remove: &[&str],
) -> Result<Smoke, String> {
    use std::os::unix::fs::PermissionsExt as _;
    let bin = programs(app);
    let tmux = std::env::var("DREAMER_TMUX").unwrap_or_else(|_| "tmux".into());
    let pid = std::process::id();
    let socket = format!("dreamer-gate-web-{pid}");
    let copies = bundle_copies();
    let root = PathBuf::from(format!("/tmp/drm-gate-web-{pid}"));
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(out);
    let zips = root.join("zip");
    let made = std::fs::create_dir_all(root.join("config"))
        .and_then(|()| std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)))
        .and_then(|()| std::fs::create_dir_all(&zips))
        .map_err(|e| format!("{}: {e}", root.display()))
        .and_then(|()| {
            if cfg!(target_os = "macos") {
                zip_component(component, &zips, web_component::VERSION)
            } else {
                linux_component_archive(component, &zips, web_component::VERSION)
            }
        });
    if let Err(e) = made {
        let _ = std::fs::remove_dir_all(&root);
        return Err(e);
    }
    // Linux: what the desktop captures its window with, as `PROGRAM PID
    // FILE`. It is given the Wayland display by name: a run on X11 has
    // none in its environment, and `grim` asks the compositor.
    let capture = root.join("capture");
    if cfg!(target_os = "linux") {
        let quoted =
            |s: &std::ffi::OsStr| format!("'{}'", s.to_string_lossy().replace('\'', "'\\''"));
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let display = std::env::var_os("WAYLAND_DISPLAY").unwrap_or_default();
        std::fs::write(
            &capture,
            format!(
                "#!/bin/sh\nWAYLAND_DISPLAY={} exec {} capture-window \"$@\"\n",
                quoted(&display),
                quoted(exe.as_os_str())
            ),
        )
        .and_then(|()| std::fs::set_permissions(&capture, std::fs::Permissions::from_mode(0o755)))
        .map_err(|e| format!("{}: {e}", capture.display()))?;
    }
    // Dreamer Web is offered, as by default. Downloads go to a folder of
    // the smoke's own, never the user's.
    let downloads = root.join("downloads");
    std::fs::write(
        root.join("config/dreamer.yaml"),
        format!(
            "web:\n  component: ask\n  downloads:\n    folder: {:?}\n",
            downloads.display().to_string()
        ),
    )
    .map_err(|e| e.to_string())?;
    let started = Command::new(&tmux)
        .args(["-L", &socket, "-f", "/dev/null", "new-session", "-d"])
        .args(["-s", "main", "-x", "120", "-y", "36"])
        .arg("env PS1='$ ' /bin/sh")
        .status()
        .map_err(|e| format!("{tmux}: {e}"))?;
    if !started.success() {
        return Err("could not start an isolated tmux server".into());
    }
    // A "host" for the pages loaded through one: a second isolated tmux
    // server and daemon with private directories, reached only through a
    // stand-in `ssh` that runs the remote command in a shell, as sshd
    // does. Its own settings let its daemon connect to its loopback only.
    let far = format!("dreamer-gate-web-far-{pid}");
    let ssh = root.join("ssh");
    let far_made = std::fs::create_dir_all(root.join("far/config"))
        .and_then(|()| {
            std::fs::write(
                root.join("far/config/dreamer.yaml"),
                "remote:\n  outbound: loopback\n",
            )
        })
        .and_then(|()| {
            std::fs::write(
                &ssh,
                format!(
                    "#!/bin/sh\nwhile [ \"$1\" != -- ]; do shift; done\n\
                     export DREAMER_RUNTIME_DIR='{rt}' DREAMER_STATE_DIR='{st}'\n\
                     export DREAMER_CONFIG_DIR='{config}' DREAMER_DATA_DIR='{data}'\n\
                     export DREAMER_FORBID_DEFAULT_TMUX=1 DREAMER_DAEMON='{daemon}'\n\
                     exec /bin/sh -c \"exec $3\"\n",
                    rt = root.join("far/rt").display(),
                    st = root.join("far/st").display(),
                    config = root.join("far/config").display(),
                    data = root.join("far/data").display(),
                    daemon = bin.join("dreamerd").display(),
                ),
            )
        })
        .and_then(|()| std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)))
        .map_err(|e| format!("the stand-in host: {e}"));
    let far_started = far_made.and_then(|()| {
        Command::new(&tmux)
            .args(["-L", &far, "-f", "/dev/null", "new-session", "-d"])
            .args(["-s", "main", "-x", "120", "-y", "36"])
            .arg("env PS1='$ ' /bin/sh")
            .status()
            .map_err(|e| format!("{tmux}: {e}"))
    });
    match far_started {
        Ok(s) if s.success() => {}
        other => {
            crate::util::stop_tmux_server(&tmux, &socket);
            let _ = std::fs::remove_dir_all(&root);
            return Err(match other {
                Err(e) => e,
                Ok(_) => "could not start the stand-in host's tmux server".into(),
            });
        }
    }
    let tmux_path = crate::util::which(&tmux).unwrap_or_else(|| PathBuf::from(&tmux));
    let hosts_yaml = format!(
        "hosts:\n  - name: devbox\n    destination: devbox\n    dream: '{}'\n    tmux: '{}'\n    tmux_socket: '{far}'\n    pages: host\n",
        bin.join("dream").display(),
        tmux_path.display(),
    );
    let host = site::start()?;
    let wasm = wasm_example(app);
    let wasm_dir = wasm.clone().unwrap_or_default();
    let dreamer = |first: &[&std::ffi::OsStr]| {
        let mut c = Command::new(bin.join("dreamer"));
        for name in env_remove {
            c.env_remove(name);
        }
        if cfg!(target_os = "linux") {
            c.env("DREAMER_SMOKE_CAPTURE", &capture);
        }
        c.args(first)
            .env("DREAMER_SMOKE_WEB_SITE", &host)
            .env("DREAMER_SMOKE_WASM_APP", &wasm_dir)
            .args(["-L", &socket, "--tmux", &tmux])
            .env("DREAMER_RUNTIME_DIR", root.join("rt"))
            .env("DREAMER_STATE_DIR", root.join("st"))
            .env("DREAMER_DESKTOP_STATE_DIR", root.join("desktop"))
            .env("DREAMER_CONFIG_DIR", root.join("config"))
            .env("DREAMER_DATA_DIR", root.join("data"))
            .env(web_component::SYSTEM_DIRS_ENV, "")
            .env("DREAMER_FORBID_DEFAULT_TMUX", "1")
            // The daemon the first run starts serves them all, the run
            // in a host's window too: it reaches hosts only through the
            // stand-in.
            .env("DREAMER_SSH", &ssh)
            .env("DREAMER_TEST_BACKOFF_MS", "200");
        c
    };
    // Dreamer Web added at a first start, `how`, with the data directory
    // and desktop state named (each run's own but where one is the
    // previous run's on purpose). Only the `system` run is given a copy on
    // the "system": the one `later` added, in this private directory.
    let zip_url = format!("file://{}", zips.display());
    let nothing = root.join("nothing");
    let install = |how: &str, data: &str, desktop: &str| {
        let mut c = dreamer(&["--smoke-web-install".as_ref(), how.as_ref()]);
        c.env("DREAMER_DATA_DIR", root.join(data))
            .env("DREAMER_DESKTOP_STATE_DIR", root.join(desktop))
            .env(web_component::URL_ENV, &zip_url);
        if how == "system" {
            c.env(web_component::SYSTEM_DIRS_ENV, root.join("data-later/web"))
                .env(
                    web_component::URL_ENV,
                    format!("file://{}", nothing.display()),
                );
        }
        c
    };
    // Dreamer Web added at the first start, four ways; then the pages;
    // then the browser after a restart: a new desktop process on the same
    // profile. Each run once the one before it passed.
    let then = |before: std::io::Result<std::process::Output>, mut next: Command| match before {
        Ok(first) if first.status.success() => next.output().map(|again| {
            let mut stdout = first.stdout;
            stdout.extend(&again.stdout);
            std::process::Output { stdout, ..again }
        }),
        other => other,
    };
    let _ = std::fs::create_dir_all(&nothing);
    let result = then(
        install("offer", "data", "desktop").output(),
        install("later", "data-later", "desktop-later"),
    );
    let result = then(result, install("remembered", "data-again", "desktop-later"));
    let result = then(result, install("system", "data-system", "desktop-system"));
    // Dreamer updated since Dreamer Web was added: the data directory
    // holds another version's (its manifest is enough to be one), and the
    // desktop state is the one where "Later" was answered.
    let result = match result {
        Ok(r) if r.status.success() => {
            let web = root.join("data-stale/web");
            std::fs::create_dir_all(&web)
                .and_then(|()| {
                    std::fs::set_permissions(
                        root.join("data-stale"),
                        std::fs::Permissions::from_mode(0o700),
                    )
                })
                .and_then(|()| {
                    std::fs::write(
                        web.join(web_component::MANIFEST),
                        format!(
                            "{{\"cef\":\"1.0.0\",\"component\":\"dreamer-web\",\"target\":\"{}\",\"version\":\"0.0.1\"}}\n",
                            web_component::TARGET.unwrap_or_default()
                        ),
                    )
                })
                .and_then(|()| then(Ok(r), install("stale", "data-stale", "desktop-later")))
        }
        other => other,
    };
    let result = then(result, dreamer(&["--smoke-web".as_ref(), out.as_os_str()]));
    let result = then(result, dreamer(&["--smoke-web-restart".as_ref()]));
    // Pages through a host, in a window of the host's: its profile is
    // written only now, so the runs before have no host.
    let result = match result {
        Ok(r) if r.status.success() => std::fs::write(root.join("config/hosts.yaml"), &hosts_yaml)
            .and_then(|()| {
                let mut through = dreamer(&[
                    "--smoke-web-host".as_ref(),
                    "--host".as_ref(),
                    "devbox".as_ref(),
                ]);
                // Its window is a host's: kept apart, so the runs after
                // it open this machine's.
                through.env("DREAMER_DESKTOP_STATE_DIR", root.join("desktop-host"));
                then(Ok(r), through)
            }),
        other => other,
    };
    let _ = std::fs::remove_file(root.join("config/hosts.yaml"));
    // `web.color`, a run for each: Chromium takes it as it starts. The
    // configuration is written before each run starts.
    let color = |mode: &str| dreamer(&["--smoke-web-color".as_ref(), out.join(mode).as_os_str()]);
    let config = root.join("config/dreamer.yaml");
    let result = match result {
        Ok(r) if r.status.success() => with_color(&config, "srgb")
            .map_err(std::io::Error::other)
            .and_then(|()| then(Ok(r), color("srgb"))),
        other => other,
    };
    let result = match result {
        Ok(r) if r.status.success() => with_color(&config, "display")
            .map_err(std::io::Error::other)
            .and_then(|()| then(Ok(r), color("display"))),
        other => other,
    };
    for lock in ["rt/dreamerd.lock", "far/rt/dreamerd.lock"] {
        if let Some(pid) = std::fs::read_to_string(root.join(lock))
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
        {
            let _ = Command::new("kill").arg(pid.to_string()).status();
        }
    }
    for socket in [&socket, &far] {
        crate::util::stop_tmux_server(&tmux, socket);
    }
    // What the desktop said last, for a failure: its log goes with the
    // run's folder.
    let said: String = std::fs::read_to_string(root.join("st/dreamer.log"))
        .map(|log| {
            let lines: Vec<&str> = log.lines().collect();
            lines[lines.len().saturating_sub(12)..].join("\n")
        })
        .unwrap_or_default();
    let _ = std::fs::remove_dir_all(&root);
    let result = result.map_err(|e| format!("dreamer: {e}"))?;
    let mut lines: Vec<String> = String::from_utf8_lossy(&result.stdout)
        .lines()
        .map(str::to_owned)
        .collect();
    // Chromium has ended: it left no copy of the app's bundle in the
    // user's temporary folder, whether or not the window was drawn (the
    // first run starts Chromium before anything needs to be seen). Any it
    // did leave is removed.
    let left: Vec<PathBuf> = bundle_copies().difference(&copies).cloned().collect();
    for copy in &left {
        let _ = std::fs::remove_dir_all(copy);
    }
    match result.status.code() {
        Some(0 | 5) if !left.is_empty() => {
            return Err(format!(
                "the web smoke left {} cop{} of the app's bundle behind (removed): {}",
                left.len(),
                if left.len() == 1 { "y" } else { "ies" },
                left[0].display()
            ));
        }
        Some(0) => {}
        Some(5) => return Ok(Smoke::NotRun(lines.join("\n"))),
        _ => {
            return Err(format!(
                "web smoke failed ({}): {}\n{}\nthe desktop's log ended:\n{said}",
                result.status,
                lines.join("\n"),
                String::from_utf8_lossy(&result.stderr).trim()
            ));
        }
    }
    let checks =
        std::fs::read_to_string(out.join("checks.txt")).map_err(|e| format!("checks.txt: {e}"))?;
    let mut rows = checks.lines();
    let window_w = rows
        .next()
        .and_then(|l| l.strip_prefix("window "))
        .and_then(|l| l.split(' ').next()?.parse::<f64>().ok())
        .ok_or("checks.txt: no window size")?;
    let mut checked = std::collections::BTreeSet::new();
    for row in rows {
        let bad = || format!("checks.txt: `{row}`");
        let f: Vec<&str> = row.split(' ').collect();
        let [name, color, bound, share, x, y, w, h] = f[..] else {
            return Err(bad());
        };
        let color = u32::from_str_radix(color, 16).map_err(|_| bad())?;
        let num = |s: &str| s.parse::<f64>().map_err(|_| bad());
        let (limit, rect) = (num(share)?, (num(x)?, num(y)?, num(w)?, num(h)?));
        let path = out.join(name);
        let (got, main) = crate::scenes::share_in(&path, color, window_w, rect)?;
        let ok = match bound {
            "min" => got >= limit,
            "max" => got <= limit,
            _ => return Err(bad()),
        };
        lines.push(format!(
            "{}: #{color:06x} covers {:.1}% of {} {} {}x{} ({bound} {:.0}%; most common #{main:06x})",
            path.display(),
            got * 100.0,
            rect.0,
            rect.1,
            rect.2,
            rect.3,
            limit * 100.0
        ));
        if !ok {
            return Err(format!(
                "{}: #{color:06x} covers {:.1}% of {} {} {}x{}, against a {bound} of {:.0}%\n{}",
                path.display(),
                got * 100.0,
                rect.0,
                rect.1,
                rect.2,
                rect.3,
                limit * 100.0,
                lines.join("\n")
            ));
        }
        checked.insert(name.to_owned());
    }
    if let Some(missing) = CAPTURES.iter().find(|c| !checked.contains(**c)) {
        return Err(format!("the web smoke checked nothing in {missing}"));
    }
    let installs = counted(&lines, "install");
    if installs < INSTALL_CHECKS {
        return Err(format!(
            "the web smoke passed {installs} of {INSTALL_CHECKS} install checks\n{}",
            lines.join("\n")
        ));
    }
    let inputs = counted(&lines, "input");
    if inputs < INPUT_CHECKS {
        return Err(format!(
            "the web smoke passed {inputs} of {INPUT_CHECKS} input checks\n{}",
            lines.join("\n")
        ));
    }
    let prefixes = counted(&lines, "prefix");
    if prefixes < PREFIX_CHECKS {
        return Err(format!(
            "the web smoke passed {prefixes} of {PREFIX_CHECKS} checks of tmux's prefix\n{}",
            lines.join("\n")
        ));
    }
    let apps = counted(&lines, "app");
    if apps < APP_CHECKS {
        return Err(format!(
            "the web smoke passed {apps} of {APP_CHECKS} web app checks\n{}",
            lines.join("\n")
        ));
    }
    let browser = counted(&lines, "browser");
    if browser < BROWSER_CHECKS {
        return Err(format!(
            "the web smoke passed {browser} of {BROWSER_CHECKS} browser checks\n{}",
            lines.join("\n")
        ));
    }
    let through = counted(&lines, "host");
    if through < HOST_CHECKS {
        return Err(format!(
            "the web smoke passed {through} of {HOST_CHECKS} checks of pages through a host\n{}",
            lines.join("\n")
        ));
    }
    let colors = lines
        .iter()
        .filter(|l| l.starts_with("smoke: web color:"))
        .count();
    let colors_not_run = lines
        .iter()
        .filter(|l| l.starts_with("smoke: web color not run:"))
        .count();
    if colors + colors_not_run < COLOR_CHECKS || colors == 0 {
        return Err(format!(
            "the web smoke passed {colors} of {COLOR_CHECKS} color checks ({colors_not_run} not run)\n{}",
            lines.join("\n")
        ));
    }
    let inspect = counted(&lines, "inspect");
    if inspect < INSPECT_CHECKS {
        return Err(format!(
            "the web smoke passed {inspect} of {INSPECT_CHECKS} agent checks\n{}",
            lines.join("\n")
        ));
    }
    match &wasm {
        Ok(_) => {
            let passed = counted(&lines, "wasm");
            if passed < WASM_CHECKS {
                return Err(format!(
                    "the web smoke passed {passed} of {WASM_CHECKS} WebAssembly checks\n{}",
                    lines.join("\n")
                ));
            }
        }
        Err(e) => lines.push(format!("web wasm: not run: {e}")),
    }
    // What the agent typed reached the site, and its screenshot is the
    // form's page: its color nearly everywhere.
    let sent = site::sent();
    if sent.last().map(String::as_str) != Some(SENT_NAME) {
        return Err(format!(
            "the site got the form with {sent:?}, not {SENT_NAME:?}"
        ));
    }
    lines.push(format!(
        "web inspect: the site got the form with {SENT_NAME:?}"
    ));
    for (file, color) in [
        ("web-inspect.png", site::FORM),
        // The example web app's page is dark.
        ("app-page.png", 0x1e_1e_1e),
    ] {
        let path = out.join(file);
        let (w, h) = png_size(&path)?;
        let (got, main) = crate::scenes::share_in(
            &path,
            color,
            f64::from(w),
            (0.0, 0.0, f64::from(w), f64::from(h)),
        )?;
        let said = format!(
            "{}: {w}x{h}, #{color:06x} covers {:.1}% (most common #{main:06x})",
            path.display(),
            got * 100.0
        );
        if w < 200 || h < 100 || got < 0.5 {
            return Err(format!("{said}: not the page\n{}", lines.join("\n")));
        }
        lines.push(said);
    }
    Ok(Smoke::Passed(lines))
}

/// How many of the smoke's `group` checks are accounted for in its output:
/// each one passed is a `smoke: web GROUP:` line. On Linux a check that
/// cannot be made there is a `smoke: web GROUP not run:` line with its
/// reason, and counts too ([`checks`] reports them apart).
fn counted(lines: &[String], group: &str) -> usize {
    let passed = format!("smoke: web {group}:");
    let not_run = format!("smoke: web {group} not run:");
    lines
        .iter()
        .filter(|l| {
            l.starts_with(&passed) || (cfg!(target_os = "linux") && l.starts_with(&not_run))
        })
        .count()
}

/// One group of the web smoke's checks, as its output shows it.
pub struct Checks {
    pub name: &'static str,
    /// How many checks the group has; 0 when the smoke itself judges it.
    pub expected: usize,
    /// The lines of the checks that passed.
    pub passed: Vec<String>,
    /// The checks not run, each with its reason.
    pub not_run: Vec<String>,
}

impl Checks {
    /// Every check of the group passed, or was reported as not run.
    pub fn complete(&self) -> bool {
        self.passed.len() + self.not_run.len() >= self.expected.max(1)
    }
}

/// The web smoke's checks by group, from its output (the lines of a run
/// that passed, or the text of a failure): Dreamer Web added, the page
/// drawn where its pane is (the captures), input, tmux's prefix, the web app, the
/// browser, an agent's tools, WebAssembly, a page that ends or stops
/// responding, pages through a host, and `web.color`.
pub fn checks(output: &str) -> Vec<Checks> {
    const GROUPS: [(&str, &[&str], usize); 11] = [
        ("install", &["install"], INSTALL_CHECKS),
        ("page", &[], CAPTURES.len()),
        ("input", &["input"], INPUT_CHECKS),
        ("prefix", &["prefix"], PREFIX_CHECKS),
        ("app", &["app"], APP_CHECKS),
        ("browser", &["browser"], BROWSER_CHECKS),
        ("inspect", &["inspect"], INSPECT_CHECKS),
        ("wasm", &["wasm"], WASM_CHECKS),
        ("recovery", &["recovery", "load"], 0),
        ("host", &["host"], HOST_CHECKS),
        ("color", &["color"], COLOR_CHECKS),
    ];
    GROUPS
        .iter()
        .map(|(name, prefixes, expected)| {
            let mut group = Checks {
                name,
                expected: *expected,
                passed: Vec::new(),
                not_run: Vec::new(),
            };
            for line in output.lines() {
                // The captures are judged here, one line for each
                // rectangle looked at.
                if prefixes.is_empty() {
                    if line.contains(".png: #") && line.contains(" covers ") {
                        group.passed.push(line.to_owned());
                    }
                    continue;
                }
                for p in *prefixes {
                    let skipped = [
                        format!("smoke: web {p} not run: "),
                        format!("web {p}: not run: "),
                    ];
                    if let Some(why) = skipped.iter().find_map(|s| line.strip_prefix(s.as_str())) {
                        group.not_run.push(why.to_owned());
                    } else if line.starts_with(&format!("smoke: web {p}: ")) {
                        group.passed.push(line.to_owned());
                    }
                }
            }
            group
        })
        .collect()
}

/// The copies of Dreamer's bundle that Chromium has made in the user's
/// temporary folder (`<bundle id>.code_sign_clone/code_sign_clone.*`
/// beside the user's cache folder), each one start's.
fn bundle_copies() -> std::collections::BTreeSet<PathBuf> {
    let cache = Command::new("getconf")
        .arg("DARWIN_USER_CACHE_DIR")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default();
    let Some(temp) = Path::new(&cache).parent().map(|p| p.join("X")) else {
        return Default::default();
    };
    let dirs = |dir: &Path| -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .map(|entries| entries.flatten().map(|e| e.path()).collect())
            .unwrap_or_default()
    };
    dirs(&temp)
        .iter()
        .filter(|d| {
            d.file_name().is_some_and(|n| {
                let n = n.to_string_lossy();
                n.starts_with("dev.dreamer.") && n.ends_with(".code_sign_clone")
            })
        })
        .flat_map(|d| dirs(d))
        .collect()
}

/// A PNG file's width and height.
fn png_size(path: &Path) -> Result<(u32, u32), String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let reader = png::Decoder::new(std::io::BufReader::new(file))
        .read_info()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let info = reader.info();
    Ok((info.width, info.height))
}

/// The browser's test site, served on 127.0.0.1 for the web smoke only: a
/// page that counts its loads and has a link, a link that wants a new
/// window, a download, a slow download, and words to find; a second page;
/// a login that sets a session cookie; a page that says whether the cookie
/// came; and a form that records the names it is sent ([`site::sent`]).
pub mod site {
    use std::io::{BufRead, BufReader, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Duration;

    static LOADS: AtomicU32 = AtomicU32::new(0);
    /// The names the form was sent with, in order.
    static SENT: Mutex<Vec<String>> = Mutex::new(Vec::new());

    /// The form page's background.
    pub const FORM: u32 = 0x3f_a3_4d;

    /// What `/report.bin` holds; the smoke checks the file it saved
    /// (`DOWNLOAD_BODY` in `crates/app/src/workspace/smoke/web.rs`).
    const DOWNLOAD_BODY: &str = "dreamer web smoke: a saved download\n";

    /// `/slow.bin`'s length, which it never finishes sending: 64 KiB at
    /// once, then a little at a time for a minute, until the client goes.
    const SLOW_LENGTH: usize = 4 << 20;

    fn slow(stream: &TcpStream) {
        let mut out = stream;
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\n\
             Content-Disposition: attachment; filename=\"slow.bin\"\r\n\
             Content-Length: {SLOW_LENGTH}\r\nConnection: close\r\n\r\n"
        );
        if out.write_all(head.as_bytes()).is_err() || out.write_all(&[b's'; 64 << 10]).is_err() {
            return;
        }
        for _ in 0..600 {
            std::thread::sleep(Duration::from_millis(100));
            if out
                .write_all(&[b's'; 1024])
                .and_then(|()| out.flush())
                .is_err()
            {
                return;
            }
        }
    }

    /// The names the form was sent with so far.
    pub fn sent() -> Vec<String> {
        SENT.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// A form field's value as a query string carries it.
    fn unescape(v: &str) -> String {
        let b = v.as_bytes();
        let mut out = Vec::with_capacity(b.len());
        let mut i = 0;
        while i < b.len() {
            match b[i] {
                b'+' => out.push(b' '),
                b'%' => match v
                    .get(i + 1..i + 3)
                    .and_then(|h| u8::from_str_radix(h, 16).ok())
                {
                    Some(c) => {
                        out.push(c);
                        i += 2;
                    }
                    None => out.push(b'%'),
                },
                c => out.push(c),
            }
            i += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    fn page(title: &str, body: &str) -> String {
        format!(
            "<html><head><title>{title}</title></head>\
             <body style='margin:0;font:16px sans-serif;background:#fff'>{body}</body></html>"
        )
    }

    fn answer(stream: TcpStream) {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let mut reader = BufReader::new(&stream);
        let mut first = String::new();
        if reader.read_line(&mut first).is_err() {
            return;
        }
        let mut cookie = String::new();
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) if line.trim().is_empty() => break,
                Ok(_) => {
                    if let Some(v) = line
                        .split_once(':')
                        .filter(|(k, _)| k.eq_ignore_ascii_case("cookie"))
                    {
                        cookie = v.1.trim().to_owned();
                    }
                }
            }
        }
        let path = first.split(' ').nth(1).unwrap_or("/");
        let link = |id: &str, href: &str, extra: &str, text: &str| {
            format!(
                "<p><a id={id} href='{href}' {extra} style='display:inline-block;padding:8px 16px'>{text}</a></p>"
            )
        };
        let (status, headers, body) = match path {
            "/" => {
                let n = LOADS.fetch_add(1, Ordering::Relaxed) + 1;
                let body = [
                    link("next", "/b", "", "next"),
                    link("pop", "/c", "target=_blank", "new window"),
                    link("dl", "/report.bin", "", "download"),
                    link("slow", "/slow.bin", "", "slow download"),
                    "<p>a needle, and another needle</p>".to_owned(),
                ]
                .concat();
                (
                    "200 OK",
                    String::new(),
                    page(&format!("browser a {n}"), &body),
                )
            }
            "/b" => ("200 OK", String::new(), page("browser b", "<p>b</p>")),
            "/c" => ("200 OK", String::new(), page("browser c", "<p>c</p>")),
            "/report.bin" => (
                "200 OK",
                "Content-Type: application/octet-stream\r\n\
                 Content-Disposition: attachment; filename=\"report.bin\"\r\n"
                    .to_owned(),
                DOWNLOAD_BODY.to_owned(),
            ),
            "/slow.bin" => return slow(&stream),
            // A session cookie: no expiry, so it survives a restart only
            // because the browser's profile keeps session cookies.
            "/login" => (
                "200 OK",
                "Set-Cookie: dreamer_smoke=in; Path=/; HttpOnly\r\n".to_owned(),
                page("logged in", "<p>logged in</p>"),
            ),
            // A form for an agent to fill and submit (`web.type`), on a
            // known color for its screenshot.
            "/form" => (
                "200 OK",
                String::new(),
                page(
                    "form",
                    &format!(
                        "<div style='background:#{FORM:06x};min-height:100vh;padding:24px'>\
                         <form action='/sent'><label>Your name <input name=name></label> \
                         <button>Send</button></form></div>"
                    ),
                ),
            ),
            p if p.starts_with("/sent?") => {
                let name = p
                    .split_once("name=")
                    .map(|(_, v)| unescape(v.split('&').next().unwrap_or("")))
                    .unwrap_or_default();
                if let Ok(mut s) = SENT.lock() {
                    s.push(name.clone());
                }
                // Shown without markup: letters, digits, and spaces.
                let shown: String = name
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || *c == ' ')
                    .collect();
                (
                    "200 OK",
                    String::new(),
                    page(
                        &format!("sent {shown}"),
                        &format!("<p>sent {shown}</p><p><a id=again href='/form'>again</a></p>"),
                    ),
                )
            }
            "/who" => {
                let who = if cookie.contains("dreamer_smoke=in") {
                    "in"
                } else {
                    "out"
                };
                ("200 OK", String::new(), page(&format!("who {who}"), who))
            }
            _ => ("404 Not Found", String::new(), "not found".to_owned()),
        };
        let mut out = &stream;
        let _ = write!(
            out,
            "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
    }

    /// Serve the site on a free port of 127.0.0.1, for as long as the
    /// process runs; its origin.
    pub fn start() -> Result<String, String> {
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                std::thread::spawn(move || answer(stream));
            }
        });
        Ok(format!("127.0.0.1:{port}"))
    }
}
