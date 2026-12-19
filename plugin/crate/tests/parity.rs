//! The plugin's planner must match the Python generator on the golden fixtures in the
//! repository's tests/fixtures (regenerate them with `python tests/make_fixtures.py`).
//! Document parameters (parameters.*) are left out: the plugin keeps fits in user settings.

use serde_json::Value;
use solidcraft_fdm_threads::core::{plan, validate, NoModel, Settings};
use std::path::PathBuf;

fn fixtures() -> Vec<(String, Value)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
    let mut out: Vec<(String, Value)> = std::fs::read_dir(&dir)
        .expect("fixtures folder")
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .map(|p| {
            (
                p.file_name().unwrap().to_string_lossy().into(),
                serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap(),
            )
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

fn settings(doc: &Value) -> Settings {
    Settings::from_json(&doc["settings"])
}

#[test]
fn matches_python_fixtures() {
    let mut checked = 0;
    for (name, doc) in fixtures() {
        let entry = doc["entry"].as_str().unwrap();
        if entry == "thread_settings" {
            continue; // the plugin stores settings per user instead of in document parameters
        }
        if let Some(err) = doc.get("error") {
            let e = match validate(entry, &doc["params"]) {
                Err(e) => e,
                Ok(_) => plan(entry, &doc["params"], &settings(&doc), &mut NoModel)
                    .err()
                    .expect(&name),
            };
            assert_eq!(e.field, err["field"].as_str().unwrap(), "{name}");
            checked += 1;
            continue;
        }
        let got = plan(entry, &doc["params"], &settings(&doc), &mut NoModel)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let want: Vec<Value> = doc["batch"]["commands"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| !c["command"].as_str().unwrap().starts_with("parameters."))
            .cloned()
            .collect();
        same(
            &Value::Array(got.commands),
            &Value::Array(want),
            &format!("{name} commands"),
        )
        .unwrap();
        same(&got.result, &doc["result"], &format!("{name} result")).unwrap();
        checked += 1;
    }
    assert!(checked >= 8, "checked {checked}");
}

#[test]
fn committed_manifest_is_current() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../solidcraft-fdm-threads/plugin.json");
    let committed = std::fs::read_to_string(&path).expect("plugin.json; run ../build.sh");
    assert_eq!(
        committed,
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
