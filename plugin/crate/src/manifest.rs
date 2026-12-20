//! Builds `plugin.json` from the input table in `core`, so the dialog, the agent tool
//! schema and validation cannot drift apart. `cargo run --bin manifest` prints it.

use crate::core::{Field, Kind, ENTRIES};
use serde_json::{json, Map, Value};

pub const ID: &str = "solidcraft-fdm-threads";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Every command the plugin calls. Anything else is refused by SolidCraft.
pub const COMMANDS: &[&str] = &[
    "solid.thread",
    "solid.hole",
    "solid.cylinder",
    "inspect.clearance",
    "model.faces",
    "selection.get",
];

/// SolidCraft entry names allow only lowercase letters, digits and dashes, so the
/// planner's `printed_thread` is the plugin entry `printed-thread`.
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
            p.insert(
                "oneOf".into(),
                json!([
                    {"type": "string", "enum": ["X", "Y", "Z"]},
                    {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3}
                ]),
            );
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
            p.insert(
                "x-solidcraft-selection".into(),
                json!({"version": 1, "accept": accept}),
            );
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
        p.insert(
            "default".into(),
            serde_json::from_str(d).expect("valid default"),
        );
    }
    Value::Object(p)
}

/// One task entry's input schema, as SolidCraft and agents see it.
pub fn input_schema(entry: &str, fields: &[Field]) -> Value {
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

// ---------------------------------------------------------------------------------------------
// The combined entry: one menu item, "FDM Threads", whose dialog asks what to make and shows
// only that task's fields. The four task entries stay as tools for agents and scripts
// (`host_ui: false`), each with its own strict schema.
// ---------------------------------------------------------------------------------------------

/// The combined entry's name: the command `solidcraft-fdm-threads.threads`.
pub const COMBINED: &str = "threads";

/// The choice field that picks the task.
const OPERATION: &str = "operation";

/// The tasks in the combined dialog: planner entry, title, and the prefix that keeps its
/// fields apart from another task's field of the same name with a different meaning.
const TASKS: &[(&str, &str, &str)] = &[
    ("printed_thread", "Thread a face", "thread"),
    ("thread_pair", "Bolt and nut", "pair"),
    ("thread_coupon", "Calibration coupon", "coupon"),
    ("thread_settings", "Fit settings", "settings"),
];

/// Fields the combined dialog leaves out: hidden ones, `use_selection` (the dialog uses
/// viewport pick widgets directly), `plan_only` (agent batch-preview option), and `action`
/// (the dialog updates the settings it is given, and reads them when it is given none).
fn in_combined(entry: &str, f: &Field) -> bool {
    !f.hidden
        && f.name != "use_selection"
        && f.name != "plan_only"
        && !(entry == "thread_settings" && f.name == "action")
}

/// A field's key in the combined dialog: its own name where it means the same as in the first
/// task that has it (same type, title, limits and default), else `<task prefix>_<name>`.
pub fn combined_key(entry: &str, field: &str) -> String {
    let def = |e: &str| fields_of(e).iter().find(|f| f.name == field).map(property);
    let mine = def(entry);
    let first = TASKS
        .iter()
        .map(|t| t.0)
        .find(|e| def(e).is_some())
        .and_then(def);
    if mine == first {
        field.to_string()
    } else {
        let prefix = TASKS
            .iter()
            .find(|t| t.0 == entry)
            .map(|t| t.2)
            .unwrap_or(entry);
        format!("{prefix}_{field}")
    }
}

fn fields_of(entry: &str) -> &'static [Field] {
    ENTRIES
        .iter()
        .find(|(n, _)| *n == entry)
        .map(|(_, f)| *f)
        .unwrap_or(&[])
}

fn combined_schema() -> Value {
    let mut props = Map::new();
    props.insert(OPERATION.into(), json!({
        "type": "string",
        "title": "What to make",
        "default": TASKS[0].0,
        "oneOf": TASKS.iter().map(|(e, title, _)| json!({"const": e, "title": title})).collect::<Vec<_>>(),
    }));
    // key -> the tasks that show it, and whether every one of them requires it.
    let mut shown: Vec<(String, Vec<&str>, bool)> = Vec::new();
    for (entry, _, _) in TASKS {
        for f in fields_of(entry).iter().filter(|f| in_combined(entry, f)) {
            let key = combined_key(entry, f.name);
            match shown.iter_mut().find(|(k, _, _)| *k == key) {
                Some((_, tasks, req)) => {
                    tasks.push(entry);
                    *req &= f.required;
                }
                None => {
                    props.insert(key.clone(), property(f));
                    shown.push((key, vec![entry], f.required));
                }
            }
        }
    }
    let mut required = vec![OPERATION.to_string()];
    for (key, tasks, req) in &shown {
        props[key]["x-solidcraft-visible-when"] = json!({"field": OPERATION, "in": tasks});
        // A hidden field is not required, so this only applies to the tasks that show it.
        if *req {
            required.push(key.clone());
        }
    }
    json!({
        "type": "object",
        "title": "FDM Threads",
        "x-solidcraft-field-order": "declared",
        "x-solidcraft-submit-label": "Make",
        "required": required,
        "properties": props,
    })
}

/// Turns the combined dialog's values into a task entry and that entry's own parameters.
pub fn split_combined(params: &Value) -> Result<(String, Value), crate::core::InputError> {
    use crate::core::InputError;
    let op = params
        .get(OPERATION)
        .and_then(Value::as_str)
        .unwrap_or(TASKS[0].0);
    let Some((entry, _, _)) = TASKS.iter().find(|t| t.0 == op) else {
        let names: Vec<&str> = TASKS.iter().map(|t| t.0).collect();
        return Err(InputError::new(
            OPERATION,
            format!("expected one of {names:?}, got '{op}'"),
        ));
    };
    let mut out = Map::new();
    for f in fields_of(entry).iter().filter(|f| in_combined(entry, f)) {
        if let Some(v) = params
            .get(combined_key(entry, f.name))
            .filter(|v| !v.is_null())
        {
            out.insert(f.name.into(), v.clone());
        }
    }
    if *entry == "thread_settings" && !out.is_empty() {
        out.insert("action".into(), json!("update"));
    }
    Ok((entry.to_string(), Value::Object(out)))
}

pub fn manifest() -> Value {
    let mut entries = vec![json!({
        "name": COMBINED, "effect": "edit", "input_schema": combined_schema(),
        "slots": [{"kind": "ribbon", "name": "Model", "label": "FDM Threads"}],
    })];
    entries.extend(ENTRIES.iter().map(|(name, fields)| {
        json!({"name": entry_name(name), "effect": "edit", "host_ui": false, "input_schema": input_schema(name, fields)})
    }));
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

/// Compact, one entry per line: plugin.json must stay under SolidCraft's 128 KiB cap.
pub fn manifest_text() -> String {
    let mut m = manifest();
    let entries = m["runtime"]["entries"].take();
    let mut text = serde_json::to_string(&m).expect("serialisable");
    let lines: Vec<String> = entries
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e.to_string())
        .collect();
    text = text.replace(
        "\"entries\":null",
        &format!("\"entries\":[\n{}\n]", lines.join(",\n")),
    );
    text + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_fields_keep_their_name_and_different_ones_get_a_prefix() {
        assert_eq!(combined_key("printed_thread", "diameter"), "diameter");
        assert_eq!(combined_key("thread_pair", "diameter"), "diameter");
        assert_eq!(combined_key("thread_coupon", "diameter"), "coupon_diameter");
        assert_eq!(combined_key("thread_pair", "fit"), "fit");
        assert_eq!(combined_key("thread_settings", "pitch"), "settings_pitch");
    }

    #[test]
    fn combined_form_round_trips_to_each_task() {
        let (e, p) = split_combined(
            &json!({"operation": "thread_coupon", "coupon_diameter": 16, "count": 3,
                                            "diameter": 99}),
        )
        .unwrap();
        assert_eq!(e, "thread_coupon");
        assert_eq!(p, json!({"diameter": 16, "count": 3}));
        let (e, p) =
            split_combined(&json!({"operation": "thread_settings", "snug": 0.18})).unwrap();
        assert_eq!(e, "thread_settings");
        assert_eq!(p, json!({"snug": 0.18, "action": "update"}));
        let (_, p) = split_combined(&json!({"operation": "thread_settings"})).unwrap();
        assert_eq!(p, json!({}));
        assert_eq!(
            split_combined(&json!({"operation": "nope"}))
                .unwrap_err()
                .field,
            "operation"
        );
    }

    #[test]
    fn one_visible_entry_and_fields_shown_per_task() {
        let m = manifest();
        let entries = m["runtime"]["entries"].as_array().unwrap();
        let visible: Vec<&str> = entries
            .iter()
            .filter(|e| e.get("host_ui") != Some(&json!(false)))
            .map(|e| e["name"].as_str().unwrap())
            .collect();
        assert_eq!(visible, [COMBINED]);
        let props = &entries[0]["input_schema"]["properties"];
        assert_eq!(
            props["kind"]["x-solidcraft-visible-when"],
            json!({"field": "operation", "in": ["printed_thread"]})
        );
        assert_eq!(
            props["fit"]["x-solidcraft-visible-when"]["in"],
            json!(["printed_thread", "thread_pair"])
        );
        let required = entries[0]["input_schema"]["required"].as_array().unwrap();
        assert!(required.contains(&json!("face")) && required.contains(&json!("bolt_face")));
        assert!(!required.contains(&json!("diameter")));
    }

    #[test]
    fn manifest_fits_the_cap() {
        assert!(
            manifest_text().len() < 128 * 1024,
            "plugin.json is {} bytes",
            manifest_text().len()
        );
    }

    #[test]
    fn axis_schema_allows_enum_and_vector() {
        let m = manifest();
        let pt = m["runtime"]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["name"] == "printed-thread")
            .unwrap();
        for key in ["print_axis", "thread_axis"] {
            let one_of = pt["input_schema"]["properties"][key]["oneOf"]
                .as_array()
                .unwrap_or_else(|| panic!("{key} missing oneOf"));
            assert_eq!(one_of.len(), 2);
            assert_eq!(one_of[0]["enum"], json!(["X", "Y", "Z"]));
            assert_eq!(one_of[1]["type"], "array");
            assert_eq!(one_of[1]["minItems"], 3);
            assert_eq!(one_of[1]["maxItems"], 3);
        }
    }

    #[test]
    fn plan_only_exposed_on_agent_entries_only() {
        let m = manifest();
        let entries = m["runtime"]["entries"].as_array().unwrap();
        let combined = &entries[0]["input_schema"]["properties"];
        assert!(combined.get("plan_only").is_none());
        for name in ["printed-thread", "thread-pair", "thread-coupon"] {
            let e = entries.iter().find(|e| e["name"] == name).unwrap();
            assert_eq!(
                e["input_schema"]["properties"]["plan_only"]["type"],
                "boolean"
            );
        }
        let settings = entries
            .iter()
            .find(|e| e["name"] == "thread-settings")
            .unwrap();
        assert!(settings["input_schema"]["properties"]
            .get("plan_only")
            .is_none());
    }
}
