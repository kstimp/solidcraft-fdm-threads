//! The Wasm component: SolidCraft calls `execute(entry, params)`.

wit_bindgen::generate!({ path: "wit", world: "command-plugin" });

use crate::core::{self, CylinderFace, InputError, Model, Settings};
use crate::manifest;
use craft::plugin::log::{self, Level};
use craft::plugin::types::{CommandFailure, FieldFailure, PluginError};
use craft::plugin::{commands, user_storage};
use serde_json::{json, Value};
use std::collections::HashMap;

const SETTINGS_KEY: &str = "settings";

struct Plugin;

/// SolidCraft shows only `reason` to the user, so it names the field too.
fn invalid(e: InputError) -> PluginError {
    let reason = format!("{}: {}", e.field, e.reason);
    PluginError::InvalidInput(FieldFailure {
        field: e.field,
        reason,
    })
}

fn load_settings() -> Result<Settings, PluginError> {
    Ok(match user_storage::get(SETTINGS_KEY)? {
        Some(text) => serde_json::from_str::<Value>(&text)
            .map(|v| Settings::from_json(&v))
            .unwrap_or_default(),
        None => Settings::default(),
    })
}

/// Reads face geometry through `model.faces` (cached per body) and viewport picks through
/// `selection.get`.
#[derive(Default)]
struct Host {
    faces_cache: HashMap<String, Value>,
}

impl Host {
    /// Fetches and caches `model.faces` for `body`.
    fn body_faces(&mut self, body: &str) -> Option<&Value> {
        if !self.faces_cache.contains_key(body) {
            let reply = commands::run("model.faces", &json!({"body": body}).to_string()).ok()?;
            let v: Value = serde_json::from_str(&reply).ok()?;
            self.faces_cache.insert(body.to_string(), v);
        }
        self.faces_cache.get(body)
    }

    /// Looks up one face entry by `body` and `index`.
    fn face(&mut self, body: &str, index: i64) -> Option<Value> {
        self.body_faces(body)?
            .get("faces")?
            .as_array()?
            .iter()
            .find(|f| f.get("index").and_then(Value::as_i64) == Some(index))
            .cloned()
    }
}

fn vec3(v: Option<&Value>) -> Option<[f64; 3]> {
    let a = v?.as_array()?;
    if a.len() != 3 {
        return None;
    }
    Some([a[0].as_f64()?, a[1].as_f64()?, a[2].as_f64()?])
}

impl Model for Host {
    fn face_diameter(&mut self, body: &str, index: i64, point: [f64; 3]) -> Option<f64> {
        self.face_cylinder(body, index, point).map(|c| 2.0 * c.radius)
    }

    fn face_cylinder(&mut self, body: &str, index: i64, _point: [f64; 3]) -> Option<CylinderFace> {
        let face = self.face(body, index)?;
        let cyl = face.get("cylinder")?;
        let radius = cyl.get("radius")?.as_f64()?;
        if !(radius > 0.0) {
            return None;
        }
        let origin = vec3(cyl.get("origin"))?;
        let axis = vec3(cyl.get("axis"))?;
        let centroid = vec3(face.get("centroid"))?;
        let area = face.get("area")?.as_f64()?;
        Some(CylinderFace {
            origin,
            axis,
            radius,
            centroid,
            area,
        })
    }

    fn face_axis(&mut self, body: &str, index: i64, _point: [f64; 3]) -> Option<[f64; 3]> {
        let face = self.face(body, index)?;
        let ax = face.get("cylinder")?.get("axis")?.as_array()?;
        if ax.len() != 3 {
            return None;
        }
        let v = [ax[0].as_f64()?, ax[1].as_f64()?, ax[2].as_f64()?];
        let norm = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        (norm > 0.0).then_some([v[0] / norm, v[1] / norm, v[2] / norm])
    }

    fn resolve_face_ref(&mut self, body: &str, face_name: &str) -> Option<(i64, [f64; 3])> {
        let face = self
            .body_faces(body)?
            .get("faces")?
            .as_array()?
            .iter()
            .find(|f| f.get("name").and_then(Value::as_str) == Some(face_name))?;
        let index = face.get("index")?.as_i64()?;
        let pts = face.get("point")?.as_array()?;
        if pts.len() != 3 {
            return None;
        }
        Some((
            index,
            [pts[0].as_f64()?, pts[1].as_f64()?, pts[2].as_f64()?],
        ))
    }

    fn selected_faces(&mut self) -> Vec<Value> {
        let Ok(reply) = commands::run("selection.get", "{}") else {
            return Vec::new();
        };
        let Ok(v) = serde_json::from_str::<Value>(&reply) else {
            return Vec::new();
        };
        v.get("items")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|item| {
                item.get("type")
                    .or_else(|| item.get("kind"))
                    .and_then(Value::as_str)
                    == Some("face")
            })
            .cloned()
            .collect()
    }
}

impl exports::craft::plugin::entry::Guest for Plugin {
    fn execute(entry: String, params: String) -> Result<String, PluginError> {
        std::panic::set_hook(Box::new(|panic| log::log(Level::Error, &panic.to_string())));
        let params: Value = serde_json::from_str(&params)
            .map_err(|e| invalid(InputError::new("params", e.to_string())))?;
        // The menu's one entry carries the task in `operation`; its errors name the dialog's keys.
        if entry == manifest::COMBINED {
            let (task, task_params) = manifest::split_combined(&params).map_err(invalid)?;
            return run(&task, &task_params).map_err(|e| match e {
                PluginError::InvalidInput(f) => {
                    let key = manifest::combined_key(&task, &f.field);
                    let reason = f
                        .reason
                        .replacen(&format!("{}:", f.field), &format!("{key}:"), 1);
                    PluginError::InvalidInput(FieldFailure { field: key, reason })
                }
                other => other,
            });
        }
        run(&manifest::core_name(&entry), &params)
    }
}

/// Runs one task entry (planner name) with its own parameters.
fn run(entry: &str, params: &Value) -> Result<String, PluginError> {
    let mut settings = load_settings()?;

    if entry == "thread_settings" {
        let (reply, save) = core::settings_entry(&params, &mut settings).map_err(invalid)?;
        if save {
            user_storage::set(SETTINGS_KEY, &settings.to_json().to_string())?;
        }
        return Ok(reply.to_string());
    }

    let mut host = Host::default();
    let plan = core::plan(&entry, &params, &settings, &mut host).map_err(invalid)?;
    if params
        .get("plan_only")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        // Return the planned native commands without executing them so an agent can inspect
        // or pass them into SolidCraft's `batch` with `dry_run: true`.
        let mut result = plan.result;
        if let Some(obj) = result.as_object_mut() {
            obj.insert("plan_only".into(), json!(true));
            obj.insert("commands".into(), json!(plan.commands));
            obj.insert("ran".into(), json!([]));
        }
        return Ok(result.to_string());
    }
    let mut ran = Vec::new();
    let mut warnings = Vec::new();
    for c in &plan.commands {
        let id = c["command"].as_str().unwrap_or_default();
        let args = c["params"].to_string();
        if id == "inspect.clearance" {
            // A failed command discards the whole run even if caught, so this is not caught.
            // What matters is the reply: overlaps, and pairs the kernel could not check.
            let reply = parse(&commands::run(id, &args)?);
            warnings.extend(clearance_warnings(&reply));
            ran.push(json!({"command": id, "reply": reply}));
            continue;
        }
        let reply = parse(&commands::run(id, &args)?);
        // A feature that fails to compute comes back in the reply, not as an error. Fail the
        // run so nothing half-built is kept (SolidCraft would refuse it anyway).
        if let Some(err) = reply.get("error").and_then(Value::as_str) {
            return Err(PluginError::CommandFailed(CommandFailure {
                command: id.into(),
                reason: err.into(),
            }));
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

/// Turns an `inspect.clearance` reply into warnings. Two threaded bodies placed one inside
/// the other overlap unless their helices happen to be in phase; parts printed apart are fine.
fn clearance_warnings(reply: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for o in reply
        .get("overlaps")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let vol = o.get("volume_mm3").and_then(Value::as_f64).unwrap_or(0.0);
        out.push(format!(
            "{} and {} overlap by {:.1} mm3 as placed: their helices are out of phase. Printed separately they still fit.",
            o["a"].as_str().unwrap_or("?"), o["b"].as_str().unwrap_or("?"), vol));
    }
    for u in reply
        .get("unchecked")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        out.push(format!(
            "clearance between {} and {} could not be checked: {}",
            u["a"].as_str().unwrap_or("?"),
            u["b"].as_str().unwrap_or("?"),
            u["reason"].as_str().unwrap_or("")
        ));
    }
    out
}

fn parse(reply: &str) -> Value {
    serde_json::from_str(reply).unwrap_or_else(|_| Value::String(reply.into()))
}

export!(Plugin);
