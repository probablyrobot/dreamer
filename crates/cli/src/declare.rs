//! Writing a collector's or a filter's definition to the configuration
//! directory and declaring it in `startup.yaml` (`dream collect save`,
//! `dream filters save`), and checking those files (`dream config
//! check`).

use workspace_config::startup::{self, Defined, Kind};

/// A definition as the YAML a person would write: what is off or empty
/// is left out. It reads back as exactly `v`.
pub fn yaml<T>(v: &T) -> Result<String, String>
where
    T: serde::Serialize + serde::de::DeserializeOwned + PartialEq,
{
    use serde_norway::Value;
    // Off, empty, and an enum left at its first value read back as the
    // same thing when they are not written.
    fn prune(v: &mut Value) {
        match v {
            Value::Mapping(m) => {
                m.retain(|_, x| match x {
                    Value::Null | Value::Bool(false) => false,
                    Value::Sequence(s) => !s.is_empty(),
                    Value::String(s) => s != "unspecified",
                    _ => true,
                });
                m.values_mut().for_each(prune);
            }
            Value::Sequence(s) => s.iter_mut().for_each(prune),
            _ => {}
        }
    }
    let whole = serde_norway::to_value(v).map_err(|e| e.to_string())?;
    let mut short = whole.clone();
    prune(&mut short);
    let text = serde_norway::to_string(&short).map_err(|e| e.to_string())?;
    if startup::definition::<T>(&text).is_ok_and(|back| back == *v) {
        return Ok(text);
    }
    serde_norway::to_string(&whole).map_err(|e| e.to_string())
}

/// Write `definition` to `<key>/<name>.yaml` in the configuration
/// directory and declare that file in `startup.yaml`. Never over a file
/// that says something else.
pub fn save(key: &str, name: &str, definition: &str) -> Result<(), String> {
    let dir = workspace_config::config_dir()
        .ok_or("cannot determine the configuration directory (HOME unset)")?;
    let entry = format!("{key}/{name}.yaml");
    let file = dir.join(&entry);
    match std::fs::read_to_string(&file) {
        Ok(there) if there == definition => {}
        Ok(_) => {
            return Err(format!(
                "{} exists and is not this definition; move it away first",
                file.display()
            ));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("{}: {e}", file.display())),
    }
    let listed = startup::path(&dir);
    let now = match std::fs::read_to_string(&listed) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", listed.display())),
    };
    let next = startup::with_declared(&now, key, &entry)?;
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    app_registry::write_atomic(&file, definition.as_bytes())?;
    app_registry::write_atomic(&listed, next.as_bytes())?;
    println!("wrote {}", file.display());
    println!(
        "declared it in {}: the daemon starts `{name}` by itself from now on",
        listed.display()
    );
    Ok(())
}

/// Whether a declared file's text is a definition of its kind, for
/// `dream config check`.
pub fn defined(kind: Kind, text: &str) -> Result<Defined, String> {
    match kind {
        Kind::Collector => {
            let spec: api::CollectorSpec = startup::definition(text)?;
            if spec.name.is_empty() {
                return Err("needs a name".into());
            }
            Ok(Defined {
                panes: spec
                    .from
                    .as_ref()
                    .is_some_and(|f| !f.panes.is_empty() || f.window.is_some()),
                name: spec.name,
            })
        }
        Kind::Filter => {
            let spec: api::FilterSpec = startup::definition(text)?;
            if spec.name.is_empty() {
                return Err("needs a name".into());
            }
            Ok(Defined {
                panes: !spec.panes.is_empty()
                    || spec.input.is_some()
                    || spec.grant.as_ref().is_some_and(|g| !g.panes.is_empty()),
                name: spec.name,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_definition_reads_back_as_it_was() {
        let spec = api::FilterSpec {
            name: "errors".into(),
            every_pane: true,
            pattern: "error: (.+)".into(),
            topic: Some("build.errors".into()),
            per_second: Some(0),
            grant: Some(api::ScriptGrant {
                methods: vec!["taps.subscribe".into(), "messages.publish".into()],
                all_panes: true,
                ..api::ScriptGrant::default()
            }),
            ..api::FilterSpec::default()
        };
        let text = yaml(&spec).expect("yaml");
        assert!(!text.contains("literal"), "{text}");
        assert!(!text.contains("panes: []"), "{text}");
        assert!(text.contains("per_second: 0"), "{text}");
        let back: api::FilterSpec = startup::definition(&text).expect("reads");
        assert_eq!(back, spec);
        assert_eq!(
            defined(Kind::Filter, &text),
            Ok(Defined {
                name: "errors".into(),
                panes: false
            })
        );
    }
}
