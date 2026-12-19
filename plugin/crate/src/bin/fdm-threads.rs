//! Command-line batch generator: builds SolidCraft command batches with the plugin's planner,
//! for `solidcraft-cli` or an agent when the SolidCraft plugin isn't installed.
//!
//!   fdm-threads <entry> [--params JSON | --params-file FILE] [--settings FILE]
//!               [-o FILE [--run [--cli EXE] [--save FILE.sc]]]
//!   fdm-threads batch --params '[{"entry": ..., "params": {...}}, ...]'
//!   fdm-threads schema
//!
//! Entries: printed_thread, thread_pair, thread_coupon, thread_settings (dashes work too).
//! Without -o it prints {"batch", "result"}; with -o it writes the batch there and prints the
//! result. Bad input prints {"error": {"field", "message"}} and exits with 2.

use serde_json::{json, Value};
use solidcraft_fdm_threads::core::{self, InputError, NoModel, Settings, ENTRIES};
use solidcraft_fdm_threads::manifest::input_schema;
use std::path::Path;
use std::process::{Command, ExitCode};

const DEFAULT_SETTINGS: &str = "thread_settings.json";

const USAGE: &str = "usage: fdm-threads <entry|batch|schema> [--params JSON | --params-file FILE] \
[--settings FILE] [-o FILE] [--run] [--cli EXE] [--save FILE.sc]

  entry          printed_thread | thread_pair | thread_coupon | thread_settings
  batch          --params is a list of {entry, params}: one batch, one undo step
  schema         print each entry's JSON input schema
  --params       the entry's inputs as a JSON object (default {})
  --params-file  read the inputs from a file
  --settings     fit table file (default ./thread_settings.json, used if present;
                 thread_settings with action=update writes it)
  -o, --out      write the batch here and print only the result
  --run          then run it: solidcraft-cli eval FILE, or run FILE --save X with --save
  --cli          the solidcraft-cli to run (default solidcraft-cli)
  --save         design file for --run";

#[derive(Default)]
struct Args {
    entry: String,
    params: Option<String>,
    params_file: Option<String>,
    settings: Option<String>,
    out: Option<String>,
    run: bool,
    cli: Option<String>,
    save: Option<String>,
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args::default();
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().ok_or_else(|| format!("{name} needs a value"));
        match arg.as_str() {
            "-h" | "--help" => return Err(String::new()),
            "--params" => a.params = Some(value("--params")?),
            "--params-file" => a.params_file = Some(value("--params-file")?),
            "--settings" => a.settings = Some(value("--settings")?),
            "-o" | "--out" => a.out = Some(value("--out")?),
            "--run" => a.run = true,
            "--cli" => a.cli = Some(value("--cli")?),
            "--save" => a.save = Some(value("--save")?),
            s if s.starts_with('-') => return Err(format!("unknown option {s}")),
            s if a.entry.is_empty() => a.entry = s.replace('-', "_"),
            s => return Err(format!("unexpected argument {s}")),
        }
    }
    if a.entry.is_empty() {
        return Err("give an entry".into());
    }
    if a.params.is_some() && a.params_file.is_some() {
        return Err("give --params or --params-file, not both".into());
    }
    if a.run && a.out.is_none() {
        return Err("--run needs -o FILE".into());
    }
    Ok(a)
}

fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).expect("JSON") + "\n"
}

fn load_settings(path: &str) -> Result<Settings, InputError> {
    if !Path::new(path).exists() {
        return Ok(Settings::default());
    }
    let text = std::fs::read_to_string(path)
        .map_err(|e| InputError::new("settings", format!("cannot read {path}: {e}")))?;
    let v: Value = serde_json::from_str(&text)
        .map_err(|e| InputError::new("settings", format!("{path} is not JSON: {e}")))?;
    Ok(Settings::from_json(&v))
}

/// Builds {"batch": {"commands": [...]}, "result": ...}.
fn build(a: &Args) -> Result<Value, InputError> {
    let raw = match (&a.params, &a.params_file) {
        (Some(p), _) => p.clone(),
        (_, Some(f)) => std::fs::read_to_string(f)
            .map_err(|e| InputError::new("params", format!("cannot read {f}: {e}")))?,
        _ => "{}".into(),
    };
    let params: Value = serde_json::from_str(&raw)
        .map_err(|e| InputError::new("params", format!("invalid JSON: {e}")))?;
    let settings_path = a.settings.as_deref().unwrap_or(DEFAULT_SETTINGS);
    let mut s = load_settings(settings_path)?;
    let (commands, result) = match a.entry.as_str() {
        "thread_settings" => {
            let (reply, changed) = core::settings_entry(&params, &mut s)?;
            if changed {
                std::fs::write(settings_path, pretty(&s.to_json())).map_err(|e| {
                    InputError::new("settings", format!("cannot write {settings_path}: {e}"))
                })?;
            }
            (Vec::new(), reply)
        }
        "batch" => {
            let p = core::plan_many(&params, &s, &mut NoModel)?;
            (p.commands, p.result)
        }
        entry => {
            let p = core::plan(entry, &params, &s, &mut NoModel)?;
            (p.commands, p.result)
        }
    };
    Ok(json!({"batch": {"commands": commands}, "result": result}))
}

fn run_cli(batch: &str, cli: &str, save: Option<&str>) -> ExitCode {
    // eval builds and measures without writing; run writes the design with --save.
    let mut cmd = Command::new(cli);
    match save {
        Some(s) => cmd.args(["run", batch, "--save", s]),
        None => cmd.args(["eval", batch]),
    };
    eprintln!("running: {cli} {}", if save.is_some() { "run" } else { "eval" });
    match cmd.status() {
        Ok(st) => ExitCode::from(st.code().unwrap_or(1).clamp(0, 255) as u8),
        Err(e) => {
            eprintln!("error: cannot run '{cli}': {e}");
            ExitCode::from(3)
        }
    }
}

fn main() -> ExitCode {
    let a = match parse_args() {
        Ok(a) => a,
        Err(msg) => {
            if !msg.is_empty() {
                eprintln!("error: {msg}");
            }
            eprintln!("{USAGE}");
            return ExitCode::from(if msg.is_empty() { 0 } else { 2 });
        }
    };
    if a.entry == "schema" {
        let mut all = serde_json::Map::new();
        for (name, fields) in ENTRIES {
            let sc = input_schema(name, fields);
            all.insert((*name).into(), sc);
        }
        print!("{}", pretty(&Value::Object(all)));
        return ExitCode::SUCCESS;
    }
    let out = match build(&a) {
        Ok(v) => v,
        Err(e) => {
            print!(
                "{}",
                pretty(&json!({"error": {"field": e.field, "message": e.reason}}))
            );
            return ExitCode::from(2);
        }
    };
    let Some(path) = &a.out else {
        print!("{}", pretty(&out));
        return ExitCode::SUCCESS;
    };
    if let Err(e) = std::fs::write(path, pretty(&out["batch"])) {
        eprintln!("error: cannot write {path}: {e}");
        return ExitCode::from(1);
    }
    print!("{}", pretty(&out["result"]));
    if a.run {
        return run_cli(path, a.cli.as_deref().unwrap_or("solidcraft-cli"), a.save.as_deref());
    }
    ExitCode::SUCCESS
}
