//! Generates the IR types from the canonical `schemas/graft-ir.v2.json` with typify
//! (REQ-IR-01, task 1). Never hand-copy the schema.
//!
//! typify cannot express `if/then/else`. Those conditionals are stripped from the
//! copy used for type generation only; `src/validate.rs` enforces them at runtime
//! and a differential test checks that validator against the untouched schema.

use std::path::PathBuf;

use serde_json::Value;

fn strip_conditionals(v: &mut Value) {
    match v {
        Value::Object(map) => {
            if let Some(Value::Array(items)) = map.get_mut("allOf") {
                items.retain(|i| !(i.get("if").is_some() || i.get("then").is_some()));
            }
            if matches!(map.get("allOf"), Some(Value::Array(a)) if a.is_empty()) {
                map.remove("allOf");
            }
            // `not` is a validation-only keyword; the validator enforces it.
            map.remove("not");
            for child in map.values_mut() {
                strip_conditionals(child);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(strip_conditionals),
        _ => {}
    }
}

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let schema_path = manifest.join("../../schemas/graft-ir.v2.json");
    println!("cargo:rerun-if-changed={}", schema_path.display());
    println!("cargo:rerun-if-changed=build.rs");

    let text = std::fs::read_to_string(&schema_path).expect("read schemas/graft-ir.v2.json");
    let mut value: Value = serde_json::from_str(&text).expect("schema is JSON");
    strip_conditionals(&mut value);
    let root: schemars::schema::RootSchema = serde_json::from_value(value).expect("schemars RootSchema");

    let mut space = typify::TypeSpace::new(&typify::TypeSpaceSettings::default());
    space.add_root_schema(root).expect("typify");
    let tokens = space.to_stream().expect("typify output");
    let file: syn::File = syn::parse2(tokens).expect("generated code parses");
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR")).join("graft_ir_types.rs");
    std::fs::write(out, prettyplease::unparse(&file)).expect("write generated types");
}
