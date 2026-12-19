//! Golden fixtures in the repository's tests/fixtures: each file holds an entry's `params`
//! and `settings`, and the `batch` and `result` (or `error`) the planner must produce for them.
//! They began as outputs of the original Python generator. To add a case, write a file with
//! `entry`, `params` and `settings`; to accept a deliberate change, run
//! `UPDATE_FIXTURES=1 cargo test --test fixtures` and review the diff.

use serde_json::{json, Value};
use solidcraft_fdm_threads::core::{plan, settings_entry, NoModel, Settings};
use std::path::PathBuf;

fn fixtures() -> Vec<(PathBuf, Value)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
    let mut out: Vec<(PathBuf, Value)> = std::fs::read_dir(&dir)
        .expect("fixtures folder")
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .map(|p| {
            let v = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
            (p, v)
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    assert!(!out.is_empty());
    out
}

/// JSON equality with numbers compared as f64 (1e-9) and object key order ignored.
fn same(a: &Value, b: &Value, path: &str) -> Result<(), String> {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            let (x, y) = (x.as_f64().unwrap(), y.as_f64().unwrap());
            if (x - y).abs() <= 1e-9 {
                Ok(())
            } else {
                Err(format!("{path}: {x} != {y}"))
            }
        }
        (Value::Array(x), Value::Array(y)) => {
            if x.len() != y.len() {
                return Err(format!("{path}: length {} != {}", x.len(), y.len()));
            }
            x.iter()
                .zip(y)
                .enumerate()
                .try_for_each(|(i, (p, q))| same(p, q, &format!("{path}[{i}]")))
        }
        (Value::Object(x), Value::Object(y)) => {
            let mut kx: Vec<_> = x.keys().collect();
            let mut ky: Vec<_> = y.keys().collect();
            kx.sort();
            ky.sort();
            if kx != ky {
                return Err(format!("{path}: keys {kx:?} != {ky:?}"));
            }
            x.iter()
                .try_for_each(|(k, v)| same(v, &y[k], &format!("{path}.{k}")))
        }
        _ if a == b => Ok(()),
        _ => Err(format!("{path}: {a} != {b}")),
    }
}

/// What the planner makes of a fixture's inputs, in the fixture's own layout.
fn compute(doc: &Value) -> Value {
    let entry = doc["entry"].as_str().unwrap();
    let params = &doc["params"];
    let settings_in = Settings::from_json(doc.get("settings").unwrap_or(&Value::Null));
    let mut s = settings_in.clone();
    let out = match entry {
        "thread_settings" => settings_entry(params, &mut s).map(|(r, _)| (Vec::new(), r)),
        _ => plan(entry, params, &s, &mut NoModel).map(|p| (p.commands, p.result)),
    };
    match out {
        Ok((commands, result)) => json!({
            "entry": entry, "params": params, "settings": settings_in.to_json(),
            "batch": {"commands": commands}, "result": result,
        }),
        Err(e) => json!({
            "entry": entry, "params": params,
            "error": {"field": e.field, "message": e.reason},
        }),
    }
}

#[test]
fn golden_fixtures() {
    let update = std::env::var_os("UPDATE_FIXTURES").is_some();
    let mut checked = 0;
    for (path, doc) in fixtures() {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let got = compute(&doc);
        if update {
            let text = serde_json::to_string_pretty(&got).unwrap() + "\n";
            std::fs::write(&path, text).unwrap();
            continue;
        }
        if let Some(err) = doc.get("error") {
            // Only the field is pinned: messages may be reworded.
            assert_eq!(got["error"]["field"], err["field"], "{name}");
        } else {
            assert!(got.get("error").is_none(), "{name}: {}", got["error"]);
            same(&got["batch"], &doc["batch"], &format!("{name} batch")).unwrap();
            same(&got["result"], &doc["result"], &format!("{name} result")).unwrap();
        }
        checked += 1;
    }
    assert!(update || checked >= 10, "checked {checked}");
}

#[test]
fn committed_manifest_is_current() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../solidcraft-fdm-threads/plugin.json");
    let committed = std::fs::read_to_string(&path).expect("plugin.json; run ../build.sh");
    // A Windows checkout with core.autocrlf has CRLF line ends; the content is what matters.
    assert_eq!(
        committed.replace("\r\n", "\n"),
        solidcraft_fdm_threads::manifest::manifest_text(),
        "plugin.json is stale: run ../build.sh"
    );
}

#[test]
fn manifest_fits_solidcraft_cap() {
    let text = solidcraft_fdm_threads::manifest::manifest_text();
    assert!(
        text.len() < 128 * 1024,
        "plugin.json is {} bytes; SolidCraft refuses over 128 KiB",
        text.len()
    );
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    // One menu entry plus the four task entries agents call.
    assert_eq!(v["runtime"]["entries"].as_array().unwrap().len(), 5);
}
