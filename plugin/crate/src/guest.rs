//! The Wasm component: SolidCraft calls `execute(entry, params)`.

wit_bindgen::generate!({ path: "wit", world: "command-plugin" });

use crate::core::{self, InputError, Model, Settings};
use craft::plugin::log::{self, Level};
use craft::plugin::types::{CommandFailure, FieldFailure, PluginError};
use craft::plugin::{commands, user_storage};
use serde_json::{json, Value};

const SETTINGS_KEY: &str = "settings";

struct Plugin;

fn invalid(e: InputError) -> PluginError {
    PluginError::InvalidInput(FieldFailure { field: e.field, reason: e.reason })
}

fn load_settings() -> Result<Settings, PluginError> {
    Ok(match user_storage::get(SETTINGS_KEY)? {
        Some(text) => serde_json::from_str::<Value>(&text).map(|v| Settings::from_json(&v)).unwrap_or_default(),
        None => Settings::default(),
    })
}

/// Reads face diameters through `model.faces`.
// VERIFY: the reply shape of model.faces. This accepts a list of faces under "faces" (or the
// reply itself), matched by "index" (else list position), with "radius" or "diameter".
struct Host;
impl Model for Host {
    fn face_diameter(&mut self, body: &str, index: i64, _point: [f64; 3]) -> Option<f64> {
        let reply = commands::run("model.faces", &json!({"body": body}).to_string()).ok()?;
        let v: Value = serde_json::from_str(&reply).ok()?;
        let faces = v.get("faces").unwrap_or(&v).as_array()?;
        let face = faces.iter().find(|f| f.get("index").and_then(Value::as_i64) == Some(index))
            .or_else(|| faces.get(usize::try_from(index).ok()?))?;
        let num = |k: &str| face.get(k).and_then(Value::as_f64)
            .or_else(|| face.get("surface").and_then(|s| s.get(k)).and_then(Value::as_f64));
        num("diameter").or_else(|| num("radius").map(|r| 2.0 * r)).filter(|d| *d > 0.0)
    }
}

impl exports::craft::plugin::entry::Guest for Plugin {
    fn execute(entry: String, params: String) -> Result<String, PluginError> {
        std::panic::set_hook(Box::new(|panic| log::log(Level::Error, &panic.to_string())));
        let params: Value = serde_json::from_str(&params)
            .map_err(|e| invalid(InputError::new("params", e.to_string())))?;
        let mut settings = load_settings()?;

        if entry == "thread_settings" {
            let (reply, save) = core::settings_entry(&params, &mut settings).map_err(invalid)?;
            if save {
                user_storage::set(SETTINGS_KEY, &settings.to_json().to_string())?;
            }
            return Ok(reply.to_string());
        }

        let plan = core::plan(&entry, &params, &settings, &mut Host).map_err(invalid)?;
        let mut ran = Vec::new();
        let mut warnings = Vec::new();
        for c in &plan.commands {
            let id = c["command"].as_str().unwrap_or_default();
            let args = c["params"].to_string();
            if id == "inspect.clearance" {
                // VERIFY: whether SolidCraft still discards the run when a caught command error
                // happens here. If it does, pass check=false and run inspect.clearance yourself.
                match commands::run(id, &args) {
                    Ok(reply) => ran.push(json!({"command": id, "reply": parse(&reply)})),
                    Err(e) => warnings.push(format!("inspect.clearance failed: {e:?}")),
                }
                continue;
            }
            let reply = parse(&commands::run(id, &args)?);
            // A feature that fails to compute comes back in the reply, not as an error. Fail the
            // run so nothing half-built is kept (SolidCraft would refuse it anyway).
            if let Some(err) = reply.get("error").and_then(Value::as_str) {
                return Err(PluginError::CommandFailed(CommandFailure { command: id.into(), reason: err.into() }));
            }
            let mut entry = json!({"command": id});
            for key in ["created", "created_bodies"] {
                if let Some(v) = reply.get(key) {
                    entry[key] = v.clone();
                }
            }
            ran.push(entry);
        }
        let mut result = plan.result;
        if let Some(obj) = result.as_object_mut() {
            obj.insert("ran".into(), json!(ran));
            if let Some(Value::Array(w)) = obj.get_mut("warnings") {
                w.extend(warnings.into_iter().map(Value::from));
            }
        }
        Ok(result.to_string())
    }
}

fn parse(reply: &str) -> Value {
    serde_json::from_str(reply).unwrap_or_else(|_| Value::String(reply.into()))
}

export!(Plugin);
