//! `dream app build`: make what a package's `[build]` names, with the
//! builder Dreamer knows by that name. The one builder so far is
//! `rust-wasm`: the package's Rust crate compiled for
//! `wasm32-unknown-unknown` and bound to JavaScript with `wasm-bindgen`,
//! into a folder under `web/` that the package's pages import.
//!
//! Nothing is downloaded or installed here beyond what `cargo build` does
//! for the crate's own dependencies: a missing target or tool is named
//! with the command that adds it.
//!
//! What was built is recorded beside it (`dreamer-build.json`: a digest of
//! the crate's sources), so `check`, `pack` and `install` can say when the
//! built files are not the sources' any more, wherever the package's files
//! came from (a clone has no meaningful file times).

use std::path::{Path, PathBuf};
use std::process::Command;

pub const USAGE: &str = "usage: dream app build PATH [--json]";

/// The record of a build, in the built folder.
pub const RECORD: &str = "dreamer-build.json";

/// The target a `rust-wasm` crate is compiled for.
const TARGET: &str = "wasm32-unknown-unknown";

/// A package's `[build]`, read from its manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Build {
    builder: String,
    /// The crate's folder.
    krate: PathBuf,
    /// The built folder, and how the manifest names it.
    out: PathBuf,
    out_name: String,
}

/// The `[build]` of the package whose manifest is `manifest`; `None`
/// without one.
fn declared(manifest: &Path) -> Result<Option<Build>, String> {
    let text =
        std::fs::read_to_string(manifest).map_err(|e| format!("{}: {e}", manifest.display()))?;
    let m = app_model::manifest::Manifest::parse(&text).map_err(|e| e.join("\n"))?;
    let dir = manifest.parent().unwrap_or(Path::new("."));
    Ok(m.build.map(|b| Build {
        builder: b.builder,
        krate: dir.join(&b.krate),
        out: dir.join(&b.out),
        out_name: b.out,
    }))
}

/// The crate's sources, in a fixed order: its manifest, its lock file,
/// its build script, its toolchain and cargo configuration files, and
/// everything under `src/`.
fn sources(krate: &Path) -> Result<Vec<PathBuf>, String> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
        let fail = |e: std::io::Error| format!("{}: {e}", dir.display());
        for entry in std::fs::read_dir(dir).map_err(fail)? {
            let path = entry.map_err(fail)?.path();
            if path.is_dir() {
                walk(&path, out)?;
            } else {
                out.push(path);
            }
        }
        Ok(())
    }
    let mut found = Vec::new();
    for name in [
        "Cargo.toml",
        "Cargo.lock",
        "build.rs",
        // What changes how cargo builds the crate.
        "rust-toolchain.toml",
        "rust-toolchain",
        ".cargo/config.toml",
    ] {
        let file = krate.join(name);
        if file.is_file() {
            found.push(file);
        }
    }
    let src = krate.join("src");
    if src.is_dir() {
        walk(&src, &mut found)?;
    }
    found.sort();
    Ok(found)
}

/// A digest of the crate's sources: each file's path in the crate and its
/// bytes.
fn digest(krate: &Path) -> Result<String, String> {
    let mut all = Vec::new();
    for file in sources(krate)? {
        let rel = file.strip_prefix(krate).unwrap_or(&file);
        let bytes = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        all.extend(rel.to_string_lossy().replace('\\', "/").as_bytes());
        all.push(0);
        all.extend((bytes.len() as u64).to_le_bytes());
        all.extend(bytes);
    }
    Ok(app_package::sha256_hex(&all))
}

/// Whether the package's built files are its sources': `Ok` without a
/// `[build]`, or when the record beside the built files has the sources'
/// digest. Otherwise what is wrong with them.
pub(crate) fn built(manifest: &Path) -> Result<(), String> {
    let Some(b) = declared(manifest)? else {
        return Ok(());
    };
    let record = b.out.join(RECORD);
    let Ok(text) = std::fs::read_to_string(&record) else {
        return Err(format!("build: {} is not built yet", b.out_name));
    };
    let built: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", record.display()))?;
    if !b.krate.join("Cargo.toml").is_file() {
        // A package that came without its sources: what was built is all
        // there is to go by.
        return Ok(());
    }
    if built["sources"].as_str() != Some(digest(&b.krate)?.as_str()) {
        return Err(format!(
            "build: {} was built from other sources than the crate has now",
            b.out_name
        ));
    }
    Ok(())
}

/// [`built`], for the package in a folder of the user's: what is wrong,
/// and the command that builds it.
pub(crate) fn fresh(manifest: &Path) -> Result<(), String> {
    let dir = manifest.parent().unwrap_or(Path::new(".")).display();
    built(manifest).map_err(|why| format!("{why}; run `dream app build {dir}`"))
}

/// Where the bridge's Rust module goes in the package whose manifest is
/// `manifest`: `src/dreamer.rs` in the crate a `rust-wasm` build names.
/// `None` for a package that builds no crate.
pub(crate) fn bridge_module(manifest: &Path) -> Result<Option<PathBuf>, String> {
    Ok(declared(manifest)?
        .filter(|b| b.builder == "rust-wasm")
        .map(|b| b.krate.join("src").join("dreamer.rs")))
}

/// The crate's library name as cargo writes its `.wasm`: `[lib] name`, or
/// the package's name, with `_` for `-`.
fn lib_name(krate: &Path) -> Result<String, String> {
    let file = krate.join("Cargo.toml");
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let toml: toml::Value =
        toml::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
    let name = toml
        .get("lib")
        .and_then(|l| l.get("name"))
        .or_else(|| toml.get("package").and_then(|p| p.get("name")))
        .and_then(toml::Value::as_str)
        .ok_or_else(|| format!("{}: no package name", file.display()))?;
    let cdylib = toml
        .get("lib")
        .and_then(|l| l.get("crate-type"))
        .and_then(toml::Value::as_array)
        .is_some_and(|t| t.iter().any(|k| k.as_str() == Some("cdylib")));
    if !cdylib {
        return Err(format!(
            "{}: a crate built for a page is a cdylib; add\n[lib]\ncrate-type = [\"cdylib\"]",
            file.display()
        ));
    }
    Ok(name.replace('-', "_"))
}

/// The version of `wasm-bindgen` the crate was resolved to, from its lock
/// file: the tool that writes the bindings must be exactly that one.
fn bindgen_wanted(lock: &str) -> Option<String> {
    let toml: toml::Value = toml::from_str(lock).ok()?;
    toml.get("package")?
        .as_array()?
        .iter()
        .find(|p| p.get("name").and_then(toml::Value::as_str) == Some("wasm-bindgen"))?
        .get("version")?
        .as_str()
        .map(str::to_owned)
}

/// The `wasm-bindgen` to run: `DREAMER_WASM_BINDGEN`, else the one on
/// `PATH`.
fn bindgen() -> PathBuf {
    std::env::var_os("DREAMER_WASM_BINDGEN")
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from("wasm-bindgen"), PathBuf::from)
}

/// The version a `wasm-bindgen --version` line names (`wasm-bindgen
/// 0.2.130`, perhaps with a commit after it).
fn bindgen_version(line: &str) -> Option<&str> {
    let mut words = line.split_whitespace();
    (words.next()? == "wasm-bindgen").then(|| words.next())?
}

fn installed_bindgen() -> Option<String> {
    let out = Command::new(bindgen()).arg("--version").output().ok()?;
    bindgen_version(String::from_utf8_lossy(&out.stdout).trim()).map(str::to_owned)
}

/// Whether the toolchain cargo uses in `krate` has the wasm target.
fn has_target(krate: &Path) -> bool {
    Command::new("rustc")
        .current_dir(krate)
        .args(["--print", "target-libdir", "--target", TARGET])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .is_some_and(|o| Path::new(String::from_utf8_lossy(&o.stdout).trim()).is_dir())
}

/// What a build made.
struct Built {
    name: String,
    wasm: PathBuf,
    bytes: u64,
    bindgen: String,
}

fn rust_wasm(b: &Build) -> Result<Built, String> {
    if !b.krate.join("Cargo.toml").is_file() {
        return Err(format!(
            "build.crate: {} has no Cargo.toml",
            b.krate.display()
        ));
    }
    let name = lib_name(&b.krate)?;
    if !has_target(&b.krate) {
        return Err(format!(
            "the Rust target {TARGET} is not installed for the toolchain this crate builds with; \
             add it with `rustup target add {TARGET}` (run in {})",
            b.krate.display()
        ));
    }
    let locked = b.krate.join("Cargo.lock").is_file();
    let mut cargo = Command::new("cargo");
    cargo
        .current_dir(&b.krate)
        .args(["build", "--release", "--target", TARGET]);
    if locked {
        cargo.arg("--locked");
    }
    let status = cargo.status().map_err(|e| format!("cargo: {e}"))?;
    if !status.success() {
        return Err(format!("cargo build failed ({status})"));
    }
    let lock = std::fs::read_to_string(b.krate.join("Cargo.lock")).unwrap_or_default();
    let wanted = bindgen_wanted(&lock).ok_or(
        "the crate does not depend on wasm-bindgen, which makes the bindings a page imports; \
         add `wasm-bindgen = \"0.2\"` to its dependencies",
    )?;
    let install = format!("cargo install wasm-bindgen-cli --version {wanted} --locked");
    match installed_bindgen() {
        Some(have) if have == wanted => {}
        Some(have) => {
            return Err(format!(
                "wasm-bindgen {have} is installed, and the crate uses {wanted}: the two must be the same version; \
                 install it with `{install}`"
            ));
        }
        None => {
            return Err(format!(
                "wasm-bindgen is not installed (looked for `{}`); install it with `{install}`",
                bindgen().display()
            ));
        }
    }
    // cargo's target directory may be elsewhere (CARGO_TARGET_DIR, a
    // config file): ask it.
    let meta = Command::new("cargo")
        .current_dir(&b.krate)
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .output()
        .map_err(|e| format!("cargo metadata: {e}"))?;
    let target_dir = serde_json::from_slice::<serde_json::Value>(&meta.stdout)
        .ok()
        .and_then(|v| v["target_directory"].as_str().map(PathBuf::from))
        .unwrap_or_else(|| b.krate.join("target"));
    let wasm = target_dir
        .join(TARGET)
        .join("release")
        .join(format!("{name}.wasm"));
    if !wasm.is_file() {
        return Err(format!("cargo did not write {}", wasm.display()));
    }
    // Into a folder beside the built one, which it then replaces: a
    // failed run leaves the last build as it was.
    let fresh = b.out.with_extension("new");
    let _ = std::fs::remove_dir_all(&fresh);
    let status = Command::new(bindgen())
        .args(["--target", "web", "--out-dir"])
        .arg(&fresh)
        .arg(&wasm)
        .status()
        .map_err(|e| format!("wasm-bindgen: {e}"))?;
    if !status.success() {
        let _ = std::fs::remove_dir_all(&fresh);
        return Err(format!("wasm-bindgen failed ({status})"));
    }
    let record = serde_json::json!({
        "builder": b.builder,
        "crate": name,
        "sources": digest(&b.krate)?,
        "wasm_bindgen": wanted,
    });
    let fail = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    std::fs::write(fresh.join(RECORD), format!("{record:#}\n"))
        .map_err(|e| fail(&fresh.join(RECORD), e))?;
    let _ = std::fs::remove_dir_all(&b.out);
    if let Some(parent) = b.out.parent() {
        std::fs::create_dir_all(parent).map_err(|e| fail(parent, e))?;
    }
    std::fs::rename(&fresh, &b.out).map_err(|e| fail(&b.out, e))?;
    let built = b.out.join(format!("{name}_bg.wasm"));
    let bytes = std::fs::metadata(&built).map(|m| m.len()).unwrap_or(0);
    Ok(Built {
        name,
        wasm: built,
        bytes,
        bindgen: wanted,
    })
}

/// `dream app build PATH [--json]`.
pub fn build(args: &[String]) -> Result<(), String> {
    let (path, json) = match args {
        [p] if !p.starts_with('-') => (p, false),
        [p, j] if j == "--json" && !p.starts_with('-') => (p, true),
        _ => return Err(USAGE.into()),
    };
    let m = crate::build::manifest(path);
    let Some(b) = declared(&m)? else {
        return Err(format!(
            "{} has no [build]: there is nothing to build (a script app's app.ts is built by `dream app check`)",
            m.display()
        ));
    };
    let built = match b.builder.as_str() {
        "rust-wasm" => rust_wasm(&b)?,
        other => return Err(format!("build.builder: `{other}` is not a builder")),
    };
    if json {
        println!(
            "{}",
            serde_json::json!({
                "ok": true,
                "builder": b.builder,
                "out": b.out_name,
                "wasm": built.wasm,
                "bytes": built.bytes,
                "wasm_bindgen": built.bindgen,
            })
        );
    } else {
        println!(
            "built {name} with wasm-bindgen {bindgen}: {wasm} ({bytes} bytes)\n\
             a page in web/ imports it: import init from \"./{rel}/{name}.js\"",
            name = built.name,
            bindgen = built.bindgen,
            wasm = built.wasm.display(),
            bytes = built.bytes,
            rel = b.out_name.trim_start_matches("web/"),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package(root: &Path, build: &str) -> PathBuf {
        let m = root.join("app.toml");
        std::fs::write(
            &m,
            format!(
                "schema_version = 2\nid = \"test.page\"\nversion = \"0.1.0\"\ntitle = \"Page\"\n[web]\n{build}"
            ),
        )
        .expect("manifest");
        std::fs::create_dir_all(root.join("wasm/src")).expect("crate");
        std::fs::write(
            root.join("wasm/Cargo.toml"),
            "[package]\nname = \"my-page\"\nversion = \"0.1.0\"\n[lib]\ncrate-type = [\"cdylib\"]\n",
        )
        .expect("Cargo.toml");
        std::fs::write(root.join("wasm/src/lib.rs"), "// one\n").expect("lib.rs");
        m
    }

    #[test]
    fn built_files_are_the_sources_until_a_source_changes() {
        let root = std::env::temp_dir().join(format!("dreamer-wasm-fresh-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("root");

        // No [build]: nothing to be stale.
        let m = package(&root, "");
        assert_eq!(fresh(&m), Ok(()));

        let m = package(&root, "[build]\nbuilder = \"rust-wasm\"\n");
        let not_built = fresh(&m).expect_err("not built");
        assert!(
            not_built.starts_with("build: web/pkg is not built yet; run `dream app build "),
            "{not_built}"
        );

        // As a build leaves it.
        let out = root.join("web/pkg");
        std::fs::create_dir_all(&out).expect("out");
        let record = serde_json::json!({ "sources": digest(&root.join("wasm")).expect("digest") });
        std::fs::write(out.join(RECORD), record.to_string()).expect("record");
        assert_eq!(fresh(&m), Ok(()));

        // A source changed, whatever the files' times say.
        std::fs::write(root.join("wasm/src/lib.rs"), "// two\n").expect("lib.rs");
        let stale = fresh(&m).expect_err("stale");
        assert!(
            stale.starts_with("build: web/pkg was built from other sources than the crate has now"),
            "{stale}"
        );

        // A package that came built, without its crate, is taken as it is.
        std::fs::remove_dir_all(root.join("wasm")).expect("remove");
        assert_eq!(fresh(&m), Ok(()));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_crate_names_its_wasm_and_the_bindgen_it_needs() {
        let root = std::env::temp_dir().join(format!("dreamer-wasm-name-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("root");
        package(&root, "");
        assert_eq!(lib_name(&root.join("wasm")).as_deref(), Ok("my_page"));
        std::fs::write(
            root.join("wasm/Cargo.toml"),
            "[package]\nname = \"my-page\"\nversion = \"0.1.0\"\n",
        )
        .expect("Cargo.toml");
        assert!(
            lib_name(&root.join("wasm"))
                .expect_err("not a cdylib")
                .contains("a crate built for a page is a cdylib")
        );
        let _ = std::fs::remove_dir_all(&root);

        let lock = "version = 4\n\n[[package]]\nname = \"js-sys\"\nversion = \"0.3.107\"\n\n\
                    [[package]]\nname = \"wasm-bindgen\"\nversion = \"0.2.130\"\n";
        assert_eq!(bindgen_wanted(lock).as_deref(), Some("0.2.130"));
        assert_eq!(bindgen_wanted("version = 4\n"), None);
        assert_eq!(bindgen_version("wasm-bindgen 0.2.130"), Some("0.2.130"));
        assert_eq!(
            bindgen_version("wasm-bindgen 0.2.130 (abc 2026-01-01)"),
            Some("0.2.130")
        );
        assert_eq!(bindgen_version("something else"), None);
    }
}
