//! The bridge for a page written in Rust: `dreamer.rs`, a module a crate
//! built to WebAssembly includes. It has the API's records as plain serde
//! types and one async function per method, each a call of
//! `window.dreamer.call`. `dream app types DIR` writes it into the crate
//! of a package built with `rust-wasm`.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::schema::{Field, Kind, MethodDef, Schema, camel};

/// Rust's keywords: a method or a group named as one is written raw.
const KEYWORDS: [&str; 40] = [
    "as", "async", "await", "break", "const", "continue", "dyn", "else", "enum", "extern", "false",
    "fn", "for", "gen", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub",
    "ref", "return", "static", "struct", "trait", "true", "try", "type", "unsafe", "use", "where",
    "while", "abstract", "become", "final", "override",
];

/// Names that cannot be written raw.
const NEVER_RAW: [&str; 4] = ["self", "super", "crate", "Self"];

fn ident(name: &str) -> String {
    if NEVER_RAW.contains(&name) {
        format!("{name}_")
    } else if KEYWORDS.contains(&name) {
        format!("r#{name}")
    } else {
        name.to_owned()
    }
}

fn doc(o: &mut String, indent: &str, doc: Option<&str>) {
    if let Some(d) = doc {
        for line in d.lines() {
            let _ = writeln!(o, "{indent}/// {line}");
        }
    }
}

const HEAD: &str = r#"
#![allow(dead_code, clippy::all, clippy::pedantic)]

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use wasm_bindgen::JsCast as _;
use wasm_bindgen::JsValue;

/// A refused or failed call: the API's error `code` and `message`. An
/// error made in the page (no bridge, or a result that is not the
/// method's record) has the code 0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub code: i32,
    pub message: String,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.message, self.code)
    }
}

impl std::error::Error for Error {}

impl From<Error> for JsValue {
    fn from(e: Error) -> JsValue {
        js_sys::Error::new(&e.to_string()).into()
    }
}

fn here(message: impl Into<String>) -> Error {
    Error {
        code: 0,
        message: message.into(),
    }
}

/// What the bridge rejected a call with.
fn refused(e: &JsValue) -> Error {
    let field = |name: &str| js_sys::Reflect::get(e, &name.into()).ok();
    Error {
        code: field("code").and_then(|c| c.as_f64()).unwrap_or(0.0) as i32,
        message: field("message")
            .and_then(|m| m.as_string())
            .or_else(|| e.as_string())
            .unwrap_or_else(|| "the call failed".into()),
    }
}

/// Whether this page has the bridge: it is an app's page, on the app's
/// origin, in Dreamer.
pub fn available() -> bool {
    js_sys::Reflect::get(&js_sys::global(), &"dreamer".into()).is_ok_and(|b| b.is_object())
}

/// Call one API method by name through `window.dreamer.call`, as the app,
/// under its grant. The functions below do this with each method's own
/// records.
pub async fn call<P: Serialize, R: DeserializeOwned>(method: &str, params: &P) -> Result<R, Error> {
    let text = serde_json::to_string(params).map_err(|e| here(format!("{method}: {e}")))?;
    let params = js_sys::JSON::parse(&text)
        .map_err(|_| here(format!("{method}: the parameters are not JSON")))?;
    let bridge = js_sys::Reflect::get(&js_sys::global(), &"dreamer".into())
        .ok()
        .filter(JsValue::is_object)
        .ok_or_else(|| here("this page has no bridge (window.dreamer): open it as an app's page in Dreamer"))?;
    let function: js_sys::Function = js_sys::Reflect::get(&bridge, &"call".into())
        .ok()
        .and_then(|f| f.dyn_into().ok())
        .ok_or_else(|| here("window.dreamer.call is not a function"))?;
    let promise: js_sys::Promise = function
        .call2(&bridge, &method.into(), &params)
        .map_err(|e| refused(&e))?
        .dyn_into()
        .map_err(|_| here("window.dreamer.call did not return a promise"))?;
    let result = wasm_bindgen_futures::JsFuture::from(promise)
        .await
        .map_err(|e| refused(&e))?;
    let text = js_sys::JSON::stringify(&result)
        .ok()
        .and_then(|s| s.as_string())
        .unwrap_or_else(|| "null".into());
    serde_json::from_str(&text).map_err(|e| here(format!("{method}: {e}")))
}

"#;

fn scalar(ty: &str) -> &str {
    match ty {
        "string" | "bytes" => "String",
        other => other,
    }
}

fn field(o: &mut String, s: &Schema, f: &Field) {
    let kind = s.kind(&f.ty).unwrap_or(Kind::Scalar);
    let note = (f.ty == "bytes").then_some("Bytes, as base64.");
    match (f.doc.as_deref(), note) {
        (Some(d), Some(n)) => doc(o, "    ", Some(&format!("{d}\n{n}"))),
        (d, n) => doc(o, "    ", d.or(n)),
    }
    let base = scalar(&f.ty);
    let ty = if f.repeated {
        format!("Vec<{base}>")
    } else if f.optional || kind == Kind::Message {
        o.push_str("    #[serde(skip_serializing_if = \"Option::is_none\")]\n");
        format!("Option<{base}>")
    } else {
        base.to_owned()
    };
    let _ = writeln!(o, "    pub {}: {ty},", ident(&f.name));
}

/// The name of a message's oneof as a type: `ActionKind`.
fn oneof_type(s: &Schema, message: &str, name: &str) -> String {
    let wanted = format!("{message}{}", camel(name));
    if s.kind(&wanted).is_some() {
        format!("{wanted}Oneof")
    } else {
        wanted
    }
}

/// The methods as a tree of modules: `agent.sessions.create` is
/// `agent::sessions::create`.
#[derive(Default)]
struct Tree<'a> {
    groups: BTreeMap<&'a str, Tree<'a>>,
    methods: Vec<&'a MethodDef>,
}

fn render(o: &mut String, t: &Tree<'_>, depth: usize) {
    let indent = "    ".repeat(depth);
    let up = "super::".repeat(depth);
    for m in &t.methods {
        doc(o, &indent, m.doc.as_deref());
        let name = m.method.rsplit('.').next().unwrap_or(&m.method);
        let _ = writeln!(
            o,
            "{indent}pub async fn {}(params: &{up}{}) -> Result<{up}{}, {up}Error> {{\n\
             {indent}    {up}call(\"{}\", params).await\n{indent}}}\n",
            ident(name),
            m.params,
            m.result,
            m.method
        );
    }
    for (name, g) in &t.groups {
        let _ = writeln!(o, "{indent}pub mod {} {{", ident(name));
        render(o, g, depth + 1);
        let _ = writeln!(o, "{indent}}}\n");
    }
}

pub fn generate(s: &Schema) -> String {
    let mut o = String::new();
    let _ = writeln!(
        o,
        "// @generated by tools/api-gen from crates/api/schema/api.yaml. Do not edit.\n\
         // Dreamer API {}.{} ({}) for a page written in Rust and built to WebAssembly:\n\
         // the API's records, and one async function per method, each a call of the\n\
         // page's bridge (`window.dreamer.call`). Write it into a package's crate with\n\
         // `dream app types DIR`, and add `mod dreamer;` to the crate. It needs these\n\
         // in the crate's dependencies: wasm-bindgen, wasm-bindgen-futures, js-sys,\n\
         // serde (with `derive`) and serde_json.\n\
         //\n\
         // JSON: enums by name, bytes as base64, 64-bit numbers as numbers. A\n\
         // parameter left at its default is the method's default. Only the methods\n\
         // the app's capabilities allow are answered; the others are refused.",
        s.version.major, s.version.minor, s.package
    );
    o.push_str(HEAD);
    let _ = writeln!(
        o,
        "/// The API version these records are of.\npub const API_VERSION: (u32, u32) = ({}, {});\n",
        s.version.major, s.version.minor
    );

    for (name, t) in s.enums() {
        doc(&mut o, "", t.doc.as_deref());
        o.push_str(
            "#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]\n",
        );
        let _ = writeln!(o, "pub enum {name} {{");
        let first = t
            .values
            .iter()
            .find(|v| v.n == 0)
            .or(t.values.first())
            .map(|v| v.name.as_str());
        // A value a newer daemon names and these records do not know.
        let other = t.values.iter().any(|v| v.name == "unknown");
        for v in &t.values {
            doc(&mut o, "    ", v.doc.as_deref());
            if Some(v.name.as_str()) == first {
                o.push_str("    #[default]\n");
            }
            let _ = writeln!(o, "    #[serde(rename = \"{}\")]", v.name);
            if other && v.name == "unknown" {
                o.push_str("    #[serde(other)]\n");
            }
            let _ = writeln!(o, "    {},", camel(&v.name));
        }
        if !other {
            o.push_str(
                "    /// A value these records do not know: a newer Dreamer's.\n    \
                 #[serde(other)]\n    Unknown,\n",
            );
        }
        o.push_str("}\n\n");
    }

    for (name, t) in s.messages() {
        doc(&mut o, "", t.doc.as_deref());
        o.push_str(
            "#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]\n#[serde(default)]\n",
        );
        let _ = writeln!(o, "pub struct {name} {{");
        for f in &t.fields {
            field(&mut o, s, f);
        }
        if let Some(of) = &t.oneof {
            let _ = writeln!(
                o,
                "    /// At most one of these.\n    \
                 #[serde(skip_serializing_if = \"Option::is_none\")]\n    \
                 pub {}: Option<{}>,",
                ident(&of.name),
                oneof_type(s, name, &of.name)
            );
        }
        o.push_str("}\n\n");
        if let Some(of) = &t.oneof {
            let _ = writeln!(
                o,
                "#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]\npub enum {} {{",
                oneof_type(s, name, &of.name)
            );
            for v in &of.variants {
                doc(&mut o, "    ", v.doc.as_deref());
                let _ = writeln!(
                    o,
                    "    #[serde(rename = \"{}\")]\n    {}({}),",
                    v.name,
                    camel(&v.name),
                    v.ty
                );
            }
            o.push_str("}\n\n");
        }
    }

    let mut root = Tree::default();
    for m in &s.methods {
        let parts: Vec<&str> = m.method.split('.').collect();
        let mut t = &mut root;
        for p in &parts[..parts.len() - 1] {
            t = t.groups.entry(p).or_default();
        }
        t.methods.push(m);
    }
    render(&mut o, &root, 0);
    o
}
