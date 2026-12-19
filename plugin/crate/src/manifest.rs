//! Builds `plugin.json` from the input table in `core`, so the dialog, the agent tool
//! schema and validation cannot drift apart. `cargo run --bin manifest` prints it.

use crate::core::{Field, Kind, ENTRIES};
use serde_json::{json, Map, Value};

pub const ID: &str = "solidcraft-fdm-threads";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Every command the plugin calls. Anything else is refused by SolidCraft.
pub const COMMANDS: &[&str] = &["solid.thread", "solid.hole", "solid.cylinder", "inspect.clearance", "model.faces"];

/// SolidCraft entry names allow only lowercase letters, digits and dashes, so the
/// generator's `printed_thread` is the plugin entry `printed-thread`.
pub fn entry_name(core_name: &str) -> String {
    core_name.replace('_', "-")
}

/// The planner's name for a SolidCraft entry name.
pub fn core_name(entry: &str) -> String {
    entry.replace('-', "_")
}

fn property(f: &Field) -> Value {
    let mut p = Map::new();
    match f.kind {
        Kind::Number | Kind::NumExpr => {
            p.insert("type".into(), json!("number"));
        }
        Kind::Integer => {
            p.insert("type".into(), json!("integer"));
        }
        Kind::Enum(opts) => {
            p.insert("type".into(), json!("string"));
            p.insert("enum".into(), json!(opts));
        }
        Kind::Bool => {
            p.insert("type".into(), json!("boolean"));
        }
        Kind::Str => {
            p.insert("type".into(), json!("string"));
        }
        Kind::Axis => {
            p.insert("type".into(), json!("string"));
            p.insert("enum".into(), json!(["X", "Y", "Z"]));
        }
        Kind::Pick(accept) => {
            // A selection field: only title, description and item counts beside the annotation.
            p.insert("type".into(), json!("array"));
            p.insert("title".into(), json!(f.title));
            if let Some(d) = f.desc {
                p.insert("description".into(), json!(d));
            }
            if f.required {
                p.insert("minItems".into(), json!(1));
            }
            p.insert("maxItems".into(), json!(1));
            p.insert("x-solidcraft-selection".into(), json!({"version": 1, "accept": accept}));
            return Value::Object(p);
        }
        Kind::NumberList => unreachable!("hidden fields are not in the manifest"),
    }
    p.insert("title".into(), json!(f.title));
    if let Some(d) = f.desc {
        p.insert("description".into(), json!(d));
    }
    if let Some(u) = f.unit {
        p.insert("unit".into(), json!(u));
    }
    if let Some(v) = f.gt {
        p.insert("exclusiveMinimum".into(), json!(v));
    }
    if let Some(v) = f.min {
        p.insert("minimum".into(), json!(v));
    }
    if let Some(v) = f.max {
        p.insert("maximum".into(), json!(v));
    }
    if let Some(d) = f.default {
        p.insert("default".into(), serde_json::from_str(d).expect("valid default"));
    }
    Value::Object(p)
}

fn input_schema(entry: &str, fields: &[Field]) -> Value {
    let mut props = Map::new();
    let mut required = Vec::new();
    for f in fields.iter().filter(|f| !f.hidden) {
        props.insert(f.name.into(), property(f));
        if f.required {
            required.push(f.name);
        }
    }
    let label = match entry {
        "printed_thread" => "Add thread",
        "thread_pair" => "Add bolt and nut threads",
        "thread_coupon" => "Make coupon",
        _ => "Apply",
    };
    json!({
        "type": "object",
        "x-solidcraft-field-order": "declared",
        "x-solidcraft-submit-label": label,
        "required": required,
        "properties": props,
    })
}

pub fn manifest() -> Value {
    let entries: Vec<Value> = ENTRIES.iter().map(|(name, fields)| {
        json!({"name": entry_name(name), "effect": "edit", "input_schema": input_schema(name, fields)})
    }).collect();
    json!({
        "id": ID,
        "name": "FDM Threads",
        "version": VERSION,
        "description": "3D-print-friendly threads: bolts, nuts and tapped holes with clearance from named fits (press, snug, free), plus a calibration coupon.",
        "capabilities": ["commands@0.2", "user-storage@0.1"],
        "updates": {"github": "kstimp/solidcraft-fdm-threads"},
        "runtime": {
            "module": format!("{ID}.wasm"),
            "commands": COMMANDS,
            "entries": entries,
            "limits": {"fuel": 1000000000u64, "memory_mib": 32, "deadline_ms": 5000},
        },
    })
}

/// Compact, one entry per line: plugin.json must stay under SolidCraft's 16 KiB cap.
pub fn manifest_text() -> String {
    let mut m = manifest();
    let entries = m["runtime"]["entries"].take();
    let mut text = serde_json::to_string(&m).expect("serialisable");
    let lines: Vec<String> = entries.as_array().unwrap().iter().map(|e| e.to_string()).collect();
    text = text.replace("\"entries\":null", &format!("\"entries\":[\n{}\n]", lines.join(",\n")));
    text + "\n"
}
