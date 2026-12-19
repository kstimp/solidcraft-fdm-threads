//! Planner behaviour through the public API, and the fdm-threads command line.

use serde_json::{json, Value};
use solidcraft_fdm_threads::core::{
    fmt, overhang_deg, plan, plan_many, profile, settings_entry, NoModel, Plan, Settings,
};
use std::process::Command;

fn run(entry: &str, params: Value) -> Plan {
    plan(entry, &params, &Settings::default(), &mut NoModel)
        .unwrap_or_else(|e| panic!("{entry}: {e:?}"))
}

fn err_field(entry: &str, params: Value) -> String {
    plan(entry, &params, &Settings::default(), &mut NoModel)
        .err()
        .unwrap_or_else(|| panic!("{entry} {params} should fail"))
        .field
}

fn cmds<'a>(p: &'a Plan, id: &str) -> Vec<&'a Value> {
    p.commands
        .iter()
        .filter(|c| c["command"] == id)
        .map(|c| &c["params"])
        .collect()
}

fn close(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() <= tol, "{a} != {b}");
}

#[test]
fn iso60_matches_iso68() {
    let p = profile(20.0, 2.5, 60.0);
    let h = 0.8660254 * 2.5;
    close(p.pitch_d, 20.0 - 0.75 * h, 1e-5);
    close(p.minor_d, 20.0 - 1.0825 * 2.5, 1e-3);
}

#[test]
fn overhang() {
    let (z, x) = ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    close(overhang_deg(60.0, z, z), 60.0, 1e-9);
    close(overhang_deg(90.0, z, z), 45.0, 1e-9);
    close(overhang_deg(30.0, z, z), 75.0, 1e-9);
    close(overhang_deg(30.0, x, z), 15.0, 1e-9); // horizontal axis: fine
    assert_eq!(fmt(0.15), "0.15");
}

#[test]
fn external_offsets_down_internal_up() {
    let e = run("printed_thread", json!({"face": [10, 0, 5], "kind": "external", "diameter": 20}));
    let i = run("printed_thread", json!({"face": [10, 0, 5], "kind": "internal", "diameter": 20}));
    let (et, it) = (cmds(&e, "solid.thread")[0], cmds(&i, "solid.thread")[0]);
    assert_eq!(et["designation"], "Custom 19.8x3x80");
    assert_eq!(it["designation"], "Custom 20.2x3x80");
    assert_eq!(e.result["major_d"], 19.8);
    assert_eq!(et["tip"], "start");
    assert_eq!(it["tip"], "none");
    assert_eq!(et["modeled"], true);
    assert_eq!(e.result["feature"], "M20x3 snug thread (ext)");
    // No document parameters: the fit table lives in settings.
    assert!(e.commands.iter().all(|c| !c["command"].as_str().unwrap().starts_with("parameters.")));
}

#[test]
fn fit_and_override() {
    let base = json!({"face": [0, 0, 0], "kind": "external", "diameter": 10});
    let mut free = base.clone();
    free["fit"] = json!("free");
    assert_eq!(run("printed_thread", free).result["clearance_mm"], 0.30);
    let mut over = base;
    over["clearance_mm"] = json!(0.15);
    let r = run("printed_thread", over).result;
    assert_eq!(r["clearance_mm"], 0.15);
    assert!(r["feature"].as_str().unwrap().contains("c0.15"));
}

#[test]
fn warnings() {
    let r = run(
        "printed_thread",
        json!({"face": [0, 0, 0], "kind": "external", "diameter": 8, "pitch": 1.25, "angle": 30, "starts": 2}),
    )
    .result;
    let w: Vec<&str> = r["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap()).collect();
    let w = w.join(" | ");
    for want in ["below 2 mm", "outside the recommended", "poor", "lead = 2.5"] {
        assert!(w.contains(want), "{want} missing from {w}");
    }
}

#[test]
fn errors_name_the_field() {
    let base = json!({"face": [0, 0, 0], "kind": "external", "diameter": 20});
    let with = |k: &str, v: Value| {
        let mut p = base.clone();
        p[k] = v;
        p
    };
    assert_eq!(err_field("printed_thread", with("face", json!([0, 0]))), "face");
    assert_eq!(err_field("printed_thread", with("kind", json!("outer"))), "kind");
    assert_eq!(err_field("printed_thread", with("angle", json!(120))), "angle");
    assert_eq!(err_field("printed_thread", with("starts", json!(9))), "starts");
    assert_eq!(err_field("printed_thread", with("bogus", json!(1))), "bogus");
    let mut small = with("diameter", json!(2));
    small["pitch"] = json!(5);
    small["angle"] = json!(30);
    assert_eq!(err_field("printed_thread", small), "diameter");
    assert_eq!(err_field("thread_pair", json!({"bolt_face": [0, 0, 0], "diameter": 20})), "nut_face");
    assert_eq!(
        err_field("thread_pair", json!({"bolt_face": [0, 0, 0], "hole_position": [0, 0, 0], "diameter": 20})),
        "depth"
    );
    assert_eq!(err_field("thread_coupon", json!({"labels": "engrave"})), "labels");
    assert_eq!(err_field("thread_settings", json!({})), "entry");
}

#[test]
fn pair_with_required_inputs_only() {
    let p = run("thread_pair", json!({"bolt_face": [10, 0, 5], "nut_face": [40, 0, 5], "diameter": 20}));
    let r = &p.result;
    close(r["diametral_gap_mm"].as_f64().unwrap(), 0.4, 1e-9);
    assert!(r["nut"]["minor_d"].as_f64() > r["bolt"]["minor_d"].as_f64());
    assert!(r["nut"]["major_d"].as_f64() > r["bolt"]["major_d"].as_f64());
    assert!(cmds(&p, "inspect.clearance").is_empty()); // needs body names
    assert!(r["warnings"].to_string().contains("bolt_body"));
    let p2 = run(
        "thread_pair",
        json!({"bolt_face": [10, 0, 5], "nut_face": [40, 0, 5], "diameter": 20, "bolt_body": "Body1", "nut_body": "Nut"}),
    );
    assert_eq!(*cmds(&p2, "inspect.clearance")[0], json!({"bodies": ["Body1", "Nut"]}));
}

#[test]
fn tapped_hole() {
    let p = run(
        "thread_pair",
        json!({"bolt_face": [0, 0, 0], "hole_position": [30, 0, 10], "depth": 15, "diameter": 20, "fit": "press"}),
    );
    let h = cmds(&p, "solid.hole")[0];
    assert_eq!(h["thread"], "Custom 20.1x3x80");
    let want = 20.1 - 1.25 * 3.0 / (2.0 * 40f64.to_radians().tan());
    close(h["diameter"].as_f64().unwrap(), want, 1e-3);
    assert_eq!(h["depth"].as_f64(), Some(15.0));
    assert_eq!(h["modeled"], true);
}

#[test]
fn batch_keeps_names_unique_and_prefixes_errors() {
    let item = json!({"entry": "thread_pair", "params": {"bolt_face": [0, 0, 0], "nut_face": [1, 0, 0], "diameter": 20}});
    let p = plan_many(&json!([item, item]), &Settings::default(), &mut NoModel).unwrap();
    let names: Vec<&Value> = p.commands.iter().filter_map(|c| c["params"].get("name")).collect();
    let unique: std::collections::HashSet<String> = names.iter().map(|n| n.to_string()).collect();
    assert_eq!(names.len(), unique.len());
    assert_eq!(p.result[1]["bolt"]["feature"], "M20x3 snug bolt #2");

    let bad = json!([{"entry": "printed_thread", "params": {"face": [0, 0, 0], "kind": "x", "diameter": 5}}]);
    let e = plan_many(&bad, &Settings::default(), &mut NoModel).err().unwrap();
    assert_eq!(e.field, "items[0].kind");
    let e = plan_many(&json!([]), &Settings::default(), &mut NoModel).err().unwrap();
    assert_eq!(e.field, "items");
}

#[test]
fn default_coupon() {
    let p = run("thread_coupon", json!({}));
    let cl: Vec<f64> = p.result["pairs"].as_array().unwrap().iter().map(|x| x["clearance_mm"].as_f64().unwrap()).collect();
    assert_eq!(cl, [0.05, 0.1, 0.15, 0.2, 0.25, 0.3, 0.35]);
    assert_eq!(cmds(&p, "solid.thread").len(), 7);
    assert_eq!(cmds(&p, "solid.hole").len(), 7);
    let fp = &p.result["footprint_mm"];
    assert!(fp[0].as_f64().unwrap().max(fp[1].as_f64().unwrap()) <= 220.0);
}

#[test]
fn coupon_cylinders() {
    let p = run("thread_coupon", json!({"clearances": [0.1]}));
    let ops: Vec<&Value> = cmds(&p, "solid.cylinder").iter().map(|c| &c["operation"]).collect();
    assert_eq!(ops, [&json!("new"), &json!("join"), &json!("new")]);
}

#[test]
fn settings_read_rejects_values() {
    let mut s = Settings::default();
    assert_eq!(settings_entry(&json!({"snug": 0.1}), &mut s).err().unwrap().field, "action");
}

// ---------------------------------------------------------------------------------------------
// The command line
// ---------------------------------------------------------------------------------------------

fn cli(args: &[&str], dir: &std::path::Path) -> (i32, Value) {
    let out = Command::new(env!("CARGO_BIN_EXE_fdm-threads"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    let v = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{e}: {text}"));
    (out.status.code().unwrap(), v)
}

fn scratch(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("fdm-threads-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn cli_error_exit_code() {
    let d = scratch("err");
    let (code, v) = cli(&["printed-thread", "--params", r#"{"kind":"external"}"#], &d);
    assert_eq!(code, 2);
    assert_eq!(v["error"]["field"], "face");
}

#[test]
fn cli_entry_out_file_and_batch() {
    let d = scratch("out");
    let params = r#"{"bolt_face":[10,0,5],"nut_face":[40,0,5],"diameter":20}"#;
    let (code, v) = cli(&["thread_pair", "--params", params], &d);
    assert_eq!(code, 0);
    assert_eq!(v["batch"]["commands"].as_array().unwrap().len(), 2);
    assert_eq!(v["result"]["bolt"]["feature"], "M20x3 snug bolt");

    let (code, result) = cli(&["thread_pair", "--params", params, "-o", "b.json"], &d);
    assert_eq!(code, 0);
    assert_eq!(result["bolt"]["feature"], "M20x3 snug bolt");
    let batch: Value = serde_json::from_str(&std::fs::read_to_string(d.join("b.json")).unwrap()).unwrap();
    assert_eq!(batch, v["batch"]);

    let items = format!(r#"[{{"entry":"thread_pair","params":{params}}},{{"entry":"thread_pair","params":{params}}}]"#);
    let (code, v) = cli(&["batch", "--params", &items], &d);
    assert_eq!(code, 0);
    assert_eq!(v["result"][1]["nut"]["feature"], "M20x3 snug nut #2");
}

#[test]
fn cli_settings_file_round_trip() {
    let d = scratch("settings");
    let (code, v) = cli(&["thread_settings", "--params", r#"{"action":"update","snug":0.18}"#], &d);
    assert_eq!(code, 0);
    assert_eq!(v["result"]["clearance"]["snug"], 0.18);
    assert!(d.join("thread_settings.json").exists());
    // The next run picks the new snug value up.
    let (_, v) = cli(&["printed_thread", "--params", r#"{"face":[0,0,0],"kind":"external","diameter":20}"#], &d);
    assert_eq!(v["batch"]["commands"][0]["params"]["designation"], "Custom 19.82x3x80");
}

#[test]
fn cli_schema() {
    let d = scratch("schema");
    let (code, v) = cli(&["schema"], &d);
    assert_eq!(code, 0);
    let req: Vec<&str> = v["printed_thread"]["required"].as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect();
    assert_eq!(req, ["face", "kind"]);
    assert_eq!(v.as_object().unwrap().len(), 4);
}

#[test]
fn host_tool_path_with_pick_and_selection() {
    // Runs only when both solidcraft-cli and the built plugin zip are available locally.
    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let version = env!("CARGO_PKG_VERSION");
    let zip = manifest_dir.join(format!("../solidcraft-fdm-threads-{version}.zip"));
    let shaft = manifest_dir.join("../solidcraft-fdm-threads/tests/shaft.sc");
    if !zip.exists() || Command::new("solidcraft-cli").arg("--version").output().is_err() {
        return;
    }
    let plugins_dir = scratch("host-tool");
    let run_script = |script: &Value, design: Option<&std::path::Path>| -> Value {
        let mut cmd = Command::new("solidcraft-cli");
        cmd.args(["run", "-", "--plugins-dir"])
            .arg(&plugins_dir)
            .args(["--keep-plugin-approvals", "--results", "--quiet"]);
        if let Some(d) = design {
            cmd.arg("--in").arg(d);
        }
        let mut child = cmd
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(script.to_string().as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        serde_json::from_str(&text).unwrap_or_else(|e| {
            panic!("invalid JSON from solidcraft-cli ({e}): {text}\nstderr: {}", String::from_utf8_lossy(&out.stderr))
        })
    };

    let installed = run_script(
        &json!({"commands": [{"command": "plugin.install", "params": {"path": zip}}]}),
        None,
    );
    let approval = installed[0]["approval"].as_str().expect("approval hash").to_string();

    // 1. Flat params (missing inner `params` envelope) produce the diagnostic hint.
    let flat = run_script(
        &json!({"commands": [
            {"command": "plugin.tools", "params": {"name": "solidcraft-fdm-threads.printed-thread"}},
            {"command": "solidcraft-fdm-threads.printed-thread", "params": {
                "approval": approval,
                "face": [{"type": "face", "body": "Shaft", "index": 0, "point": [10, 0, 10]}],
                "kind": "external"
            }}
        ]}),
        Some(&shaft),
    );
    let err_msg = flat["error"]["error"].as_str().unwrap_or("");
    assert!(err_msg.contains("received no keys"), "got: {err_msg}");

    // 2. Proper {"approval", "params": {...}} envelope with a pick succeeds and auto-reads diameter.
    let ok = run_script(
        &json!({"commands": [
            {"command": "plugin.tools", "params": {"name": "solidcraft-fdm-threads.printed-thread"}},
            {"command": "solidcraft-fdm-threads.printed-thread", "params": {
                "approval": approval,
                "params": {
                    "face": [{"type": "face", "body": "Shaft", "index": 0, "point": [10, 0, 10]}],
                    "kind": "external"
                }
            }}
        ]}),
        Some(&shaft),
    );
    assert_eq!(ok[1]["result"]["major_d"], 19.8);

    // 3. `use_selection: true` reads the current viewport selection via selection.get.
    let sel = run_script(
        &json!({"commands": [
            {"command": "plugin.tools", "params": {"name": "solidcraft-fdm-threads.printed-thread"}},
            {"command": "select.set", "params": {"items": [{"type": "face", "body": "Shaft", "index": 0}]}},
            {"command": "solidcraft-fdm-threads.printed-thread", "params": {
                "approval": approval,
                "params": {"use_selection": true, "kind": "external"}
            }}
        ]}),
        Some(&shaft),
    );
    assert_eq!(sel[2]["result"]["major_d"], 19.8);
}
